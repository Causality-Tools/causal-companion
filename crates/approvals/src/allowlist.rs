//! The signed allowlist a run with nobody present answers its asks from (S069): its yes is given once,
//! in advance. Each entry binds a tool, the host it reaches and a template of its arguments; the whole
//! list is signed with HMAC-SHA256 under the shell's keychain key, so any edit to it voids it.
//!
//! A call on the list runs under a signed single-use [`Approval`], as a person's yes does. A call outside
//! it, or one that fills its entry's open slots while the turn is Confidential, pauses the run for the
//! person; one whose arguments would come from Private material is blocked. A class (c) entry can never
//! be added, and a class (c) call is never allowed from the list.
//!
//! `assumption`: an open slot filled by the run counts as drawn from the turn's context, and a value the
//! list fixes does not; a call off the list has all its arguments drawn so.
//!
//! Specified on the Causal Companion wiki: Product/Security/Approvals-and-Sandboxing.md ("Unattended runs").

use hmac::Mac;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Approval, ApprovalClass, Approvals, CallHash, HmacSha256, LIFETIME_MILLIS, Millis};
use crate::{SigningKey, TurnLevel};
use cc_catalogue::{Catalogued, Entry};

/// The host of a call that reaches no other computer.
pub const LOCAL_HOST: &str = "local";

/// The host of a call whose address names none that can be read: no entry names it, since an entry's host
/// holds no space, so such a call is never on a list.
pub const UNREAD_HOST: &str = "an address whose host cannot be read";

/// What an entry's host never holds: an address's other parts, or a space. A host is a name such as
/// `docs.example.org`, with its port when it is not the scheme's own, or [`LOCAL_HOST`].
const NOT_IN_A_HOST: &[char] = &['/', '\\', '@', '?', '#'];

/// The longest name an open slot may have.
const SLOT_NAME_MAX: usize = 40;

/// One call agreed in advance: the tool, the host it reaches, and its arguments as a template. The
/// template is a JSON object; each value is fixed, or an open slot, `"{name}"`, that any string, number or
/// true-or-false fills.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowEntry {
    pub tool: String,
    pub host: String,
    pub args: Value,
}

impl AllowEntry {
    /// The entry as a list keeps it: its tool's name trimmed, and its host trimmed and lower-cased, as a
    /// call's host is read, so the same host given in capitals still matches.
    pub fn normalised(mut self) -> Self {
        self.tool = self.tool.trim().to_string();
        self.host = self.host.trim().to_lowercase();
        self
    }

    /// The open slots its template holds, by name, in the order they are met.
    pub fn slots(&self) -> Vec<String> {
        let mut out = Vec::new();
        slots_in(&self.args, &mut out);
        out
    }
}

/// An allowlist as it is kept in a file: its entries and their signature, as hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedAllowlist {
    pub entries: Vec<AllowEntry>,
    pub signature: String,
}

/// An allowlist whose signature held, or one being made: what a run with nobody present may do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allowlist {
    entries: Vec<AllowEntry>,
}

/// Why an allowlist was refused, or an entry not added.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AllowlistError {
    /// A class (c) tool: it is never on an allowlist.
    #[error("{tool} cannot be undone, so it is never on an allowlist")]
    NeverListed { tool: String },
    /// The template is not an object of fixed values and open slots.
    #[error("the arguments for {tool} are not a template: {why}")]
    BadTemplate { tool: String, why: String },
    /// The list was changed after it was signed, or signed under another key.
    #[error("the allowlist's signature does not match")]
    BadSignature,
    /// The signature could not be checked.
    #[error("the allowlist could not be checked")]
    CheckFailed,
}

impl Catalogued for AllowlistError {
    fn entry(&self) -> Entry {
        match self {
            AllowlistError::NeverListed { tool } => Entry::new(
                "allowlist/never-listed",
                format!(
                    "{tool} was not added: a step that cannot be undone is never agreed in advance, so no allowlist covers it."
                ),
                "Run it where you can allow it yourself, in the app's own dialog.",
            ),
            AllowlistError::BadTemplate { tool, why } => Entry::new(
                "allowlist/bad-template",
                format!("{tool} was not added: its arguments {why}."),
                "Give its arguments as a JSON object of fixed values and open slots such as \"{topic}\".",
            ),
            AllowlistError::BadSignature => Entry::new(
                "allowlist/bad-signature",
                "The allowlist was changed after it was signed, or signed on another computer, so it allows nothing.",
                "Make a new allowlist on this computer and add its entries again: each one added is signed.",
            ),
            AllowlistError::CheckFailed => Entry::new(
                "allowlist/check-failed",
                "The allowlist could not be checked, so it allows nothing.",
                "Try again. If it keeps happening, restart the app.",
            ),
        }
    }
}

