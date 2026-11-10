//! Shared projects feed the person-wide graph (S048): after each map a Shared project's things, links
//! and evidence replace what it gave before, in the person's own file; a Private project gives
//! nothing, and marking a project Private or deleting it takes out what it gave. The same person or
//! organisation in two Shared projects is asked of System One and joined when it is sure, else listed
//! for the person, who confirms or rejects; a pair they part is never put forward again.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Causal-Graph.md (the person-wide graph).

use crate::work::{Routes, graph_error};
use crate::{App, Result};
use cc_catalogue::{Catalogued, Entry};
use cc_graph::{
    Graph, NodeId, PERSON_WIDE_LINE, PERSON_WIDE_PAIR_CAP, PersonWide, PwCounts, PwNode, PwRef,
};
use cc_models::{Answer, DecisionModel, OllamaSystemOne};
use cc_store::{PersonStore, ProjectEntry, ProjectStore};

/// What a map did for the person-wide graph.
#[derive(Debug, Clone, PartialEq)]
pub enum PersonWideFed {
    /// The project is Private: nothing of it is in the person-wide graph.
    Private,
    /// What the project now gives, and what joining the same things across projects did.
    Fed {
        counts: PwCounts,
        joining: PersonWideJoining,
    },
    /// It could not be updated, and why; the next map tries again.
    Failed(String),
}

/// How the same people and organisations across Shared projects were joined.
#[derive(Debug, Clone, PartialEq)]
pub enum PersonWideJoining {
    /// No pair waits to be judged: nothing was asked.
    Nothing,
    /// Pairs wait, but they were not judged, and why, in plain words.
    Skipped(String),
    Ran(PersonWideJoined),
}

/// What one pass of joining across projects did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonWideJoined {
    /// The System One model, and its host's address (`host:port`).
    pub model: String,
    pub host: String,
    pub judged: usize,
    pub linked: usize,
    /// Pairs it was not sure enough of, left for the person to decide.
    pub unsure: usize,
    /// Pairs past one pass's cap, asked at the next.
    pub waiting: usize,
    /// Pairs that could not be judged, each with why; they are asked again next time.
    pub failures: Vec<String>,
}

impl PersonWideJoining {
    /// The joining in a sentence.
    pub fn words(&self) -> String {
        match self {
            PersonWideJoining::Nothing => {
                "No two of your Shared projects name the same person or organisation that is not yet decided.".into()
            }
            PersonWideJoining::Skipped(why) => {
                format!(
                    "The same people and organisations across your Shared projects were not joined: {why}."
                )
            }
            PersonWideJoining::Ran(j) => {
                let mut words = format!(
                    "The same people and organisations across your Shared projects: {} joined and {} left for you to decide, of {} pairs judged by System One ({} at {}).",
                    j.linked, j.unsure, j.judged, j.model, j.host
                );
                if j.waiting > 0 {
                    words.push_str(&format!(" {} more wait for the next map.", j.waiting));
                }
                if !j.failures.is_empty() {
                    words.push_str(&format!(
                        " {} could not be judged and are asked again next time.",
                        j.failures.len()
                    ));
                }
                words
            }
        }
    }
}

impl PersonWideFed {
    /// What happened, in the person's words.
    pub fn words(&self) -> String {
        match self {
            PersonWideFed::Private => {
                "This project is Private, so nothing of it is in your person-wide graph.".into()
            }
            PersonWideFed::Fed { counts, joining } => format!(
                "Your person-wide graph holds this project's {} things and {} links, with {} quotes. {}",
                counts.nodes,
                counts.edges,
                counts.evidence,
                joining.words()
            ),
            PersonWideFed::Failed(why) => format!(
                "Your person-wide graph was not updated: {} The next map tries again.",
                why.trim()
            ),
        }
    }

    /// What a map's summary says of it: nothing unless pairs were judged or wait, or it failed.
    pub fn note(&self) -> Option<String> {
        match self {
            PersonWideFed::Private
            | PersonWideFed::Fed {
                joining: PersonWideJoining::Nothing,
                ..
            } => None,
            PersonWideFed::Fed { joining, .. } => Some(joining.words()),
            PersonWideFed::Failed(_) => Some(self.words()),
        }
    }
}

/// A thing of the person-wide graph, with the project it came from by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedThing {
    /// The project's id and its name.
    pub project: String,
    pub project_name: String,
    /// The thing's id in that project, such as `PERSON:helen okafor`.
    pub id: String,
    pub kind: String,
    pub name: String,
}

impl SharedThing {
    /// "Helen Okafor (person, in One)".
    pub fn words(&self) -> String {
        format!(
            "{} ({}, in {})",
            self.name,
            self.kind.to_lowercase(),
            self.project_name
        )
    }
}

/// Two things in two projects that are one.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedJoin {
    pub a: SharedThing,
    pub b: SharedThing,
    pub reason: String,
    pub probability: Option<f64>,
}

/// Two things in two projects that may be one, for the person to confirm or reject.
#[derive(Debug, Clone, PartialEq)]
pub struct SharedUnsure {
    pub a: SharedThing,
    pub b: SharedThing,
    pub probability: f64,
    pub matched: String,
}

