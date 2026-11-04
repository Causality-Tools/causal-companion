//! Deliveries, the one forced final output a run ends with, and the deterministic verifier that checks
//! every claim in one against the ledger.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::handle::{Handle, HandleKind, Written};
use crate::ledger::Ledger;

/// One claim and the handles of the evidence, edges and nodes it rests on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub text: String,
    pub cites: Vec<Handle>,
}

/// One section of a drafted document: a heading and its claims, in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftSection {
    pub heading: String,
    pub claims: Vec<Claim>,
}

/// The run's final output, one per task kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Delivery {
    /// `final_answer`: for an answer, a research brief or a general task.
    Answer {
        claims: Vec<Claim>,
        caveats: Vec<String>,
    },
    /// `final_document`: a document drafted or updated, each claim anchored to its evidence.
    Document {
        title: String,
        sections: Vec<DraftSection>,
        caveats: Vec<String>,
    },
    /// `final_change`: what changed and why, with the tool outputs that show it worked as citations.
    Change {
        summary: String,
        claims: Vec<Claim>,
        caveats: Vec<String>,
    },
}

impl Delivery {
    /// Every claim in the delivery, in reading order.
    pub fn claims(&self) -> Vec<&Claim> {
        match self {
            Delivery::Answer { claims, .. } | Delivery::Change { claims, .. } => {
                claims.iter().collect()
            }
            Delivery::Document { sections, .. } => {
                sections.iter().flat_map(|s| s.claims.iter()).collect()
            }
        }
    }

    pub fn caveats(&self) -> &[String] {
        match self {
            Delivery::Answer { caveats, .. }
            | Delivery::Document { caveats, .. }
            | Delivery::Change { caveats, .. } => caveats,
        }
    }

    pub fn caveats_mut(&mut self) -> &mut Vec<String> {
        match self {
            Delivery::Answer { caveats, .. }
            | Delivery::Document { caveats, .. }
            | Delivery::Change { caveats, .. } => caveats,
        }
    }

    /// Reads a model's `final_answer` reply. The error is the validator's words, for a retry prompt.
    pub fn parse_answer(text: &str) -> Result<Delivery, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Body {
            claims: Vec<Claim>,
            #[serde(default)]
            caveats: Vec<String>,
        }
        let body: Body = serde_json::from_str(text.trim()).map_err(|e| e.to_string())?;
        Ok(Delivery::Answer {
            claims: body.claims,
            caveats: body.caveats,
        })
    }

    /// Reads a model's `final_document` reply.
    pub fn parse_document(text: &str) -> Result<Delivery, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Body {
            title: String,
            sections: Vec<DraftSection>,
            #[serde(default)]
            caveats: Vec<String>,
        }
        let body: Body = serde_json::from_str(text.trim()).map_err(|e| e.to_string())?;
        Ok(Delivery::Document {
            title: body.title,
            sections: body.sections,
            caveats: body.caveats,
        })
    }
}

pub(crate) fn claim_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "text": { "type": "string" },
            "cites": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["text", "cites"],
        "additionalProperties": false
    })
}

/// The JSON Schema of `final_answer`, handed to the model host as a grammar.
pub fn final_answer_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "claims": { "type": "array", "items": claim_schema() },
            "caveats": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["claims", "caveats"],
        "additionalProperties": false
    })
}

/// The JSON Schema of `final_document`.
pub fn final_document_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "title": { "type": "string" },
            "sections": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "heading": { "type": "string" },
                        "claims": { "type": "array", "items": claim_schema() }
                    },
                    "required": ["heading", "claims"],
                    "additionalProperties": false
                }
            },
            "caveats": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["title", "sections", "caveats"],
        "additionalProperties": false
    })
}

/// Why one citation, or one claim, does not stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unsupported {
    /// The claim cites nothing.
    NoCitation,
    /// A well-formed handle the run was never shown.
    NotShown,
    /// A Codex page: pages orient, they never ground a claim.
    CodexPage,
    /// A raw key, composed rather than shown.
    RawKey,
    /// A page path.
    PagePath,
    /// Not a handle at all.
    NotAHandle,
}

/// One reason a claim does not stand: the citation at fault (none for an uncited claim) and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub cite: Option<Handle>,
    pub why: Unsupported,
}

/// The verdict on one claim, by its place in [`Delivery::claims`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimCheck {
    pub claim: usize,
    pub problems: Vec<Problem>,
}

impl ClaimCheck {
    pub fn supported(&self) -> bool {
        self.problems.is_empty()
    }
}