/// A call an unattended run asks about: the tool, its arguments, the class it is asked as, the host it
/// reaches and the turn's level.
#[derive(Debug, Clone, Copy)]
pub struct Unattended<'a> {
    pub tool: &'a str,
    pub args: &'a Value,
    pub class: ApprovalClass,
    pub host: &'a str,
    pub level: TurnLevel,
}

/// What the list says of a call, before any approval is signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Judged {
    Allowed,
    /// The run waits for the person, with why.
    Paused(String),
    /// The call does not run, with why; the model is told and may take another way.
    Blocked(String),
}

/// The list's answer to a call: a signed single-use approval for exactly it, a pause, or a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allowed(Approval),
    Paused(String),
    Blocked(String),
}

impl Allowlist {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[AllowEntry] {
        &self.entries
    }

    /// Adds an entry for a tool of `class`: never a class (c) one, and only a template of fixed values and
    /// open slots, on a host that is a host. The entry is kept [`AllowEntry::normalised`]. Gives whether it
    /// was new; the same entry twice is kept once.
    pub fn add(&mut self, entry: AllowEntry, class: ApprovalClass) -> Result<bool, AllowlistError> {
        let entry = entry.normalised();
        if !class.may_be_allowlisted() {
            return Err(AllowlistError::NeverListed { tool: entry.tool });
        }
        let bad = |why: &str| AllowlistError::BadTemplate {
            tool: entry.tool.clone(),
            why: why.to_string(),
        };
        if entry.tool.trim().is_empty() {
            return Err(bad("belong to no tool: the tool needs a name"));
        }
        if entry.host.is_empty() {
            return Err(bad(&format!(
                "name no host: give the host it reaches, or {LOCAL_HOST}"
            )));
        }
        if entry
            .host
            .chars()
            .any(|c| c.is_whitespace() || NOT_IN_A_HOST.contains(&c))
        {
            return Err(bad(&format!(
                "name {:?} as their host, which is not one: give the host alone, such as docs.example.org, or {LOCAL_HOST}",
                entry.host
            )));
        }
        if !entry.args.is_object() {
            return Err(bad("are not a JSON object"));
        }
        if let Some(name) = bad_slot(&entry.args) {
            return Err(bad(&format!(
                "hold {name:?}, which looks like an open slot but is not one: a slot's name is letters, digits, '-' or '_', at most {SLOT_NAME_MAX}"
            )));
        }
        if self.entries.contains(&entry) {
            return Ok(false);
        }
        self.entries.push(entry);
        Ok(true)
    }

    /// The list signed under `key`, as it is kept.
    pub fn sign(&self, key: &SigningKey) -> SignedAllowlist {
        SignedAllowlist {
            entries: self.entries.clone(),
            signature: mac_of(key, &self.entries)
                .map(|m| hex::encode(m.finalize().into_bytes()))
                .unwrap_or_default(),
        }
    }

    /// The list a kept one holds, once its signature holds under `key`. Any change to an entry, or a list
    /// signed under another key, refuses: an allowlist that does not hold allows nothing.
    pub fn open(signed: &SignedAllowlist, key: &SigningKey) -> Result<Self, AllowlistError> {
        let given = hex::decode(&signed.signature).map_err(|_| AllowlistError::BadSignature)?;
        mac_of(key, &signed.entries)?
            .verify_slice(&given)
            .map_err(|_| AllowlistError::BadSignature)?;
        Ok(Allowlist {
            entries: signed.entries.clone(),
        })
    }

