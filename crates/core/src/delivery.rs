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

/// One change a review suggests to the open document (S223): the document's words as they stand, the words
/// to put in their place, and why, in a line. Not source-checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggested {
    pub find: String,
    pub replace: String,
    pub why: String,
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
    /// `final_document`: a document drafted or updated, each claim anchored to its evidence. An Edit may
    /// instead give `changes` to the document as it stands, a review (S223).
    Document {
        title: String,
        sections: Vec<DraftSection>,
        caveats: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        changes: Vec<Suggested>,
    },
    /// `final_change`: what changed and why, with the tool outputs that show it worked as citations.
    Change {
        summary: String,
        claims: Vec<Claim>,
        caveats: Vec<String>,
    },
    /// `final_result` (S181; the name is an `assumption`): a chat's reply or what file work did, in
    /// plain words, and the files it changed. It holds no claims: it is never source-checked.
    Result {
        done: String,
        files: Vec<String>,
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
            Delivery::Result { .. } => Vec::new(),
        }
    }

    pub fn caveats(&self) -> &[String] {
        match self {
            Delivery::Answer { caveats, .. }
            | Delivery::Document { caveats, .. }
            | Delivery::Change { caveats, .. }
            | Delivery::Result { caveats, .. } => caveats,
        }
    }

    /// Every claim, in reading order, to change in place.
    pub fn claims_mut(&mut self) -> Vec<&mut Claim> {
        match self {
            Delivery::Answer { claims, .. } | Delivery::Change { claims, .. } => {
                claims.iter_mut().collect()
            }
            Delivery::Document { sections, .. } => sections
                .iter_mut()
                .flat_map(|s| s.claims.iter_mut())
                .collect(),
            Delivery::Result { .. } => Vec::new(),
        }
    }

    pub fn caveats_mut(&mut self) -> &mut Vec<String> {
        match self {
            Delivery::Answer { caveats, .. }
            | Delivery::Document { caveats, .. }
            | Delivery::Change { caveats, .. }
            | Delivery::Result { caveats, .. } => caveats,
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

    /// Reads a model's `final_change` reply (S073).
    pub fn parse_change(text: &str) -> Result<Delivery, String> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Body {
            summary: String,
            claims: Vec<Claim>,
            #[serde(default)]
            caveats: Vec<String>,
        }
        let body: Body = serde_json::from_str(text.trim()).map_err(|e| e.to_string())?;
        Ok(Delivery::Change {
            summary: body.summary,
            claims: body.claims,
            caveats: body.caveats,
        })
    }

    /// Whether this is a change that no claim shows worked: none of its claims cites what a command
    /// wrote (S073). An answer or a document is never one.
    pub fn unproven(&self) -> bool {
        match self {
            Delivery::Change { claims, .. } => !claims
                .iter()
                .any(|c| c.cites.iter().any(|h| h.kind() == Some(HandleKind::Output))),
            Delivery::Answer { .. } | Delivery::Document { .. } | Delivery::Result { .. } => false,
        }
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
            changes: Vec::new(),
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

/// The JSON Schema of `final_change` (S073).
pub fn final_change_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "summary": { "type": "string" },
            "claims": { "type": "array", "items": claim_schema() },
            "caveats": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["summary", "claims", "caveats"],
        "additionalProperties": false
    })
}

/// The caveat a change gets when none of its claims that stand cites what a command wrote (S073).
pub const NO_PROOF: &str = "No command's output shows that this change works: nothing was run to check it, or what ran is not cited.";

/// Why one citation, or one claim, does not stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unsupported {
    /// The claim cites nothing.
    NoCitation,
    /// A well-formed handle the run was never shown.
    NotShown,
    /// A Wiki page: pages orient, they never ground a claim.
    CodexPage,
    /// A raw key, composed rather than shown.
    RawKey,
    /// A page path.
    PagePath,
    /// What a command wrote, cited by an answer or a document: it can show a change worked, but it is
    /// no source (S073).
    CommandOutput,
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
    /// Whether the delivery was checked at all: false for an unchecked kind (S182), whose result says
    /// "Not source-checked" and is never shown as checked. Older runs, all checked, read back as true.
    #[serde(default = "checked_by_default")]
    pub checked: bool,
    pub claims: Vec<ClaimCheck>,
    #[serde(default)]
    pub judged: Option<Vec<Judgement>>,
    /// Deterministic warnings beside the verdict, such as a claim naming someone its sources never
    /// mention. They never change `verified`.
    #[serde(default)]
    pub warnings: Vec<Warning>,
}

/// A warning about one claim, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    /// The claim's place in [`Delivery::claims`].
    pub claim: usize,
    pub words: String,
    /// The name the warning is about, when it is one none of the claim's sources mentions: kept apart
    /// from the words so it can be counted (S098).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Words that start a sentence or join names but are not names themselves.
