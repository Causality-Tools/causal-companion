//! The build of the decision model a project's saved steps stand on (S397).
//!
//! What the map keeps of a passage (its skim, the things, causes and names found in it, how its
//! pairs were classified) is the decision model's answer, and stands only for the build that gave
//! it: another digest or another precision is another model, whatever its name. The versions those
//! steps keep their records under name the model alone, so each build a project has met is kept
//! here, and every build but the first known of a model adds its mark to the versions. The first
//! adds none: what a folder held before this was kept stands as it was, and is not asked again.
//!
//! A part a host does not give, its digest or its precision, is not a change: it is filled in
//! once learned, and only a part known both times and different makes another build.

use cc_store::{Migrations, ProjectStore};

use crate::ExtractError;

pub const BUILD_MIGRATIONS: Migrations = (
    "decision_build",
    &["CREATE TABLE decision_build (
        n INTEGER PRIMARY KEY AUTOINCREMENT,
        model TEXT NOT NULL,
        digest TEXT NOT NULL DEFAULT '',
        quantisation TEXT NOT NULL DEFAULT '',
        last INTEGER NOT NULL DEFAULT 0
    );"],
);

/// What a build adds to the versions a map's decision steps keep their records under; nothing for
/// the build a project's records already stand on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stood {
    /// For a version that names its model: empty for the first build known of the model.
    named: String,
    /// For a version that names no model: empty for the first model and build the project met.
    unnamed: String,
}

impl Stood {
    /// `under` for a step whose version names its model: the things, the causes and the names.
    pub fn named(&self, under: &str) -> String {
        marked(under, &self.named)
    }

    /// The digest a skim's cards are kept under: the model's own, with the build's mark where the
    /// same digest is served at another precision.
    pub fn digest(&self, digest: &str) -> String {
        marked(digest, &self.named)
    }

    /// `under` for a step whose version names no model: the classifying of pairs.
    pub fn unnamed(&self, under: &str) -> String {
        marked(under, &self.unnamed)
    }
}

fn marked(under: &str, mark: &str) -> String {
    match mark.is_empty() {
        true => under.to_string(),
        false => format!("{under}|build {mark}"),
    }
}

struct Build {
    n: i64,
    model: String,
    digest: String,
    quantisation: String,
    last: bool,
}

/// Whether two readings of one part can be the same: an unknown one never differs.
fn agrees(kept: &str, now: &str) -> bool {
    kept.is_empty() || now.is_empty() || kept == now
}

/// The build `model` answers as now, among those the project has met, and so what its steps'
/// versions carry. `digest` and `quantisation` are as the host gave them, empty where it gave
/// none. A build not met before is recorded; one met with a part unknown has it filled in.
pub fn stood_on(
    store: &ProjectStore,
    model: &str,
    digest: &str,
    quantisation: &str,
) -> Result<Stood, ExtractError> {
    store.migrate(BUILD_MIGRATIONS)?;
    let mut builds = Vec::new();
    for r in &store.db().rows(
        "SELECT n, model, digest, quantisation, last FROM decision_build ORDER BY n",
        &[],
    )? {
        builds.push(Build {
            n: r.int(0)?,
            model: r.text(1)?.to_string(),
            digest: r.text(2)?.to_string(),
            quantisation: r.text(3)?.to_string(),
            last: r.int(4)? != 0,
        });
    }
    let first_of_all = builds.first().map(|b| b.n);
    let first_of_model = builds.iter().find(|b| b.model == model).map(|b| b.n);
    // The build last answered as comes first where several could be this one (a host that gives
    // no digest), then the earliest.
    let mut fitting: Vec<&Build> = builds
        .iter()
        .filter(|b| {
            b.model == model && agrees(&b.digest, digest) && agrees(&b.quantisation, quantisation)
        })
        .collect();
    fitting.sort_by_key(|b| (!b.last, b.n));
    let n = match fitting.first() {
        Some(b) => {
            if (b.digest.is_empty() && !digest.is_empty())
                || (b.quantisation.is_empty() && !quantisation.is_empty())
            {
                store.db().exec(
                    "UPDATE decision_build SET digest = ?1, quantisation = ?2 WHERE n = ?3",
                    &[
                        (if b.digest.is_empty() {
                            digest
                        } else {
                            &b.digest
                        })
                        .into(),
                        (if b.quantisation.is_empty() {
                            quantisation
                        } else {
                            &b.quantisation
                        })
                        .into(),
                        b.n.into(),
                    ],
                )?;
            }
            b.n
        }
        None => {
            store.db().exec(
                "INSERT INTO decision_build (model, digest, quantisation) VALUES (?1, ?2, ?3)",
                &[model.into(), digest.into(), quantisation.into()],
            )?;
            store
                .db()
                .rows("SELECT max(n) FROM decision_build", &[])?
                .first()
                .map(|r| r.int(0))
                .transpose()?
                .unwrap_or(1)
        }
    };
    store.db().exec(
        "UPDATE decision_build SET last = (n = ?1) WHERE model = ?2",
        &[n.into(), model.into()],
    )?;
    Ok(Stood {
        named: match first_of_model {
            Some(first) if first != n => format!("#{n}"),
            _ => String::new(),
        },
        unnamed: match first_of_all {
            Some(first) if first != n => format!("{model}#{n}"),
            _ => String::new(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_part_known_both_times_and_different_makes_another_build() {
        let (_data, store) = cc_store::testing::temp_project("build").unwrap();
        let plain = Stood::default();
        // The first build known of a model adds nothing: what the folder holds stands on it.
        assert_eq!(stood_on(&store, "decider", "", "").unwrap(), plain);
        // Its digest and precision, once learned, are filled in and change nothing.
        assert_eq!(stood_on(&store, "decider", "sha:a", "").unwrap(), plain);
        assert_eq!(stood_on(&store, "decider", "sha:a", "Q8").unwrap(), plain);
        assert_eq!(stood_on(&store, "decider", "", "Q8").unwrap(), plain);
        // Another digest is another build, with its precision not yet measured again...
        let other = stood_on(&store, "decider", "sha:b", "").unwrap();
        assert_ne!(other, plain);
        assert_eq!(other.named("v"), "v|build #2");
        assert_eq!(other.unnamed("v"), "v|build decider#2");
        // ...and stays that build once it is.
        assert_eq!(stood_on(&store, "decider", "sha:b", "Q8").unwrap(), other);
        // The same digest at another precision is a third.
        let third = stood_on(&store, "decider", "sha:b", "Q4").unwrap();
        assert_ne!(third, other);
        assert_ne!(third, plain);
        // A host that gives no digest is taken for the build last answered as.
        assert_eq!(stood_on(&store, "decider", "", "").unwrap(), third);
        // The first build back again is the first build.
        assert_eq!(stood_on(&store, "decider", "sha:a", "Q8").unwrap(), plain);
        // Another model's first build marks only a version that names no model.
        let second = stood_on(&store, "other", "sha:z", "").unwrap();
        assert_eq!(second.named("v"), "v");
        assert_eq!(second.unnamed("v"), "v|build other#4");
    }
}