/// A model-judged check of one claim (S038): does the evidence it cites state it? Reported beside
/// `verified`, never folded into it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judgement {
    /// The claim's place in [`Delivery::claims`].
    pub claim: usize,
    pub states_it: bool,
    /// What judged it: a System One model or the checker role, by name.
    pub by: String,
}

/// The verifier's verdict on a delivery. `verified` is deterministic: it depends only on the delivery
/// and the ledger, never on a model. `judged` holds a model-judged check beside it, when one ran.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub verified: bool,
    pub claims: Vec<ClaimCheck>,
    #[serde(default)]
    pub judged: Option<Vec<Judgement>>,
}

impl Verification {
    /// Reports a model-judged check beside the verdict. `verified` and every claim's check stay
    /// exactly as they were, whatever the judgements say.
    pub fn judge(&mut self, judgements: Vec<Judgement>) {
        self.judged = Some(judgements);
    }

    pub fn supported(&self) -> usize {
        self.claims.iter().filter(|c| c.supported()).count()
    }

    pub fn unsupported(&self) -> usize {
        self.claims.len() - self.supported()
    }
}

impl Unsupported {
    /// Why, in plain words, for a caveat or a repair prompt.
    pub fn words(self) -> &'static str {
        match self {
            Unsupported::NoCitation => "it cited nothing",
            Unsupported::NotShown => "it cited a source the run was never shown",
            Unsupported::CodexPage => "it cited a Codex page, which orients but is not evidence",
            Unsupported::RawKey | Unsupported::PagePath | Unsupported::NotAHandle => {
                "it cited something that is not a source"
            }
        }
    }
}

/// A claim the verifier dropped, with why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dropped {
    pub claim: Claim,
    pub problems: Vec<Problem>,
}

impl Dropped {
    /// The caveat a dropped claim becomes.
    pub fn caveat(&self) -> String {
        let why = self
            .problems
            .first()
            .map(|p| p.why.words())
            .unwrap_or("nothing read backs it");
        format!(
            "Left out because nothing read backs it ({why}): {}",
            self.claim.text.trim()
        )
    }
}

/// Splits a checked delivery: the claims that stand stay, and each claim that does not leaves the
/// delivery and becomes a caveat in plain words.
pub fn drop_unsupported(
    delivery: &Delivery,
    verification: &Verification,
) -> (Delivery, Vec<Dropped>) {
    let mut checks = verification.claims.iter();
    let mut dropped = Vec::new();
    let mut keep = |claim: &Claim| match checks.next() {
        Some(check) if !check.supported() => {
            dropped.push(Dropped {
                claim: claim.clone(),
                problems: check.problems.clone(),
            });
            false
        }
        _ => true,
    };
    let mut kept = delivery.clone();
    match &mut kept {
        Delivery::Answer { claims, .. } | Delivery::Change { claims, .. } => {
            claims.retain(&mut keep)
        }
        Delivery::Document { sections, .. } => {
            for s in sections.iter_mut() {
                s.claims.retain(&mut keep);
            }
        }
    }
    let caveats: Vec<String> = dropped.iter().map(Dropped::caveat).collect();
    kept.caveats_mut().extend(caveats);
    (kept, dropped)
}

/// Checks every claim: a claim stands only if it cites at least one handle and every handle it cites
/// is a node, edge or evidence handle in the ledger. A Codex page never stands, even when shown.
pub fn verify(delivery: &Delivery, ledger: &Ledger) -> Verification {
    let claims: Vec<ClaimCheck> = delivery
        .claims()
        .iter()
        .enumerate()
        .map(|(i, claim)| ClaimCheck {
            claim: i,
            problems: check_claim(claim, ledger),
        })
        .collect();
    Verification {
        verified: claims.iter().all(ClaimCheck::supported),
        claims,
        judged: None,
    }
}