const NOT_NAMES: &[&str] = &[
    "the", "a", "an", "this", "that", "these", "those", "in", "on", "at", "by", "for", "of", "and",
    "but", "or", "when", "after", "before", "because", "if", "it", "he", "she", "they", "we",
    "his", "her", "their", "its", "as", "to", "from", "with", "then", "so",
];

/// Company endings dropped when matching a name.
const ENDINGS: &[&str] = &["ltd", "limited", "inc", "plc", "llc"];

/// The names a text mentions: runs of two or more capitalised words, leading joining words dropped.
pub fn names_in(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut run: Vec<String> = Vec::new();
    let flush = |run: &mut Vec<String>, names: &mut Vec<String>| {
        while run
            .first()
            .is_some_and(|w| NOT_NAMES.contains(&w.to_lowercase().as_str()))
        {
            run.remove(0);
        }
        if run.len() >= 2 {
            let name = run.join(" ");
            if !names.contains(&name) {
                names.push(name);
            }
        }
        run.clear();
    };
    for raw in text.split_whitespace() {
        let ends_phrase = raw.ends_with([',', '.', ';', ':', '!', '?', ')']);
        let word = raw
            .trim_matches(|c: char| !c.is_alphanumeric())
            .trim_end_matches("'s")
            .trim_end_matches("\u{2019}s");
        let capitalised = word.chars().next().is_some_and(char::is_uppercase)
            && word.chars().any(char::is_lowercase);
        if capitalised {
            run.push(word.to_string());
        } else {
            flush(&mut run, &mut names);
        }
        if ends_phrase {
            flush(&mut run, &mut names);
        }
    }
    flush(&mut run, &mut names);
    names
}

/// Whether `text` mentions `name`: the whole name, or its last word (a surname), without a company
/// ending.
fn mentions(text: &str, name: &str) -> bool {
    let text = text.to_lowercase();
    let mut words: Vec<String> = name.split_whitespace().map(str::to_lowercase).collect();
    while words.len() > 1 && words.last().is_some_and(|w| ENDINGS.contains(&w.as_str())) {
        words.pop();
    }
    let whole = words.join(" ");
    text.contains(&whole)
        || words
            .last()
            .is_some_and(|last| last.len() >= 3 && text.contains(last.as_str()))
}

/// Takes a list number the model wrote at the start of a claim (`3. `, `3) `) off its text: claims are
/// numbered where they are shown, so a written one shows twice. Text that only starts with a number,
/// such as a year, is kept.
pub fn strip_list_number(text: &str) -> &str {
    let digits = text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits == 0 || digits > 2 {
        return text;
    }
    let rest = &text[digits..];
    match rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")) {
        Some(after) => after.trim_start(),
        None => text,
    }
}

