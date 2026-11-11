//! Approval classes, signed single-use approvals and allowlists.
//!
//! An approval is a record bound to the run, a hash of the exact call and an expiry, signed with
//! HMAC-SHA256 under a key the shell keeps in the keychain and hands over at launch. It is used once.
//! The check fails closed: a bad signature, another run, another call, an expired or a used record each
//! refuse. Time is passed in; nothing here reads a clock.
//!
//! A run with nobody present answers its asks from a signed [`Allowlist`] instead (S069), and a scheduled
//! task is approved as a whole under a [`seal`] (S114).
//!
//! Specified on the Causal Companion wiki: Product/Code-Layout.md,
//! Product/Security/Approvals-and-Sandboxing.md ("What an approval is", "Unattended runs"), ADR 0011,
//! ADR 0033.

use std::collections::BTreeSet;

mod allowlist;
pub use allowlist::{
    AllowEntry, Allowlist, AllowlistError, Judged, LOCAL_HOST, SignedAllowlist, UNREAD_HOST,
    Unattended, Verdict, place,
};
mod seal;
pub use seal::{seal, sealed};

use cc_catalogue::{Catalogued, Entry};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

/// Which calls ask (ADR 0033).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ApprovalClass {
    /// Internal reads: never ask.
    A,
    /// Outbound or with side effects: ask on every call, on an approval card.
    B,
    /// Destructive or irreversible: always ask, in the native dialog; never automatic.
    C,
}

impl ApprovalClass {
    /// Whether a call of this class needs an approval before it runs.
    pub fn asks(self) -> bool {
        self != ApprovalClass::A
    }

    /// Whether only the shell's native dialog may approve it.
    pub fn needs_native_dialog(self) -> bool {
        self == ApprovalClass::C
    }

    /// Whether an unattended run's signed allowlist may cover it. Class C never.
    pub fn may_be_allowlisted(self) -> bool {
        self != ApprovalClass::C
    }

    /// The higher of two classes: hints may raise a class, never lower it.
    pub fn at_least(self, other: ApprovalClass) -> ApprovalClass {
        self.max(other)
    }
}

/// A turn's level as the egress chokepoint reads it (ADR 0057): the highest level in its context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TurnLevel {
    Public,
    Confidential,
    Private,
}

/// How long an approval lasts: five minutes.
pub const LIFETIME_MILLIS: u64 = 5 * 60 * 1000;

/// A time in milliseconds since the Unix epoch, read by the caller.
pub type Millis = u64;

/// The SHA-256 of a call's tool name and canonical arguments, as hex. `cc-tools` computes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CallHash(String);