fn check_claim(claim: &Claim, ledger: &Ledger) -> Vec<Problem> {
    if claim.cites.is_empty() {
        return vec![Problem {
            cite: None,
            why: Unsupported::NoCitation,
        }];
    }
    claim
        .cites
        .iter()
        .filter_map(|h| {
            let why = match h.written() {
                Written::Handle(HandleKind::Page) => Some(Unsupported::CodexPage),
                Written::Handle(_) if ledger.contains(h) => None,
                Written::Handle(_) => Some(Unsupported::NotShown),
                Written::RawKey => Some(Unsupported::RawKey),
                Written::PagePath => Some(Unsupported::PagePath),
                Written::NotAHandle => Some(Unsupported::NotAHandle),
            };
            why.map(|why| Problem {
                cite: Some(h.clone()),
                why,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(text: &str, cites: &[&str]) -> Claim {
        Claim {
            text: text.into(),
            cites: cites.iter().map(|c| Handle::parse(c)).collect(),
        }
    }

    fn ledger(handles: &[&str]) -> Ledger {
        handles
            .iter()
            .map(|h| Handle::parse(h))
            .collect::<Vec<_>>()
            .into()
    }

    fn answer(claims: Vec<Claim>) -> Delivery {
        Delivery::Answer {
            claims,
            caveats: vec![],
        }
    }

    #[test]
    fn a_claim_citing_only_shown_handles_stands() {
        let v = verify(
            &answer(vec![claim("A led to B.", &["E1", "ev_2"])]),
            &ledger(&["E1", "ev_2", "N1"]),
        );
        assert!(v.verified);
        assert_eq!(v.supported(), 1);
    }

    #[test]
    fn each_kind_of_bad_citation_is_unsupported() {
        let cases = [
            ("ev_9", Unsupported::NotShown),
            ("P1", Unsupported::CodexPage),
            ("n-a|CAUSED|n-b", Unsupported::RawKey),
            ("reference/x.md", Unsupported::PagePath),
            ("somewhere", Unsupported::NotAHandle),
        ];
        for (cite, why) in cases {
            let v = verify(
                &answer(vec![claim("Something.", &["E1", cite])]),
                &ledger(&["E1", "P1"]),
            );
            assert!(!v.verified, "{cite} should not stand");
            assert_eq!(v.claims[0].problems.len(), 1);
            assert_eq!(v.claims[0].problems[0].why, why, "{cite}");
        }
    }

    #[test]
    fn an_uncited_claim_is_unsupported() {
        let v = verify(&answer(vec![claim("Trust me.", &[])]), &ledger(&["E1"]));
        assert_eq!(v.claims[0].problems[0].why, Unsupported::NoCitation);
        assert!(!v.verified);
    }

    #[test]
    fn document_claims_are_checked_like_answers() {
        let doc = Delivery::Document {
            title: "Notes".into(),
            sections: vec![DraftSection {
                heading: "What happened".into(),
                claims: vec![claim("A.", &["ev_1"]), claim("B.", &["ev_2"])],
            }],
            caveats: vec![],
        };
        let v = verify(&doc, &ledger(&["ev_1"]));
        assert!(v.claims[0].supported());
        assert!(!v.claims[1].supported());
        assert_eq!(v.unsupported(), 1);
    }

    #[test]
    fn a_model_judged_check_that_disagrees_with_every_claim_leaves_verified_as_it_was() {
        let d = answer(vec![claim("A.", &["ev_1"]), claim("B.", &["E1"])]);
        let v = verify(&d, &ledger(&["ev_1", "E1"]));
        let mut judged = v.clone();
        judged.judge(
            (0..2)
                .map(|claim| Judgement {
                    claim,
                    states_it: false,
                    by: "checker".into(),
                })
                .collect(),
        );
        assert!(judged.verified);
        assert_eq!(judged.claims, v.claims);
        assert_eq!(judged.judged.as_ref().map(Vec::len), Some(2));
    }

    #[test]
    fn dropped_claims_leave_the_delivery_and_become_caveats() {
        let d = answer(vec![
            claim("Backed.", &["ev_1"]),
            claim("Made up.", &["ev_8"]),
        ]);
        let v = verify(&d, &ledger(&["ev_1"]));
        let (kept, dropped) = drop_unsupported(&d, &v);
        assert_eq!(kept.claims().len(), 1);
        assert_eq!(dropped[0].claim.text, "Made up.");
        assert_eq!(
            kept.caveats(),
            [
                "Left out because nothing read backs it (it cited a source the run was never shown): Made up."
            ]
        );
    }

    #[test]
    fn a_reply_parses_into_an_answer_and_a_bad_one_gives_the_validators_words() {
        let ok =
            Delivery::parse_answer(r#"{"claims":[{"text":"A.","cites":["ev_1"]}],"caveats":[]}"#);
        assert!(matches!(ok, Ok(Delivery::Answer { ref claims, .. }) if claims.len() == 1));
        let bad = Delivery::parse_answer(r#"{"claims":"none"}"#);
        assert!(bad.is_err_and(|e| e.contains("invalid type")));
    }
}