    /// What the list says of `call` ([`Judged`]). Of the entries for its tool and host whose template its
    /// arguments fit, the one that leaves the fewest open slots for the run to fill is taken.
    pub fn judge(&self, call: &Unattended<'_>) -> Judged {
        let listed = call.class.may_be_allowlisted();
        let filled = self
            .entries
            .iter()
            .filter(|e| listed && e.tool == call.tool && e.host == call.host)
            .filter_map(|e| fits(&e.args, call.args))
            .min();
        // Off the list, every argument is the run's own; on it, those it fills in open slots (assumption).
        let drawn = filled != Some(0);
        let named = format!("{}({})", call.tool, compact(call.args));
        match (filled, call.level) {
            (_, TurnLevel::Private) if drawn => Judged::Blocked(format!(
                "{named} was not run: its arguments would come from Private material, and a run with nobody present makes only the calls its allowlist fixes in full from such material."
            )),
            (None, _) if !listed => Judged::Paused(format!(
                "{} cannot be undone, so no allowlist covers it: only you can allow it, in the app's own dialog.",
                call.tool
            )),
            (None, _) => Judged::Paused(format!(
                "{named}, reaching {}, is not on this run's allowlist.",
                place(call.host)
            )),
            (Some(_), TurnLevel::Confidential) if drawn => Judged::Paused(format!(
                "{named} fills its allowlist entry's open slots from Confidential material, so it waits for you."
            )),
            _ => Judged::Allowed,
        }
    }

    /// The list's answer to `call` in `run` at time `now`: on the list, a yes signed by `approvals` for
    /// exactly this call (its hash `hash`), used once and lasting [`LIFETIME_MILLIS`]; otherwise the pause
    /// or block, in words.
    pub fn check(
        &self,
        call: &Unattended<'_>,
        approvals: &mut Approvals,
        run: &str,
        hash: &CallHash,
        now: Millis,
    ) -> Verdict {
        match self.judge(call) {
            Judged::Allowed => Verdict::Allowed(approvals.grant(run, hash, now + LIFETIME_MILLIS)),
            Judged::Paused(why) => Verdict::Paused(why),
            Judged::Blocked(why) => Verdict::Blocked(why),
        }
    }
}

/// The host as words: [`LOCAL_HOST`] is this computer.
pub fn place(host: &str) -> &str {
    if host == LOCAL_HOST {
        "this computer"
    } else {
        host
    }
}

fn mac_of(key: &SigningKey, entries: &[AllowEntry]) -> Result<HmacSha256, AllowlistError> {
    let mut mac = HmacSha256::new_from_slice(&key.0).map_err(|_| AllowlistError::CheckFailed)?;
    mac.update(&message(entries));
    Ok(mac)
}

/// The signed bytes: each entry's tool, host and template in canonical JSON, each length-prefixed, in
/// the list's order, so no two lists share a message and none is an approval's.
fn message(entries: &[AllowEntry]) -> Vec<u8> {
    let mut m = Vec::new();
    m.extend_from_slice(b"cc-allowlist-v1");
    m.extend_from_slice(&(entries.len() as u64).to_be_bytes());
    for e in entries {
        let mut args = String::new();
        canonical(&e.args, &mut args);
        for field in [e.tool.as_bytes(), e.host.as_bytes(), args.as_bytes()] {
            m.extend_from_slice(&(field.len() as u64).to_be_bytes());
            m.extend_from_slice(field);
        }
    }
    m
}

/// JSON with every object's keys sorted, at every depth, so the same template is always the same bytes.
pub(crate) fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                canonical(&map[k], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn compact(v: &Value) -> String {
    let mut s = String::new();
    canonical(v, &mut s);
    s
}

/// The open slot a template value is, by name: `"{name}"`.
fn slot(v: &Value) -> Option<&str> {
    let name = v.as_str()?.strip_prefix('{')?.strip_suffix('}')?;
    let ok = !name.is_empty()
        && name.len() <= SLOT_NAME_MAX
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ok.then_some(name)
}

/// A string that is braced like a slot but is not one, anywhere in the template.
fn bad_slot(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if s.starts_with('{') && s.ends_with('}') && slot(v).is_none() => {
            Some(s.clone())
        }
        Value::Object(map) => map.values().find_map(bad_slot),
        Value::Array(items) => items.iter().find_map(bad_slot),
        _ => None,
    }
}

fn slots_in(v: &Value, out: &mut Vec<String>) {
    if let Some(name) = slot(v) {
        out.push(name.to_string());
        return;
    }
    match v {
        Value::Object(map) => map.values().for_each(|x| slots_in(x, out)),
        Value::Array(items) => items.iter().for_each(|x| slots_in(x, out)),
        _ => {}
    }
}

