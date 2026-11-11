//! Tier B (S117): a first-party module's code, compiled into the app, as `sdk` traits. A tier B crate
//! depends on this crate only and implements [`TierB`]: it is handed a typed [`View`] of the project's
//! graph and returns [`Finding`]s, each with its code and the handles it rests on. It calls no model and
//! touches no storage (the gate's scan holds it to that); the host validates every finding
//! ([`accept`]) before it writes one. The composition roots compile a crate in and register it under
//! its module's id; nothing else names it. [`testkit::conformance`] is what a crate's own tests run.

use crate::{Check, Manifest, Problem, Tier};
use std::collections::{BTreeMap, BTreeSet};

/// A thing in a typed view: the handle it is known by, its kind (a base type or `id.TYPE`), its name
/// and its attributes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thing {
    pub handle: String,
    pub kind: String,
    pub name: String,
    pub attributes: BTreeMap<String, String>,
}

/// A link in a typed view, between two things' handles.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Link {
    pub kind: String,
    pub from: String,
    pub to: String,
}

/// What the host hands a module's code: the things and links it may look at, by handle, and nothing
/// else. A module gets no path, no project id and no tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub things: Vec<Thing>,
    pub links: Vec<Link>,
}

impl View {
    /// Whether the view holds a thing by this handle.
    pub fn holds(&self, handle: &str) -> bool {
        self.things.iter().any(|t| t.handle == handle)
    }
}

/// What a check found: the code it raises, the handles of the things it rests on, and what it says.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub code: String,
    pub handles: Vec<String>,
    pub words: String,
}

/// One deterministic check of a tier B module: the same view always gives the same findings.
pub trait BuiltIn: Send + Sync {
    fn run(&self, view: &View) -> Vec<Finding>;
}

/// A tier B module's code: the id of the manifest it belongs to, and its built-in checks, each under
/// the name its manifest's `builtIn` gives it.
pub trait TierB: Send + Sync {
    fn id(&self) -> &str;
    fn built_ins(&self) -> Vec<(&str, &dyn BuiltIn)>;
}

/// What a module's code lacks for its manifest: each `builtIn` check the manifest names that the code
/// does not register, and a manifest that is not its own or not tier B. Empty when the two fit.
pub fn fits(manifest: &Manifest, code: &dyn TierB) -> Vec<Problem> {
    let mut found = Vec::new();
    let say = |field: String, words: String| Problem { field, words };
    if manifest.tier != Tier::B {
        found.push(say(
            "tier".into(),
            format!(
                "only a tier B module has code compiled in; this one is tier {}",
                manifest.tier.letter()
            ),
        ));
    }
    if code.id() != manifest.id {
        found.push(say(
            "id".into(),
            format!("the code compiled in is registered as {}", code.id()),
        ));
    }
    let names: BTreeSet<&str> = code.built_ins().into_iter().map(|(n, _)| n).collect();
    for (i, c) in manifest.checks.iter().enumerate() {
        if let Some(name) = &c.built_in
            && !names.contains(name.as_str())
        {
            found.push(say(
                format!("checks[{i}].builtIn"),
                format!("the code compiled in has no check called {name}"),
            ));
        }
    }
    found
}

/// The host's check of what a module's code returned for `check` over `view`: a finding raising
/// another code than the manifest declares, resting on no handle, or on one the view does not hold, is
/// refused and said; the rest are kept, sorted.
pub fn accept(check: &Check, view: &View, found: Vec<Finding>) -> (Vec<Finding>, Vec<Problem>) {
    let mut kept = Vec::new();
    let mut refused = Vec::new();
    let at = format!("check {}", check.code);
    for f in found {
        let why = if f.code != check.code {
            Some(format!(
                "raised {}, which is not the code it declares",
                f.code
            ))
        } else if f.handles.is_empty() {
            Some("found something resting on no handle".to_string())
        } else {
            f.handles
                .iter()
                .find(|h| !view.holds(h))
                .map(|h| format!("named {h}, which the view it was handed does not hold"))
        };
        match why {
            Some(words) => refused.push(Problem {
                field: at.clone(),
                words,
            }),
            None => kept.push(f),
        }
    }
    kept.sort();
    kept.dedup();
    (kept, refused)
}

/// Runs every built-in check `manifest` names on `view` through `code`, each one's findings accepted
/// by the host ([`accept`]). A check the code does not register, and every finding refused, is said.
pub fn run_checks(
    manifest: &Manifest,
    code: &dyn TierB,
    view: &View,
) -> (Vec<Finding>, Vec<Problem>) {
    let built_ins = code.built_ins();
    let mut kept = Vec::new();
    let mut refused = Vec::new();
    for (i, c) in manifest.checks.iter().enumerate() {
        let Some(name) = &c.built_in else {
            continue;
        };
        let Some((_, check)) = built_ins.iter().find(|(n, _)| n == name) else {
            refused.push(Problem {
                field: format!("checks[{i}].builtIn"),
                words: format!("the code compiled in has no check called {name}"),
            });
            continue;
        };
        let (k, r) = accept(c, view, check.run(view));
        kept.extend(k);
        refused.extend(r);
    }
    kept.sort();
    (kept, refused)
}

/// The test kit a tier B crate's own tests run, carried from causality-tools' module conformance.
pub mod testkit {
    use super::{TierB, View, fits, run_checks};
    use crate::{Manifest, Problem};
    use std::collections::BTreeSet;

    /// Every way `code` fails its `manifest` on `sample`, a view an author makes for it: the manifest
    /// not tier B or not the code's id; a `builtIn` check it names that the code lacks, or one the code
    /// registers twice or that no manifest check names (it would never run); a finding the host would
    /// refuse; and findings that differ between two runs on the same view, or on the view in another
    /// order. Empty when the code conforms.
    pub fn conformance(manifest: &Manifest, code: &dyn TierB, sample: &View) -> Vec<Problem> {
        let mut found = fits(manifest, code);
        let named: BTreeSet<&str> = manifest
            .checks
            .iter()
            .filter_map(|c| c.built_in.as_deref())
            .collect();
        let mut seen = BTreeSet::new();
        for (name, _) in code.built_ins() {
            if !seen.insert(name) {
                found.push(Problem {
                    field: "checks".into(),
                    words: format!("the code registers {name} twice"),
                });
            }
            if !named.contains(name) {
                found.push(Problem {
                    field: "checks".into(),
                    words: format!(
                        "the code registers {name}, which no check of the manifest names"
                    ),
                });
            }
        }
        let (first, refused) = run_checks(manifest, code, sample);
        found.extend(refused);
        let (again, _) = run_checks(manifest, code, sample);
        let mut reversed = sample.clone();
        reversed.things.reverse();
        reversed.links.reverse();
        let (other_order, _) = run_checks(manifest, code, &reversed);
        if first != again || first != other_order {
            found.push(Problem {
                field: "checks".into(),
                words: "the same view gave other findings: a check must be deterministic".into(),
            });
        }
        found
    }
}
