//! The scholarly references an answer gives, checked before the answer is shown (S083): each is found in
//! its claims and caveats and looked up at Crossref, then OpenAlex, through the gateway as a search. One
//! that is not borne out there, or could not be looked up, is marked "Reference not verified" beside its
//! claim, with why; none is ever left looking checked when it was not.
//!
//! A lookup sends the reference's DOI, or its title, first author and year, to two public hosts. So it
//! goes out only as a search may: never for a Private project, only under "Web search on", and only on
//! the person's yes in the app's own dialog, which shows exactly what would be sent and to whom, once an
//! answer. With nobody there to ask, nothing is looked up and every reference is marked.
//!
//! Specified on the Causal Companion wiki: Product/Experience/Research-and-Web.md.

use crate::confirm::{Confirmation, Confirmed};
use crate::{AnswerReport, App};
use cc_egress::Mode;
use cc_host::Cancel;
use cc_research::{Checked, GatewayLookup, Reference, Source};
use std::collections::BTreeMap;
use std::time::Duration;

/// What the dialog names the lookup as.
pub const CHECK_REFERENCES: &str = "check_references";

/// The most references of one answer that are looked up (`assumption`); the rest are marked, saying so.
pub const LOOKED_UP_MAX: usize = 20;

/// How long an answer's lookups may go on starting, from the person's yes (`assumption`). The answer
/// is held back while they run, so once they have taken this long no other is started and the rest
/// are marked, saying so: a source that is slow or silent holds the answer for this and the one lookup
/// under way, which the gateway's own limit on a search ends.
pub const LOOKUPS_WITHIN: Duration = Duration::from_secs(60);

/// Where a reference was written: a claim, by its place in the answer, or a caveat.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Claim(usize),
    Caveat,
}

/// Why nothing more is looked up once the run is stopped.
const STOPPED: &str = "the run was stopped, so this was not looked up";

/// The dialog for looking `references` up: what is sent for each, exactly, and who receives it.
fn confirmation(references: &[&Reference]) -> Confirmation {
    let sent: Vec<String> = references.iter().filter_map(|r| r.sent()).collect();
    Confirmation {
        tool: CHECK_REFERENCES.into(),
        action: match sent.len() {
            1 => "Look up the scholarly reference this answer gives, to check that it exists as written.".into(),
            n => format!(
                "Look up the {n} scholarly references this answer gives, to check that each exists as written."
            ),
        },
        text: sent.join("\n"),
        receiver: format!(
            "{} (api.crossref.org), then {} (api.openalex.org) for a reference Crossref does not bear out",
            Source::Crossref.name(),
            Source::OpenAlex.name()
        ),
        about: crate::About::Call,
    }
}

