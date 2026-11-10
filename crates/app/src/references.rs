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
use cc_research::{Checked, GatewayLookup, Reference, Source};
use std::collections::{BTreeMap, BTreeSet};

/// What the dialog names the lookup as.
pub const CHECK_REFERENCES: &str = "check_references";

/// The most references of one answer that are looked up (`assumption`); the rest are marked, saying so.
pub const LOOKED_UP_MAX: usize = 20;

/// Where a reference was written: a claim, by its place in the answer, or a caveat.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Claim(usize),
    Caveat,
}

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
    /// search is off, or the person, asked in the app's own dialog, did not say yes. `present` is false
    /// for a run nobody watches, which has nobody to ask.
    async fn lookup_held_back(
        &self,
        private: bool,
        present: bool,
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
        match dialog.confirm(confirmation(references)).await {
            Confirmed::Allowed => None,
            Confirmed::NotAllowed => {
                Some("you did not allow the lookup, so nothing was looked up".into())
            }
            Confirmed::Failed(why) => Some(format!(
                "the app's dialog could not be shown ({}), so nothing was looked up",
                why.trim().trim_end_matches('.')
            )),
        }
    }

    /// Checks every scholarly reference `report` gives and marks each that is not verified: beside its
    /// claim ([`crate::CitedClaim::references`]) and among the answer's warnings, or, for one a caveat
    /// gives, as a caveat of its own. The same reference written twice is looked up once; a citation in
    /// passing of a reference the answer gives in full follows that reference. An answer that gives no
    /// reference asks nothing and is left as it was.
    pub(crate) async fn check_references(
        &self,
        project: &str,
        private: bool,
        present: bool,
        report: &mut AnswerReport,
    ) {
        let mut found: Vec<(Place, Reference)> = Vec::new();
        for (i, claim) in report.claims.iter().enumerate() {
            found.extend(
                cc_research::references_in(&claim.text)
                    .into_iter()
                    .map(|r| (Place::Claim(i), r)),
            );
        }
        for caveat in &report.caveats {
            found.extend(
                cc_research::references_in(caveat)
                    .into_iter()
                    .map(|r| (Place::Caveat, r)),
            );
        }
        // A citation in passing ("Tarn et al. (2019)") of a reference given in full is that reference.
        let in_full: BTreeSet<String> = found
            .iter()
            .filter(|(_, r)| r.can_be_looked_up())
            .filter_map(|(_, r)| r.cited_as())
            .collect();
        found.retain(|(_, r)| {
            r.can_be_looked_up() || !r.cited_as().is_some_and(|c| in_full.contains(&c))
        });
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
            false => self.lookup_held_back(private, present, &asked).await,
        };
        let lookup = GatewayLookup {
            gateway: self.gateway(),
            project: Some(project),
        };
        let mut checked: BTreeMap<String, Checked> = BTreeMap::new();
        for (i, r) in distinct.iter().enumerate() {
            let result = match &held_back {
                Some(why) => Checked::not_looked_up(why.clone()),
                None if i >= LOOKED_UP_MAX => Checked::not_looked_up(format!(
                    "only the first {LOOKED_UP_MAX} references of an answer are looked up"
                )),
                None => cc_research::check(&lookup, &self.reference_endpoints, r).await,
            };
            checked.insert(r.key(), result);
        }
        let mut caveats: Vec<String> = Vec::new();
        for (place, r) in &found {
            let mark = match checked.get(&r.key()) {
                Some(result) => result.mark(r),
                // One with nothing to look up: nothing is asked, and it says so.
                None => cc_research::check(&lookup, &self.reference_endpoints, r)
                    .await
                    .mark(r),
            };
            let Some(mark) = mark else { continue };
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
        report.caveats.extend(caveats);
    }
}