impl CallHash {
    pub fn from_digest(digest: [u8; 32]) -> Self {
        CallHash(hex::encode(digest))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A signed, single-use yes to one call in one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    /// Unique among the approvals this signer has granted.
    pub id: u64,
    pub run: String,
    pub call: CallHash,
    pub expires_at: Millis,
    /// HMAC-SHA256 over the fields above, as hex.
    pub signature: String,
}

/// The signing key, held only in memory. Its `Debug` never shows it.
#[derive(Clone)]
pub struct SigningKey([u8; 32]);

impl SigningKey {
    pub fn new(bytes: [u8; 32]) -> Self {
        SigningKey(bytes)
    }
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SigningKey(hidden)")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ApprovalError {
    #[error("the approval's signature does not match")]
    BadSignature,
    #[error("the approval is for another run")]
    WrongRun,
    #[error("the approval is for a different call")]
    WrongCall,
    #[error("the approval has expired")]
    Expired,
    #[error("the approval has already been used")]
    AlreadyUsed,
    #[error("the approval could not be checked")]
    CheckFailed,
    /// A class (c) call's approval that the shell's native dialog did not give (S067).
    #[error("the approval was not given in the app's own dialog")]
    NotInDialog,
}

impl Catalogued for ApprovalError {
    fn entry(&self) -> Entry {
        let again = "The agent will ask again if it still needs to do this.";
        match self {
            ApprovalError::BadSignature => Entry::new(
                "approvals/bad-signature",
                "The step did not run: its approval was not one this app gave.",
                again,
            ),
            ApprovalError::WrongRun => Entry::new(
                "approvals/wrong-run",
                "The step did not run: its approval belongs to another task.",
                again,
            ),
            ApprovalError::WrongCall => Entry::new(
                "approvals/wrong-call",
                "The step did not run: it differs from what you allowed.",
                "Check what the agent now wants to do, and allow it again if it is right.",
            ),
            ApprovalError::Expired => Entry::new(
                "approvals/expired",
                "The step did not run: your approval was more than five minutes old.",
                again,
            ),
            ApprovalError::AlreadyUsed => Entry::new(
                "approvals/already-used",
                "The step did not run: each approval allows one step, once, and this one was used.",
                again,
            ),
            ApprovalError::CheckFailed => Entry::new(
                "approvals/check-failed",
                "The step did not run: its approval could not be checked.",
                "Ask again. If it keeps happening, restart the app.",
            ),
            ApprovalError::NotInDialog => Entry::new(
                "approvals/not-in-dialog",
                "The step did not run: a step that cannot be undone is allowed only in the app's own dialog, and this approval came from elsewhere.",
                again,
            ),
        }
    }
}

/// Grants and checks approvals under one key, remembering which have been used.
#[derive(Debug)]
pub struct Approvals {
    key: SigningKey,
    granted: u64,
    used: BTreeSet<u64>,
}

type HmacSha256 = Hmac<Sha256>;

impl Approvals {
    pub fn new(key: SigningKey) -> Self {
        Approvals {
            key,
            granted: 0,
            used: BTreeSet::new(),
        }
    }

    /// How many approvals have been signed under this key since it was made: what a test reads to
    /// show that none was minted.
    pub fn granted(&self) -> u64 {
        self.granted
    }

    /// Signs a yes to one call in one run, valid until `expires_at` (usually now plus
    /// [`LIFETIME_MILLIS`]).
    pub fn grant(&mut self, run: &str, call: &CallHash, expires_at: Millis) -> Approval {
        self.granted += 1;
        let id = self.granted;
        let signature = self
            .sign(id, run, call, expires_at)
            .map(hex::encode)
            .unwrap_or_default();
        Approval {
            id,
            run: run.to_string(),
            call: call.clone(),
            expires_at,
            signature,
        }
    }

    /// Checks an approval for this run and call at time `now`, and marks it used. Any doubt refuses.
    pub fn check(
        &mut self,
        approval: &Approval,
        run: &str,
        call: &CallHash,
        now: Millis,
    ) -> Result<(), ApprovalError> {
        let given = hex::decode(&approval.signature).map_err(|_| ApprovalError::BadSignature)?;
        let mut mac = self.mac()?;
        mac.update(&message(
            approval.id,
            &approval.run,
            &approval.call,
            approval.expires_at,
        ));
        mac.verify_slice(&given)
            .map_err(|_| ApprovalError::BadSignature)?;
        if approval.run != run {
            return Err(ApprovalError::WrongRun);
        }
        if &approval.call != call {
            return Err(ApprovalError::WrongCall);
        }
        if now >= approval.expires_at {
            return Err(ApprovalError::Expired);
        }
        if !self.used.insert(approval.id) {
            return Err(ApprovalError::AlreadyUsed);
        }
        Ok(())
    }

    fn mac(&self) -> Result<HmacSha256, ApprovalError> {
        HmacSha256::new_from_slice(&self.key.0).map_err(|_| ApprovalError::CheckFailed)
    }