impl App {
    /// The app reaching Crossref and OpenAlex at `endpoints`, in place of their own addresses: for
    /// tests, so none reaches the internet.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_reference_endpoints(mut self, endpoints: cc_research::ReferenceEndpoints) -> Self {
        self.reference_endpoints = endpoints;
        self
    }

    /// Why this answer's references are not looked up, if they are not: the project is Private, web
    /// search is off, or the person, asked in the app's own dialog, did not say yes or stopped the run
    /// while it asked. `present` is false for a run nobody watches, which has nobody to ask.
    async fn lookup_held_back(
        &self,
        private: bool,
        present: bool,
        cancel: &Cancel,
        references: &[&Reference],
    ) -> Option<String> {
        if private {
            return Some("this project is Private, so nothing is looked up for it".into());
        }
        if self.gateway().config().mode != Mode::WebOn {
            return Some("web search is off, so nothing was looked up".into());
        }
        let dialog = self
            .confirm()
            .filter(|_| present && self.allowlist().is_none());
        let Some(dialog) = dialog else {
            return Some("nobody was there to allow the lookup, so nothing was looked up".into());
        };
        match cancel.until(dialog.confirm(confirmation(references))).await {
            Some(Confirmed::Allowed) => None,
            Some(Confirmed::NotAllowed) => {
                Some("you did not allow the lookup, so nothing was looked up".into())
            }
            Some(Confirmed::Failed(why)) => Some(format!(
                "the app's dialog could not be shown ({}), so nothing was looked up",
                why.trim().trim_end_matches('.')
            )),
            None => Some(STOPPED.into()),
        }
    }

    /// Checks every scholarly reference `report` gives and marks each that is not verified: beside its
    /// claim ([`crate::CitedClaim::references`]) and among the answer's warnings, or, for one a caveat
    /// gives, as a caveat of its own. The same reference written twice is looked up once. A citation in
    /// passing of a reference the answer gives in full carries that reference's mark, wherever it is
    /// written; names and a year that cite no such reference are not taken for one. The lookups stop
    /// when the run is stopped, and none starts after [`LOOKUPS_WITHIN`]; what was not looked up says
    /// so. An answer that gives no reference asks nothing and is left as it was.
    pub(crate) async fn check_references(
        &self,
        project: &str,
        private: bool,
        present: bool,
        cancel: &Cancel,
        report: &mut AnswerReport,
    ) {
        self.check_references_within(project, private, present, cancel, LOOKUPS_WITHIN, report)
            .await
    }

    /// [`App::check_references`], no lookup starting once they have taken `within`.
    pub(crate) async fn check_references_within(
        &self,
        project: &str,
        private: bool,
        present: bool,
        cancel: &Cancel,
        within: Duration,
        report: &mut AnswerReport,
    ) {
        // Each place's references, then its names and a year that may cite one.
        let mut found: Vec<(Place, Reference)> = Vec::new();
        let mut possible: Vec<(Place, Reference)> = Vec::new();
        let texts = report
            .claims
            .iter()
            .enumerate()
            .map(|(i, claim)| (Place::Claim(i), claim.text.as_str()))
            .chain(report.caveats.iter().map(|c| (Place::Caveat, c.as_str())));
        for (place, text) in texts {
            let in_text = cc_research::find(text);
            found.extend(in_text.references.into_iter().map(|r| (place, r)));
            possible.extend(in_text.possible.into_iter().map(|r| (place, r)));
        }
        if found.is_empty() {
            return;
        }
        let mut distinct: Vec<&Reference> = Vec::new();
        for (_, r) in found.iter().filter(|(_, r)| r.can_be_looked_up()) {
            if !distinct.iter().any(|d| d.key() == r.key()) {
                distinct.push(r);
            }
        }
        let asked: Vec<&Reference> = distinct.iter().take(LOOKED_UP_MAX).copied().collect();
        let held_back = match asked.is_empty() {
            true => None,
            false => {
                self.lookup_held_back(private, present, cancel, &asked)
                    .await
            }
        };
        let lookup = GatewayLookup {
            gateway: self.gateway(),
            project: Some(project),
        };
        let began = std::time::Instant::now();
        // Why the lookups ended early, once they have: the rest are not looked up either.
        let mut ended: Option<String> = None;
        let mut checked: BTreeMap<String, Checked> = BTreeMap::new();
        for (i, r) in distinct.iter().enumerate() {
            let result = match held_back.as_ref().or(ended.as_ref()) {
                Some(why) => Checked::not_looked_up(why.clone()),
                None if i >= LOOKED_UP_MAX => Checked::not_looked_up(format!(
                    "only the first {LOOKED_UP_MAX} references of an answer are looked up"
                )),
                None if began.elapsed() >= within => {
                    let why = format!(
                        "the answer's lookups had taken {} seconds, so this was not looked up",
                        within.as_secs()
                    );
                    ended = Some(why.clone());
                    Checked::not_looked_up(why)
                }
                None => {
                    let one = cc_research::check(&lookup, &self.reference_endpoints, r);
                    match cancel.until(one).await {
                        Some(result) => result,
                        None => {
                            ended = Some(STOPPED.into());
                            Checked::not_looked_up(STOPPED)
                        }
                    }
                }
            };
            checked.insert(r.key(), result);
        }
        // One with nothing to look up: nothing is asked of a source, and it says so.
        let nothing_to_ask =
            |r: &Reference| Checked::not_looked_up("it gives no title or DOI to look up").mark(r);
        let mut caveats: Vec<String> = Vec::new();
        let sure = found.iter().map(|(place, r)| (place, r, true));
        let unsure = possible.iter().map(|(place, r)| (place, r, false));
        for (place, r, sure) in sure.chain(unsure) {
            let marks: Vec<String> = match checked.get(&r.key()) {
                Some(result) if r.can_be_looked_up() => result.mark(r).into_iter().collect(),
                // A citation in passing carries the mark of each reference in full it cites: never
                // clean beside one that is not verified. Citing none, it is marked itself where it is
                // unmistakably a citation, and is otherwise no reference at all.
                _ => {
                    let cited: Vec<&&Reference> = distinct.iter().filter(|d| r.cites(d)).collect();
                    match (cited.is_empty(), sure) {
                        (false, _) => cited
                            .iter()
                            .filter_map(|d| checked.get(&d.key()).and_then(|c| c.mark(d)))
                            .collect(),
                        (true, true) => nothing_to_ask(r).into_iter().collect(),
                        (true, false) => Vec::new(),
                    }
                }
            };
            for mark in marks {
                match place {
                    Place::Claim(i) => {
                        if !report.claims[*i].references.contains(&mark) {
                            report.warnings.push(format!("Claim {}: {mark}", i + 1));
                            report.claims[*i].references.push(mark);
                        }
                    }
                    Place::Caveat => {
                        if !caveats.contains(&mark) {
                            caveats.push(mark);
                        }
                    }
                }
            }
        }
        report.caveats.extend(caveats);
    }
}