impl SharedUnsure {
    /// "Helen Okafor (person, in One) and Dr Helen Okafor (person, in Two) may be the same: …".
    pub fn words(&self) -> String {
        format!(
            "{} and {} may be the same: System One gave it a probability of {:.2}; they match on {}.",
            self.a.words(),
            self.b.words(),
            self.probability,
            self.matched
        )
    }
}

/// One project's part of the person-wide graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedFeed {
    pub project: String,
    pub project_name: String,
    pub counts: PwCounts,
}

/// The person-wide graph as the person reads it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PersonWideState {
    pub feeds: Vec<SharedFeed>,
    pub joined: Vec<SharedJoin>,
    pub unsure: Vec<SharedUnsure>,
}

/// Takes everything `project` gave out of the person-wide graph: when it is marked Private, and when
/// it is deleted.
pub(crate) fn leave_person_wide(person: &PersonStore, project: &str) -> Result<PwCounts> {
    PersonWide::open(person)
        .map_err(graph_error)?
        .remove(project)
        .map_err(graph_error)
}

/// Puts what `store`'s map holds in place of what `project` gave the person-wide graph before. A
/// project that is Private, or no longer listed, gives nothing and what it gave is taken out: the
/// mark is read now, and again once written, so a project marked Private while it was being mapped
/// leaves nothing behind.
pub(crate) fn feed_person_wide(
    person: &PersonStore,
    project: &str,
    store: &ProjectStore,
) -> Result<Option<PwCounts>> {
    let shared = |person: &PersonStore| -> Result<bool> {
        Ok(person
            .projects()?
            .iter()
            .any(|p| p.id == project && !p.private))
    };
    let pw = PersonWide::open(person).map_err(graph_error)?;
    if !shared(person)? {
        pw.remove(project).map_err(graph_error)?;
        return Ok(None);
    }
    let given = Graph::new(store)
        .map_err(graph_error)?
        .contribution()
        .map_err(graph_error)?;
    let counts = pw.replace(project, &given).map_err(graph_error)?;
    if !shared(person)? {
        pw.remove(project).map_err(graph_error)?;
        return Ok(None);
    }
    Ok(Some(counts))
}

/// A project marked Shared again joins the person-wide graph at once when its file can be read as
/// this app keeps it; one that cannot (never mapped by this version, or gone) joins at its next map.
pub(crate) fn rejoin_person_wide(person: &PersonStore, project: &str) -> Result<Option<PwCounts>> {
    let Ok(store) = person.open_project_to_read(project) else {
        return Ok(None);
    };
    // Read only: a file whose map is older than this app cannot be brought up to date from here.
    if Graph::new(&store).is_err() {
        return Ok(None);
    }
    feed_person_wide(person, project, &store)
}

fn unanswered(why: &str) -> Entry {
    Entry::new(
        "app/system-one-unanswered",
        format!("System One could not judge this pair: {why}."),
        "It is asked again at the next map.",
    )
}

impl App {
    /// Feeds the person-wide graph after a map of `project`, then asks System One about the same
    /// people and organisations across the Shared projects. A Private project gives nothing. Nothing
    /// here fails the map: what went wrong is said, and the next map tries again. With `not_joined`
    /// (why: the map was stopped, or lost its host) only the copy is made.
    pub(crate) async fn feed_after_map(
        &self,
        project: &ProjectEntry,
        store: &ProjectStore,
        routes: &Routes,
        not_joined: Option<&str>,
    ) -> PersonWideFed {
        let counts = match feed_person_wide(&self.person, &project.id, store) {
            Ok(Some(counts)) => counts,
            Ok(None) => return PersonWideFed::Private,
            Err(e) => return PersonWideFed::Failed(e.entry().message),
        };
        let joining = match not_joined {
            Some(why) => match self.pairs_waiting() {
                Ok(0) => PersonWideJoining::Nothing,
                Ok(_) => PersonWideJoining::Skipped(why.to_string()),
                Err(e) => return PersonWideFed::Failed(e.entry().message),
            },
            None => match self.join_person_wide(Some(&project.id), routes).await {
                Ok(joining) => joining,
                Err(e) => return PersonWideFed::Failed(e.entry().message),
            },
        };
        PersonWideFed::Fed { counts, joining }
    }

    /// How many pairs across the Shared projects wait to be judged.
    fn pairs_waiting(&self) -> Result<usize> {
        Ok(PersonWide::open(&self.person)
            .map_err(graph_error)?
            .pairs(0)
            .map_err(graph_error)?
            .1)
    }