/// How many open slots `args` fills to fit `template`, or none when it does not fit: an object has the
/// same keys, a list the same length, a fixed value is equal, and a slot takes a string, a number or
/// true-or-false.
fn fits(template: &Value, args: &Value) -> Option<usize> {
    if slot(template).is_some() {
        return matches!(args, Value::String(_) | Value::Number(_) | Value::Bool(_)).then_some(1);
    }
    match (template, args) {
        (Value::Object(t), Value::Object(a)) => {
            if t.len() != a.len() {
                return None;
            }
            t.iter()
                .map(|(k, tv)| fits(tv, a.get(k)?))
                .sum::<Option<usize>>()
        }
        (Value::Array(t), Value::Array(a)) => {
            if t.len() != a.len() {
                return None;
            }
            t.iter()
                .zip(a)
                .map(|(tv, av)| fits(tv, av))
                .sum::<Option<usize>>()
        }
        _ => (template == args).then_some(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: Millis = 1_800_000_000_000;

    fn key() -> SigningKey {
        SigningKey::new([3; 32])
    }

    fn entry(tool: &str, host: &str, args: Value) -> AllowEntry {
        AllowEntry {
            tool: tool.into(),
            host: host.into(),
            args,
        }
    }

    fn list() -> Allowlist {
        let mut l = Allowlist::new();
        l.add(
            entry(
                "web_search",
                "search.example.org",
                json!({"query": "{topic}", "site": "example.org"}),
            ),
            ApprovalClass::B,
        )
        .expect("added");
        l.add(
            entry(
                "write_note",
                LOCAL_HOST,
                json!({"file": "notes.md", "text": "Checked."}),
            ),
            ApprovalClass::B,
        )
        .expect("added");
        l
    }

    fn call<'a>(tool: &'a str, args: &'a Value, host: &'a str, level: TurnLevel) -> Unattended<'a> {
        Unattended {
            tool,
            args,
            class: ApprovalClass::B,
            host,
            level,
        }
    }

    #[test]
    fn a_signed_list_opens_under_its_key_and_any_edit_voids_it() {
        let signed = list().sign(&key());
        assert_eq!(Allowlist::open(&signed, &key()), Ok(list()));
        assert_eq!(
            Allowlist::open(&signed, &SigningKey::new([4; 32])),
            Err(AllowlistError::BadSignature)
        );

        // One byte of one template flipped, in the file as it is kept.
        let text = serde_json::to_string(&signed).expect("json");
        let at = text.find("example.org\"}").expect("the fixed site");
        let mut bytes = text.into_bytes();
        bytes[at + 2] = b'b';
        let edited: SignedAllowlist = serde_json::from_slice(&bytes).expect("still json");
        assert_eq!(edited.entries[0].args["site"], "exbmple.org");
        assert_eq!(
            Allowlist::open(&edited, &key()),
            Err(AllowlistError::BadSignature)
        );

        // Each other edit voids it too: a host, a tool, an entry added, the order, the signature.
        let mut host = signed.clone();
        host.entries[0].host = "elsewhere.example.org".into();
        let mut tool = signed.clone();
        tool.entries[1].tool = "delete_note".into();
        let mut more = signed.clone();
        more.entries.push(entry(
            "web_search",
            "search.example.org",
            json!({"query": "{q}"}),
        ));
        let mut order = signed.clone();
        order.entries.reverse();
        let mut garbled = signed.clone();
        garbled.signature = "not hex".into();
        for voided in [host, tool, more, order, garbled] {
            assert_eq!(
                Allowlist::open(&voided, &key()),
                Err(AllowlistError::BadSignature)
            );
        }
    }

    #[test]
    fn the_same_template_signs_the_same_whatever_its_key_order() {
        let mut a = Allowlist::new();
        let mut b = Allowlist::new();
        a.add(
            entry("t", LOCAL_HOST, json!({"a": 1, "b": {"c": 2, "d": 3}})),
            ApprovalClass::B,
        )
        .expect("a");
        b.add(
            entry("t", LOCAL_HOST, json!({"b": {"d": 3, "c": 2}, "a": 1})),
            ApprovalClass::B,
        )
        .expect("b");
        assert_eq!(a.sign(&key()).signature, b.sign(&key()).signature);
    }

    #[test]
    fn no_class_c_entry_can_be_added_and_a_template_is_checked() {
        let mut l = Allowlist::new();
        let e = l
            .add(
                entry("delete_file", LOCAL_HOST, json!({"path": "{p}"})),
                ApprovalClass::C,
            )
            .unwrap_err();
        assert_eq!(
            e,
            AllowlistError::NeverListed {
                tool: "delete_file".into()
            }
        );
        assert_eq!(e.entry().problem, "allowlist/never-listed");
        assert!(
            e.entry()
                .words()
                .contains("a step that cannot be undone is never agreed in advance"),
            "{}",
            e.entry().words()
        );
        assert!(l.entries().is_empty());

        for bad in [json!("{q}"), json!(["a"]), json!({"q": "{not a slot}"})] {
            let e = l
                .add(entry("web_search", LOCAL_HOST, bad), ApprovalClass::B)
                .unwrap_err();
            assert_eq!(e.entry().problem, "allowlist/bad-template");
        }
        let blank = l
            .add(entry("t", " ", json!({})), ApprovalClass::B)
            .unwrap_err();
        assert_eq!(blank.entry().problem, "allowlist/bad-template");

        // The same entry twice is kept once; a class (a) or (b) one is added.
        let ok = entry("search_project", LOCAL_HOST, json!({"query": "{q}"}));
        assert_eq!(l.add(ok.clone(), ApprovalClass::A), Ok(true));
        assert_eq!(l.add(ok.clone(), ApprovalClass::A), Ok(false));
        assert_eq!(l.entries(), std::slice::from_ref(&ok));
        assert_eq!(ok.slots(), ["q"]);
    }

    /// S069: an entry's host is kept as a call's is read, trimmed and lower-cased, so one given in capitals
    /// still matches; a host holding an address's other parts is refused, so the host a call with an
    /// address that cannot be read is said to reach is never on a list.
    #[test]
    fn an_entrys_host_is_kept_as_a_calls_is_read_and_is_a_host() {
        let mut l = Allowlist::new();
        let added = l.add(
            entry(
                " web_search ",
                " Search.Example.ORG ",
                json!({"query": "{q}"}),
            ),
            ApprovalClass::B,
        );
        assert_eq!(added, Ok(true));
        assert_eq!(
            l.entries(),
            [entry(
                "web_search",
                "search.example.org",
                json!({"query": "{q}"})
            )]
        );
        let args = json!({"query": "river levels"});
        assert_eq!(
            l.judge(&call(
                "web_search",
                &args,
                "search.example.org",
                TurnLevel::Public
            )),
            Judged::Allowed
        );

        for bad in [
            "https://docs.example.org/",
            "evil.example\\@docs.example.org",
            "someone@docs.example.org",
            "docs.example.org/x",
            "docs.example.org?a",
            "docs.example.org#a",
            "docs example org",
            UNREAD_HOST,
        ] {
            let e = l
                .add(entry("web_search", bad, json!({})), ApprovalClass::B)
                .unwrap_err();
            assert_eq!(e.entry().problem, "allowlist/bad-template", "{bad:?}");
            assert!(e.entry().message.contains("which is not one"), "{bad:?}");
        }
        assert!(
            l.add(
                entry("web_search", "[::1]:8080", json!({})),
                ApprovalClass::B
            )
            .is_ok()
        );
        let unread = call("web_search", &args, UNREAD_HOST, TurnLevel::Public);
        assert_eq!(
            l.judge(&unread),
            Judged::Paused(format!(
                r#"web_search({{"query":"river levels"}}), reaching {UNREAD_HOST}, is not on this run's allowlist."#
            ))
        );
    }

    #[test]
    fn a_call_on_the_list_is_allowed_under_a_signed_single_use_approval() {
        let l = list();
        let mut approvals = Approvals::new(SigningKey::new([7; 32]));
        let hash = CallHash::from_digest([1; 32]);
        let args = json!({"site": "example.org", "query": "river levels"});
        let c = call("web_search", &args, "search.example.org", TurnLevel::Public);
        let Verdict::Allowed(yes) = l.check(&c, &mut approvals, "run-1", &hash, NOW) else {
            panic!("on the list");
        };
        assert_eq!(yes.run, "run-1");
        assert_eq!(yes.expires_at, NOW + LIFETIME_MILLIS);
        assert_eq!(approvals.check(&yes, "run-1", &hash, NOW), Ok(()));
        assert_eq!(
            approvals.check(&yes, "run-1", &hash, NOW),
            Err(crate::ApprovalError::AlreadyUsed)
        );

        // A fixed call is allowed at every level: nothing in it came from the turn.
        let fixed = json!({"text": "Checked.", "file": "notes.md"});
        for level in [
            TurnLevel::Public,
            TurnLevel::Confidential,
            TurnLevel::Private,
        ] {
            assert_eq!(
                l.judge(&call("write_note", &fixed, LOCAL_HOST, level)),
                Judged::Allowed
            );
        }
    }

    #[test]
    fn a_call_outside_the_list_pauses_the_run() {
        let l = list();
        let searched = json!({"query": "river levels", "site": "example.org"});
        let other_site = json!({"query": "river levels", "site": "example.net"});
        let extra = json!({"query": "river levels", "site": "example.org", "page": 2});
        let missing = json!({"query": "river levels"});
        let nested = json!({"query": {"text": "river levels"}, "site": "example.org"});
        for (tool, args, host) in [
            ("web_search", &searched, "elsewhere.example.org"),
            ("web_search", &other_site, "search.example.org"),
            ("web_search", &extra, "search.example.org"),
            ("web_search", &missing, "search.example.org"),
            ("web_search", &nested, "search.example.org"),
            ("fetch_page", &searched, "search.example.org"),
        ] {
            let Judged::Paused(why) = l.judge(&call(tool, args, host, TurnLevel::Public)) else {
                panic!("{tool} {args} on {host} is off the list");
            };
            assert!(why.contains("is not on this run's allowlist"), "{why}");
        }
        let why = match l.judge(&call(
            "web_search",
            &searched,
            "elsewhere.example.org",
            TurnLevel::Public,
        )) {
            Judged::Paused(why) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            why,
            r#"web_search({"query":"river levels","site":"example.org"}), reaching elsewhere.example.org, is not on this run's allowlist."#
        );
    }

    #[test]
    fn a_class_c_call_is_never_allowed_from_the_list() {
        let l = list();
        let fixed = json!({"file": "notes.md", "text": "Checked."});
        let mut c = call("write_note", &fixed, LOCAL_HOST, TurnLevel::Public);
        c.class = ApprovalClass::C;
        let Judged::Paused(why) = l.judge(&c) else {
            panic!("class (c) pauses");
        };
        assert!(
            why.contains("only you can allow it, in the app's own dialog"),
            "{why}"
        );
    }

    #[test]
    fn open_slots_filled_from_confidential_context_pause_and_from_private_block() {
        let l = list();
        let args = json!({"query": "river levels", "site": "example.org"});
        assert_eq!(
            l.judge(&call(
                "web_search",
                &args,
                "search.example.org",
                TurnLevel::Public
            )),
            Judged::Allowed
        );
        let Judged::Paused(why) = l.judge(&call(
            "web_search",
            &args,
            "search.example.org",
            TurnLevel::Confidential,
        )) else {
            panic!("a filled slot from Confidential context pauses");
        };
        assert!(why.contains("from Confidential material"), "{why}");
        let Judged::Blocked(why) = l.judge(&call(
            "web_search",
            &args,
            "search.example.org",
            TurnLevel::Private,
        )) else {
            panic!("a filled slot from Private context is blocked");
        };
        assert!(why.contains("would come from Private material"), "{why}");
        // Off the list, a Private turn's call is blocked too: all its arguments are the run's.
        let off = json!({"query": "anything"});
        assert!(matches!(
            l.judge(&call("fetch_page", &off, LOCAL_HOST, TurnLevel::Private)),
            Judged::Blocked(_)
        ));
    }

    #[test]
    fn the_entry_leaving_fewest_slots_is_taken() {
        let mut l = list();
        l.add(
            entry(
                "web_search",
                "search.example.org",
                json!({"query": "river levels", "site": "example.org"}),
            ),
            ApprovalClass::B,
        )
        .expect("added");
        let fixed = json!({"query": "river levels", "site": "example.org"});
        assert_eq!(
            l.judge(&call(
                "web_search",
                &fixed,
                "search.example.org",
                TurnLevel::Confidential
            )),
            Judged::Allowed
        );
        // A slot takes a scalar only.
        assert_eq!(fits(&json!("{q}"), &json!(3)), Some(1));
        assert_eq!(fits(&json!("{q}"), &json!(true)), Some(1));
        assert_eq!(fits(&json!("{q}"), &Value::Null), None);
        assert_eq!(fits(&json!(["{a}", 2]), &json!(["x", 2])), Some(1));
        assert_eq!(fits(&json!(["{a}", 2]), &json!(["x", 3])), None);
    }
}