/// Takes a label of one of the plan's parts off the start of a heading or a paragraph an unchecked kind
/// wrote (S264): "Part 1 – the causes" reads "The causes". The parts are how the run divides its work,
/// never words for the person's document. Only a number the plan has, followed by a dash, a colon or a
/// full stop, or standing alone, is a label: "Part 2 of the plan slipped" is the writer's sentence and
/// is kept. Marks of markup before the label are kept in their place.
pub fn strip_part_label(text: &str, parts: usize) -> String {
    let lead = text.len()
        - text
            .trim_start_matches(|c: char| c.is_whitespace() || "#*_".contains(c))
            .len();
    let (marks, rest) = text.split_at(lead);
    let Some(after) = rest
        .get(..5)
        .filter(|p| p.eq_ignore_ascii_case("part "))
        .map(|_| &rest[5..])
    else {
        return text.to_string();
    };
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let n: usize = after[..digits].parse().unwrap_or(0);
    if n == 0 || n > parts {
        return text.to_string();
    }
    let after = after[digits..].trim_start();
    let body = match after.chars().next() {
        None => "",
        Some(c) if "–—-:.".contains(c) => after[c.len_utf8()..].trim_start(),
        // Closing marks of markup straight after the number: the label stood alone.
        Some(c) if "*_#".contains(c) && after.chars().all(|c| "*_# ".contains(c)) => {
            return String::new();
        }
        Some(_) => return text.to_string(),
    };
    let mut chars = body.chars();
    match chars.next() {
        Some(first) => format!("{marks}{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Takes handles (`N5`, `E12`, `ev_3`, `P2`) out of a claim's text, with any brackets left empty, and
/// returns the cleaned text and the handles it held. Handles belong only in a claim's `cites`.
pub fn strip_handles(text: &str) -> (String, Vec<String>) {
    let mut out = String::with_capacity(text.len());
    let mut found = Vec::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String, found: &mut Vec<String>| {
        if Handle::parse(word).kind().is_some() {
            found.push(std::mem::take(word));
        } else {
            out.push_str(word);
            word.clear();
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            flush(&mut word, &mut out, &mut found);
            out.push(c);
        }
    }
    flush(&mut word, &mut out, &mut found);
    if found.is_empty() {
        return (text.to_string(), found);
    }
    // Drop brackets left holding only separators, then tidy the spaces and punctuation around them.
    let mut cleaned = String::with_capacity(out.len());
    let chars: Vec<char> = out.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let close = match chars[i] {
            '(' => Some(')'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(close) = close
            && let Some(len) = chars[i + 1..].iter().position(|c| *c == close)
        {
            let inner: String = chars[i + 1..i + 1 + len].iter().collect();
            let rest = inner.replace("and", "");
            if rest.chars().all(|c| matches!(c, ',' | ';' | ' ' | '&')) {
                while cleaned.ends_with(' ') {
                    cleaned.pop();
                }
                i += len + 2;
                continue;
            }
        }
        cleaned.push(chars[i]);
        i += 1;
    }
    let mut tidy = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    for (from, to) in [
        (" .", "."),
        (" ,", ","),
        (" ;", ";"),
        (" :", ":"),
        (",,", ","),
        (", .", "."),
    ] {
        while tidy.contains(from) {
            tidy = tidy.replace(from, to);
        }
    }
    (tidy.trim().to_string(), found)
}

/// For each claim whose cited texts are known, warns about a name in the claim that none of them
/// mentions. A claim citing nothing with known text is not judged.
pub fn name_warnings(
    delivery: &Delivery,
    texts: &std::collections::BTreeMap<Handle, String>,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    for (i, claim) in delivery.claims().iter().enumerate() {
        let cited: Vec<&str> = claim
            .cites
            .iter()
            .filter_map(|h| texts.get(h).map(String::as_str))
            .collect();
        if cited.is_empty() {
            continue;
        }
        let joined = cited.join("\n");
        for name in names_in(&claim.text) {
            if !mentions(&joined, &name) {
                warnings.push(Warning {
                    claim: i,
                    words: format!(
                        "Claim {} names {name}, but none of the sources it cites mentions that name.",
                        i + 1
                    ),
                    name: Some(name),
                });
            }
        }
    }
    warnings
}

fn checked_by_default() -> bool {
    true
}

impl Verification {
    /// The record of a delivery of an unchecked kind (S182): nothing was checked, so nothing is
    /// verified and no claim is listed.
    pub fn unchecked() -> Verification {
        Verification {
            verified: false,
            checked: false,
            claims: Vec::new(),
            judged: None,
            warnings: Vec::new(),
        }
    }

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
            Unsupported::CodexPage => "it cited a Wiki page, which orients but is not evidence",
            Unsupported::CommandOutput => {
                "it cited what a command wrote, which can show a change worked but is not a source"
            }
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
        Delivery::Result { .. } => {}
    }
    let caveats: Vec<String> = dropped.iter().map(Dropped::caveat).collect();
    kept.caveats_mut().extend(caveats);
    (kept, dropped)
}

/// Checks every claim: a claim stands only if it cites at least one handle and every handle it cites
/// is a node, edge or evidence handle in the ledger. A Wiki page never stands, even when shown. What
/// a command wrote stands only in a change, which cites it as the proof the change worked (S073).
pub fn verify(delivery: &Delivery, ledger: &Ledger) -> Verification {
    let change = matches!(delivery, Delivery::Change { .. });
    let claims: Vec<ClaimCheck> = delivery
        .claims()
        .iter()
        .enumerate()
        .map(|(i, claim)| ClaimCheck {
            claim: i,
            problems: check_claim(claim, ledger, change),
        })
        .collect();
    Verification {
        verified: claims.iter().all(ClaimCheck::supported),
        checked: true,
        claims,
        judged: None,
        warnings: Vec::new(),
    }
}

fn check_claim(claim: &Claim, ledger: &Ledger, change: bool) -> Vec<Problem> {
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
                Written::Handle(HandleKind::Output) if !change => Some(Unsupported::CommandOutput),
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
            changes: vec![],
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
    fn a_list_number_written_into_a_claims_text_is_taken_off() {
        assert_eq!(
            strip_list_number("1. Position the offer."),
            "Position the offer."
        );
        assert_eq!(strip_list_number("10) Fix the facts."), "Fix the facts.");
        assert_eq!(
            strip_list_number("2026. A year of growth."),
            "2026. A year of growth."
        );
        assert_eq!(strip_list_number("3 offers lead."), "3 offers lead.");
        assert_eq!(strip_list_number("4.5% of revenue."), "4.5% of revenue.");
        assert_eq!(strip_list_number("Plain words."), "Plain words.");
    }

    #[test]
    fn handles_written_into_a_claims_text_are_taken_out() {
        assert_eq!(
            strip_handles(
                "The causal map records the furnace failure (N5) that delayed the cases [E2, ev_3]."
            ),
            (
                "The causal map records the furnace failure that delayed the cases.".to_string(),
                vec!["N5".to_string(), "E2".to_string(), "ev_3".to_string()]
            )
        );
        assert_eq!(
            strip_handles("N12 led to the delay."),
            ("led to the delay.".to_string(), vec!["N12".to_string()])
        );
        let plain = "The board met in room E12a on 5 March.";
        assert_eq!(strip_handles(plain), (plain.to_string(), vec![]));
    }

    #[test]
    fn names_are_runs_of_capitalised_words() {
        assert_eq!(
            names_in(
                "Helen Okafor decided, at the Exhibition Steering Group, to wait for Brackwater Cases Ltd."
            ),
            [
                "Helen Okafor",
                "Exhibition Steering Group",
                "Brackwater Cases Ltd"
            ]
        );
        assert!(names_in("The delay began in March.").is_empty());
        assert_eq!(names_in("The Lamp Room failed."), ["Lamp Room"]);
    }

    #[test]
    fn a_claim_naming_someone_its_sources_never_mention_is_warned_about_not_dropped() {
        let d = answer(vec![
            claim("Helen Okafor decided to postpone.", &["ev_1"]),
            claim("Aisha Brennan raised the risk.", &["ev_2"]),
            claim("Ms Okafor confirmed it.", &["ev_3"]),
            claim("Nobody knows who Jo Bloggs is.", &["ev_9"]),
        ]);
        let texts: std::collections::BTreeMap<Handle, String> = [
            ("ev_1", "\"The decision to postpone was mine.\""),
            ("ev_2", "Aisha Brennan, Collections Officer"),
            ("ev_3", "Dr Okafor wrote to confirm."),
        ]
        .iter()
        .map(|(h, t)| (Handle::parse(h), t.to_string()))
        .collect();
        let w = name_warnings(&d, &texts);
        assert_eq!(w.len(), 1, "{w:?}");
        assert_eq!(
            w[0].words,
            "Claim 1 names Helen Okafor, but none of the sources it cites mentions that name."
        );
        // The name is kept apart from the words, so it can be counted (S098).
        assert_eq!(w[0].name.as_deref(), Some("Helen Okafor"));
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

    fn change(claims: Vec<Claim>) -> Delivery {
        Delivery::Change {
            summary: "Fixed the date sort.".into(),
            claims,
            caveats: vec![],
        }
    }

    #[test]
    fn a_change_stands_on_the_command_output_it_was_shown_and_an_answer_never_does() {
        let shown = ledger(&["out_1", "ev_1"]);
        let v = verify(&change(vec![claim("The tests pass.", &["out_1"])]), &shown);
        assert!(v.verified, "{v:?}");
        // An output the run was never shown is forged, and refused like any other handle.
        let v = verify(&change(vec![claim("The tests pass.", &["out_7"])]), &shown);
        assert_eq!(v.claims[0].problems[0].why, Unsupported::NotShown);
        // In an answer, what a command wrote is no source, even when shown.
        let v = verify(
            &answer(vec![claim("The tests pass.", &["ev_1", "out_1"])]),
            &shown,
        );
        assert_eq!(v.claims[0].problems.len(), 1);
        assert_eq!(v.claims[0].problems[0].why, Unsupported::CommandOutput);
    }

    #[test]
    fn a_change_is_unproven_until_a_claim_cites_a_commands_output() {
        assert!(change(vec![claim("Renamed the field.", &["ev_1"])]).unproven());
        assert!(change(vec![]).unproven());
        assert!(!change(vec![claim("The tests pass.", &["out_2"])]).unproven());
        assert!(!answer(vec![claim("Said.", &["ev_1"])]).unproven());
    }

    #[test]
    fn a_change_reply_parses_and_its_schema_requires_the_summary() {
        let ok = Delivery::parse_change(
            r#"{"summary":"Sorted by date.","claims":[{"text":"Tests pass.","cites":["out_1"]}],"caveats":[]}"#,
        );
        assert!(
            matches!(ok, Ok(Delivery::Change { ref summary, ref claims, .. }) if summary == "Sorted by date." && claims.len() == 1)
        );
        assert!(Delivery::parse_change(r#"{"claims":[]}"#).is_err());
        assert_eq!(
            final_change_schema()["required"],
            json!(["summary", "claims", "caveats"])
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