    fn sign(
        &self,
        id: u64,
        run: &str,
        call: &CallHash,
        expires_at: Millis,
    ) -> Result<[u8; 32], ApprovalError> {
        let mut mac = self.mac()?;
        mac.update(&message(id, run, call, expires_at));
        Ok(mac.finalize().into_bytes().into())
    }
}

/// The signed bytes: each field length-prefixed, so no two records share a message.
fn message(id: u64, run: &str, call: &CallHash, expires_at: Millis) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend_from_slice(b"cc-approval-v1");
    m.extend_from_slice(&id.to_be_bytes());
    for field in [run.as_bytes(), call.as_str().as_bytes()] {
        m.extend_from_slice(&(field.len() as u64).to_be_bytes());
        m.extend_from_slice(field);
    }
    m.extend_from_slice(&expires_at.to_be_bytes());
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Millis = 1_800_000_000_000;

    fn setup() -> (Approvals, CallHash, Approval) {
        let mut a = Approvals::new(SigningKey::new([7; 32]));
        let call = CallHash::from_digest([1; 32]);
        let ok = a.grant("run-1", &call, NOW + LIFETIME_MILLIS);
        (a, call, ok)
    }

    #[test]
    fn a_fresh_approval_passes_once_then_is_refused() {
        let (mut a, call, ok) = setup();
        assert_eq!(a.check(&ok, "run-1", &call, NOW), Ok(()));
        assert_eq!(
            a.check(&ok, "run-1", &call, NOW),
            Err(ApprovalError::AlreadyUsed)
        );
    }

    #[test]
    fn every_doubt_refuses() {
        let (mut a, call, ok) = setup();
        let other = CallHash::from_digest([2; 32]);
        assert_eq!(
            a.check(&ok, "run-1", &other, NOW),
            Err(ApprovalError::WrongCall)
        );
        assert_eq!(
            a.check(&ok, "run-2", &call, NOW),
            Err(ApprovalError::WrongRun)
        );
        assert_eq!(
            a.check(&ok, "run-1", &call, NOW + LIFETIME_MILLIS),
            Err(ApprovalError::Expired)
        );
        let mut forged = ok.clone();
        forged.expires_at += 60_000;
        assert_eq!(
            a.check(&forged, "run-1", &call, NOW),
            Err(ApprovalError::BadSignature)
        );
        let mut garbled = ok.clone();
        garbled.signature = "zz".into();
        assert_eq!(
            a.check(&garbled, "run-1", &call, NOW),
            Err(ApprovalError::BadSignature)
        );
        let mut other_key = Approvals::new(SigningKey::new([8; 32]));
        assert_eq!(
            other_key.check(&ok, "run-1", &call, NOW),
            Err(ApprovalError::BadSignature)
        );
        // None of the refusals used it up.
        assert_eq!(a.check(&ok, "run-1", &call, NOW), Ok(()));
    }

    #[test]
    fn classes_ask_as_specified() {
        assert!(!ApprovalClass::A.asks());
        assert!(ApprovalClass::B.asks() && !ApprovalClass::B.needs_native_dialog());
        assert!(ApprovalClass::C.needs_native_dialog() && !ApprovalClass::C.may_be_allowlisted());
        assert_eq!(
            ApprovalClass::B.at_least(ApprovalClass::A),
            ApprovalClass::B
        );
    }

    #[test]
    fn the_key_never_prints() {
        assert_eq!(
            format!("{:?}", SigningKey::new([9; 32])),
            "SigningKey(hidden)"
        );
    }

    #[test]
    fn a_refusal_reads_in_plain_words() {
        let e = ApprovalError::Expired.entry();
        assert_eq!(e.problem, "approvals/expired");
        assert_eq!(
            e.words(),
            "The step did not run: your approval was more than five minutes old. The agent will ask again if it still needs to do this."
        );
        let elsewhere = ApprovalError::NotInDialog.entry();
        assert_eq!(elsewhere.problem, "approvals/not-in-dialog");
        assert!(elsewhere.message.contains("only in the app's own dialog"));
    }
}