    /// Asks System One about each pair of things in two Shared projects whose names meet, and keeps
    /// its answers: joined at or above the line, else listed for the person. With no pair waiting
    /// nothing is asked; with no System One model it is skipped, and says so. Its calls are recorded
    /// against `project` in the outbound log.
    pub async fn join_person_wide(
        &self,
        project: Option<&str>,
        routes: &Routes,
    ) -> Result<PersonWideJoining> {
        if self.pairs_waiting()? == 0 {
            return Ok(PersonWideJoining::Nothing);
        }
        // System One answers through Ollama's `/v1/systemone`, so its route is always an Ollama host.
        let Some((s1r, s1c)) = routes
            .system_one()
            .and_then(|r| r.client.ollama().map(|c| (r, c)))
        else {
            return Ok(PersonWideJoining::Skipped("no System One model".into()));
        };
        let s1 = OllamaSystemOne::new(
            s1c.clone().for_project(project.map(str::to_string)),
            s1r.model.clone(),
        );
        let judge = async |q: &str, a: &str, b: &str| -> std::result::Result<f64, Entry> {
            let qs = [(
                "same".to_string(),
                cc_models::Question::Noul {
                    instructions: q.to_string(),
                },
            )]
            .into_iter()
            .collect();
            let answers = s1
                .decide(&format!("A: {a}\n\nB: {b}"), &qs)
                .await
                .map_err(|e| e.entry())?;
            match answers.get("same") {
                Some(Answer::Noul { yes, .. }) => Ok(*yes),
                Some(Answer::TooLong) => {
                    Err(unanswered("the two descriptions are longer than it reads"))
                }
                _ => Err(unanswered("it gave no yes-or-no answer")),
            }
        };
        let r = PersonWide::open(&self.person)
            .map_err(graph_error)?
            .join(&judge, "System One", PERSON_WIDE_LINE, PERSON_WIDE_PAIR_CAP)
            .await
            .map_err(graph_error)?;
        Ok(PersonWideJoining::Ran(PersonWideJoined {
            model: s1r.model.clone(),
            host: s1r.address.clone(),
            judged: r.judged,
            linked: r.linked.len(),
            unsure: r.unsure.len(),
            waiting: r.waiting,
            failures: r.failures,
        }))
    }

    /// The person-wide graph as the person reads it: which projects feed it, what was joined across
    /// them and why, and the pairs left for them to decide, the likeliest first.
    pub fn person_wide(&self) -> Result<PersonWideState> {
        // In the order the projects were made, as every list of them is.
        let listed = self.projects()?;
        let place = |id: &str| listed.iter().position(|p| p.id == id);
        let name_of =
            |id: &str| place(id).map_or_else(|| id.to_string(), |i| listed[i].name.clone());
        let thing = |n: PwNode| SharedThing {
            project_name: name_of(&n.at.project),
            project: n.at.project,
            id: n.at.id.to_string(),
            kind: n.kind,
            name: n.name,
        };
        let pw = PersonWide::open(&self.person).map_err(graph_error)?;
        let mut feeds: Vec<SharedFeed> = pw
            .feeding()
            .map_err(graph_error)?
            .into_iter()
            .map(|(project, counts)| SharedFeed {
                project_name: name_of(&project),
                project,
                counts,
            })
            .collect();
        feeds.sort_by_key(|f| place(&f.project));
        Ok(PersonWideState {
            feeds,
            joined: pw
                .merges()
                .map_err(graph_error)?
                .into_iter()
                .map(|m| SharedJoin {
                    a: thing(m.a),
                    b: thing(m.b),
                    reason: m.reason,
                    probability: m.probability,
                })
                .collect(),
            unsure: pw
                .unsure()
                .map_err(graph_error)?
                .into_iter()
                .map(|u| SharedUnsure {
                    a: thing(u.a),
                    b: thing(u.b),
                    probability: u.probability,
                    matched: u.matched,
                })
                .collect(),
        })
    }

    /// The person says two things in two Shared projects are the same; each is named by its project's
    /// id and its own id there.
    pub fn confirm_same(&self, a: (&str, &str), b: (&str, &str)) -> Result<String> {
        let joined = PersonWide::open(&self.person)
            .map_err(graph_error)?
            .confirm(
                &PwRef::new(a.0, NodeId::from_stored(a.1)),
                &PwRef::new(b.0, NodeId::from_stored(b.1)),
            )
            .map_err(graph_error)?;
        Ok(joined.reason)
    }

    /// The person says two things in two Shared projects are not the same: a join is undone, a listed
    /// pair rejected, and the pair is never put forward again. Whether there was either to end.
    pub fn undo_same(&self, a: (&str, &str), b: (&str, &str)) -> Result<bool> {
        let pw = PersonWide::open(&self.person).map_err(graph_error)?;
        // A thing no Shared project gives is refused, so a mistyped key decides nothing.
        for (project, id) in [a, b] {
            if pw
                .node(&PwRef::new(project, NodeId::from_stored(id)))
                .map_err(graph_error)?
                .is_none()
            {
                return Err(crate::AppError::Work(Entry::new(
                    "app/not-in-person-wide",
                    format!(
                        "Nothing with the key {id} is in your person-wide graph from that project."
                    ),
                    "Copy the key from `harness person-graph`, which lists what was joined and what waits for you.",
                )));
            }
        }
        pw.undo(
            &PwRef::new(a.0, NodeId::from_stored(a.1)),
            &PwRef::new(b.0, NodeId::from_stored(b.1)),
        )
        .map_err(graph_error)
    }
}
