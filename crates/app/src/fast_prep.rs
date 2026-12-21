//! Fast prep (arc F1, ADR 0153): a map that does only what is quick and says where to look, with the
//! depth left for the question that needs it.
//!
//! After the files are read and their passages indexed by words and by meaning, the map:
//!
//! 1. **Cards** (S473): a card for each document, by code ([`cc_extract::card`]), made again only
//!    when a document of the folder changes.
//! 2. **Labels, beside topics** (S474, S475, S471): System One says what each new card holds and what
//!    the names on it are, eight at once, while code groups the documents into topics by meaning and
//!    finds those near each other.
//! 3. **The graph** (S476): each person, organisation, place, date and amount a card names, with its
//!    place in the document as evidence, under the card's own part.
//! 4. **The living Wiki** (S477): pages written by code from the cards ([`crate::living_wiki`]).
//!
//! Every step is timed, and the map says so. With the `deep-map` lever on, the map reads every
//! document in depth as before instead (parked, ADR 0153).

use crate::living_wiki::{self, Doc};
use crate::work::Routes;
use crate::{App, AppError, Result};
use cc_extract::card::{self, Card, Kept, LABEL_LINE, Labels, Source};
use cc_extract::topics::{self, Topic};
use cc_models::{Answer, DecisionModel, Question};
use cc_store::{ProjectEntry, ProjectStore};
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// The version of the labels' questions: labels asked under another are asked again.
pub const LABELS_VERSION: &str = "labels-1";

/// How many cards System One labels at once: what the decision service takes together.
pub const LABELS_AT_ONCE: usize = 8;
/// The most names on one card System One is asked to type.
const NAMES_TYPED_MOST: usize = 8;
/// The characters of a card System One reads.
pub const BRIEF_CHARS: usize = 700;
/// Two documents at least this alike in meaning are near each other (`assumption`).
const NEAR_LINE: f32 = 0.8;
/// The most documents kept near each one.
const NEAR_MOST: usize = 3;

/// What System One is asked of every card, by the label each answer sets.
pub const LABEL_QUESTIONS: [(&str, &str); 5] = [
    (
        "decisions",
        "Does this document record a decision that was made or agreed?",
    ),
    (
        "actions",
        "Does this document say something is to be done, by someone or by a date?",
    ),
    (
        "dates",
        "Does this document give a date when something happened, is due or was moved to?",
    ),
    (
        "causes",
        "Does this document say why something happened, or what it led to?",
    ),
    (
        "problems",
        "Does this document report a problem, a delay, a failure or a risk?",
    ),
];

/// The kinds System One may give a name on a card, with the base type each writes.
const NAME_KINDS: [(&str, &str, &str); 4] = [
    ("person", "a person", "PERSON"),
    (
        "organisation",
        "an organisation, a group or a company",
        "ORGANISATION",
    ),
    ("place", "a place", "PLACE"),
    (
        "other",
        "something else: a thing, an event, a title or a word",
        "",
    ),
];

/// What reading documents in depth did (S479).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeepReport {
    /// The documents read through, by id.
    pub read: Vec<String>,
    /// Those read in part: a reader's cap or a failed request left some of them for the next time.
    pub partly: Vec<String>,
    /// How much of them is left: passages or stretches not read, or whose request failed.
    pub left: usize,
    /// Those already read in depth at their text.
    pub already: usize,
    /// The things written to the graph.
    pub things: usize,
    /// Why it ended before reading them through.
    pub why: Option<String>,
}

/// What a fast map did, for its report.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FastReport {
    pub documents: usize,
    /// Whether the cards were made again: a document of the folder changed, came or went.
    pub carded: bool,
    pub labelled: usize,
    pub not_labelled: usize,
    /// Why cards were left without labels, in plain words.
    pub labels_why: Option<String>,
    pub topics: usize,
    pub near: usize,
    pub things: usize,
    pub pages: usize,
    /// Pages the Wiki would not take, each named in `refused`: the rest are written all the same.
    pub refused: Vec<String>,
    pub stopped: bool,
    /// Each step and how long it took, in order.
    pub steps: Vec<(String, Duration)>,
}

impl FastReport {
    /// The report in the person's words: one line.
    pub fn words(&self) -> String {
        let mut s = format!(
            "Fast prep: {} documents{}, {} labelled by System One",
            self.documents,
            if self.carded {
                ", cards made"
            } else {
                ", cards as they were"
            },
            self.labelled
        );
        if self.not_labelled > 0 {
            s.push_str(&format!(
                " ({} not: {})",
                self.not_labelled,
                self.labels_why.as_deref().unwrap_or("not asked")
            ));
        }
        s.push_str(&format!(
            ", {} topics, {} pairs near, {} things in the graph, {} Wiki pages",
            self.topics, self.near, self.things, self.pages
        ));
        if !self.refused.is_empty() {
            s.push_str(&format!(
                " ({} not written: {})",
                self.refused.len(),
                self.refused.join("; ")
            ));
        }
        if self.stopped {
            s.push_str(", stopped");
        }
        s.push('.');
        s
    }

    /// Each step's time in the person's words: "cards 0.2 s, labels 41.0 s, …".
    pub fn timings(&self) -> String {
        self.steps
            .iter()
            .map(|(step, took)| format!("{step} {:.1} s", took.as_secs_f64()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// The state System One reads to label a card.
pub(crate) fn label_state(card: &Card) -> String {
    format!("Document: {}\n{}", card.path, card.brief(BRIEF_CHARS))
}

/// What System One is asked of a card: its labels, and what each of its first names is.
fn label_questions(card: &Card) -> BTreeMap<String, Question> {
    let mut qs: BTreeMap<String, Question> = LABEL_QUESTIONS
        .iter()
        .map(|(k, q)| {
            (
                (*k).to_string(),
                Question::Noul {
                    instructions: (*q).to_string(),
                },
            )
        })
        .collect();
    for (i, n) in card.names.iter().take(NAMES_TYPED_MOST).enumerate() {
        qs.insert(
            format!("name_{i}"),
            Question::Choice {
                instructions: format!("In this document, what is \"{n}\"?"),
                criteria: NAME_KINDS
                    .iter()
                    .map(|(k, m, _)| ((*k).to_string(), (*m).to_string()))
                    .collect(),
            },
        );
    }
    qs
}

/// The labels and the names' base types System One's answers give.
fn labels_of(card: &Card, a: &cc_models::Answers) -> (Labels, BTreeMap<String, String>) {
    let yes = |k: &str| match a.get(k) {
        Some(Answer::Noul { yes, .. }) => *yes,
        _ => 0.0,
    };
    let labels = Labels {
        decisions: yes("decisions"),
        actions: yes("actions"),
        dates: yes("dates"),
        causes: yes("causes"),
        problems: yes("problems"),
    };
    let mut kinds = BTreeMap::new();
    for (i, n) in card.names.iter().take(NAMES_TYPED_MOST).enumerate() {
        if let Some(Answer::Choice {
            choice, confidence, ..
        }) = a.get(&format!("name_{i}"))
            && *confidence >= LABEL_LINE
            && let Some((_, _, t)) = NAME_KINDS.iter().find(|(k, _, _)| k == choice)
        {
            kinds.insert(n.clone(), (*t).to_string());
        }
    }
    (labels, kinds)
}

/// The documents near each other: by meaning, at least [`NEAR_LINE`] alike, the [`NEAR_MOST`] most
/// alike of each; and an email to the one whose subject its "Re:" repeats.
fn near_of(
    ids: &[String],
    meanings: &[Option<Vec<f32>>],
    cards: &[&Card],
) -> Vec<(String, String, f64, &'static str)> {
    let mut out = Vec::new();
    for i in 0..ids.len() {
        let Some(a) = &meanings[i] else { continue };
        let mut alike: Vec<(usize, f32)> = (0..ids.len())
            .filter(|j| *j != i)
            .filter_map(|j| meanings[j].as_ref().map(|b| (j, topics::alike(a, b))))
            .filter(|(_, s)| *s >= NEAR_LINE)
            .collect();
        alike.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
        for (j, s) in alike.into_iter().take(NEAR_MOST) {
            out.push((ids[i].clone(), ids[j].clone(), f64::from(s), "meaning"));
        }
    }
    let bare = |s: &str| {
        let mut t = s.trim();
        loop {
            let lower = t.to_lowercase();
            match ["re:", "fw:", "fwd:"]
                .iter()
                .find(|p| lower.starts_with(**p))
            {
                Some(p) => t = t[p.len()..].trim(),
                None => return t.to_lowercase(),
            }
        }
    };
    for (i, c) in cards.iter().enumerate() {
        let Some(subject) = &c.subject else { continue };
        if !subject.trim().to_lowercase().starts_with("re:") {
            continue;
        }
        let topic = bare(subject);
        if let Some(j) = cards.iter().enumerate().position(|(j, o)| {
            j != i
                && o.subject
                    .as_deref()
                    .is_some_and(|s| !s.to_lowercase().starts_with("re:") && bare(s) == topic)
        }) {
            out.push((ids[i].clone(), ids[j].clone(), 1.0, "reply"));
        }
    }
    // A reply is kept over the same pair near in meaning.
    out.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)).then(b.3.cmp(a.3)));
    out.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
    out
}

fn store_error(e: cc_store::StoreError) -> AppError {
    AppError::Store(e)
}

/// One folder document the fast map works on: its row and its text.
struct Read {
    id: String,
    sha256: String,
    path: String,
    text: String,
}

fn folder_texts(store: &ProjectStore) -> Result<Vec<Read>> {
    let mut out = Vec::new();
    for d in cc_ingest::folder_documents(store)? {
        if !matches!(
            d.state,
            cc_ingest::DocState::Parsed | cc_ingest::DocState::ReadInPart
        ) {
            continue;
        }
        if let Some(p) = cc_ingest::parsed(store, &d.id)? {
            out.push(Read {
                id: d.id,
                sha256: d.sha256,
                path: d.path,
                text: p.text,
            });
        }
    }
    Ok(out)
}

impl App {
    /// A fast map's work after the files are read and indexed (arc F1). `routes` says whether
    /// System One is there to label the cards; without it the cards stand unlabelled.
    pub(crate) async fn fast_map(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        stop: &dyn Fn() -> bool,
    ) -> Result<FastReport> {
        let store = self.open_project(&project.id)?;
        crate::wiki_folder::read(&store);
        let mut report = FastReport::default();
        let mut clock = Instant::now();
        let lap = |report: &mut FastReport, clock: &mut Instant, step: &str| {
            cc_models::trace!(
                "fast map: {step} took {:.1} s",
                clock.elapsed().as_secs_f64()
            );
            report.steps.push((step.to_string(), clock.elapsed()));
            *clock = Instant::now();
        };
        // 1. Cards.
        let docs = folder_texts(&store)?;
        report.documents = docs.len();
        let ids: Vec<String> = docs.iter().map(|d| d.id.clone()).collect();
        let before = card::kept_cards(&store).map_err(store_error)?;
        let changed: Vec<&str> = docs
            .iter()
            .filter(|d| before.get(&d.id).is_none_or(|k| k.sha256 != d.sha256))
            .map(|d| d.id.as_str())
            .collect();
        let gone: Vec<String> = before
            .keys()
            .filter(|k| !ids.contains(k))
            .cloned()
            .collect();
        let graph = cc_graph::Graph::with_ontology(&store, self.modules().ontology_of(&store)?)
            .map_err(crate::work::graph_error)?;
        // A document carded before whose text or card changed: what its old card and old passages
        // wrote is taken back before the new card is written (finding 1 of arc F1's review).
        let carded_before = card::carded(&store).map_err(store_error)?;
        let restale: Vec<&str> = changed
            .iter()
            .copied()
            .filter(|id| carded_before.contains_key(*id))
            .collect();
        if !changed.is_empty() || !gone.is_empty() {
            report.carded = true;
            let made = card::cards(
                &docs
                    .iter()
                    .map(|d| Source {
                        path: &d.path,
                        text: &d.text,
                    })
                    .collect::<Vec<_>>(),
            );
            for (d, c) in docs.iter().zip(&made) {
                card::keep_card(&store, &d.id, &d.sha256, c).map_err(store_error)?;
            }
            card::forget_cards_not_in(&store, &ids).map_err(store_error)?;
            for id in &gone {
                graph
                    .retract_stale(id, &[])
                    .map_err(crate::work::graph_error)?;
            }
        }
        // As a deep map does (S137, S174, S406): what documents left out of the evidence or no
        // longer in the folder held up leaves the graph, and what was found in passages no longer
        // there is forgotten, so one that comes back is looked at again.
        let extract_error = crate::work::extract_error;
        cc_extract::retract_left_out(&store).map_err(extract_error)?;
        cc_extract::retract_missing(&store).map_err(extract_error)?;
        let mut passages = Vec::new();
        for d in &docs {
            let chunks = cc_ingest::chunks(&store, &d.id)?;
            if restale.contains(&d.id.as_str()) {
                cc_extract::retract_changed(&store, &graph, &d.id, &chunks)
                    .map_err(extract_error)?;
            }
            passages.extend(chunks);
        }
        cc_extract::found::forget_gone(&store, &passages).map_err(extract_error)?;
        drop(passages);
        lap(&mut report, &mut clock, "cards");
        let kept = card::kept_cards(&store).map_err(store_error)?;
        // 2. System One's labels, beside the topics.
        // Why the cards stand unlabelled, in the words a step uses: System One switched off, set up
        // only on hosts not trusted with the project, or not set up (S389).
        let s1 = match (routes.system_one_off(), routes.for_mapping()) {
            (true, _) => Err(routes.no_decision_model()),
            (false, r) => r
                .decision_model(Some(&project.id))
                .map(|s| s.for_task("label"))
                .ok_or_else(|| routes.no_decision_model()),
        };
        // What the labels stand on: the decision model's build (F13). Another build labels again;
        // with none to ask, the labels kept stand.
        let labels_under = match (&s1, routes.system_one()) {
            (Ok(_), Some(r)) => Some(
                crate::work::stood_on(&store, routes, &project.id)?
                    .named(&format!("{LABELS_VERSION}|{}", r.model)),
            ),
            _ => None,
        };
        let unlabelled: Vec<&Kept> = docs
            .iter()
            .filter_map(|d| kept.get(&d.id))
            .filter(|k| {
                k.labels.is_none()
                    || labels_under
                        .as_deref()
                        .is_some_and(|u| k.labels_under.as_deref() != Some(u))
            })
            .collect();
        let labelling = async {
            use futures_util::StreamExt;
            let Ok(s1) = &s1 else {
                return Vec::new();
            };
            let s1 = s1.clone();
            futures_util::stream::iter(unlabelled.iter().copied())
                .map(|k| {
                    let s1 = s1.clone();
                    async move {
                        if stop() {
                            return (k, None);
                        }
                        let qs = label_questions(&k.card);
                        (k, s1.decide(&label_state(&k.card), &qs).await.ok())
                    }
                })
                .buffer_unordered(LABELS_AT_ONCE)
                .collect::<Vec<_>>()
                .await
        };
        let started = Instant::now();
        let ((labelled, labels_took), (grouped, topics_took)) = futures_util::future::join(
            async {
                let l = labelling.await;
                (l, started.elapsed())
            },
            async {
                let t = Instant::now();
                let vectors = cc_ingest::document_vectors(&store);
                let meanings: Vec<Option<Vec<f32>>> = match &vectors {
                    Ok(v) => ids
                        .iter()
                        .map(|id| v.get(id).and_then(|p| topics::meaning(p)))
                        .collect(),
                    Err(_) => vec![None; ids.len()],
                };
                let phrases: Vec<Vec<String>> = ids
                    .iter()
                    .map(|id| {
                        kept.get(id)
                            .map(|k| k.card.phrases.clone())
                            .unwrap_or_default()
                    })
                    .collect();
                let grouped = topics::topics(&meanings, &phrases);
                let cards: Vec<&Card> = ids
                    .iter()
                    .filter_map(|id| kept.get(id).map(|k| &k.card))
                    .collect();
                let near = if cards.len() == ids.len() {
                    near_of(&ids, &meanings, &cards)
                } else {
                    Vec::new()
                };
                ((grouped, near), t.elapsed())
            },
        )
        .await;
        let (grouped, near): (Vec<Topic>, _) = grouped;
        for (k, answers) in &labelled {
            match answers {
                Some(a) => {
                    let (labels, kinds) = labels_of(&k.card, a);
                    let under = labels_under.as_deref().unwrap_or_default();
                    card::keep_labels(&store, &k.doc_id, &labels, &kinds, under)
                        .map_err(store_error)?;
                    report.labelled += 1;
                }
                None => report.not_labelled += 1,
            }
        }
        report.not_labelled += unlabelled.len() - labelled.len();
        if report.not_labelled > 0 {
            report.labels_why = Some(match &s1 {
                Err(why) => why.clone(),
                Ok(_) if stop() => "the map was stopped".into(),
                Ok(_) => "System One did not answer".into(),
            });
        }
        cc_models::trace!(
            "fast map: labels took {:.1} s, topics beside them {:.1} s",
            labels_took.as_secs_f64(),
            topics_took.as_secs_f64()
        );
        report.steps.push(("labels".into(), labels_took));
        report.steps.push(("topics".into(), topics_took));
        clock = Instant::now();
        let ids = &ids;
        let topic_rows: Vec<(String, usize, String)> = grouped
            .iter()
            .enumerate()
            .flat_map(|(t, topic)| {
                topic
                    .members
                    .iter()
                    .map(move |m| (ids[*m].clone(), t, topic.name.clone()))
            })
            .collect();
        card::keep_topics(&store, &topic_rows).map_err(store_error)?;
        card::keep_near(&store, &near).map_err(store_error)?;
        report.topics = grouped.len();
        report.near = near.len();
        if stop() {
            report.stopped = true;
            return Ok(report);
        }
        // 3. The graph: what each card not yet in it names, for its text and labels as they are; a
        // map stopped before this step leaves them for the next (finding 4 of arc F1's review).
        let kept = card::kept_cards(&store).map_err(store_error)?;
        for d in &docs {
            let Some(k) = kept
                .get(&d.id)
                .filter(|k| !k.graphed && k.sha256 == d.sha256)
            else {
                continue;
            };
            let part = card::card_part(&d.id, &d.sha256);
            let g = graph.for_part(part.clone());
            let kinds = k.kinds.clone().unwrap_or_default();
            report.things += card::write_graph(&g, &d.id, &d.text, &k.card, &kinds)
                .map_err(crate::work::graph_error)?;
            card::mark_graphed(&store, &d.id, &d.sha256).map_err(store_error)?;
        }
        lap(&mut report, &mut clock, "graph");
        // 4. The living Wiki.
        let (written, refused) = self.write_living_wiki(&store)?;
        report.pages = written;
        report.refused = refused;
        lap(&mut report, &mut clock, "wiki");
        self.mirror_after(project, &store);
        Ok(report)
    }

    /// Reads `docs` in depth (S479): System One finds the things of their passages, what led to
    /// what, and who did what when, then skims them and says what each pair they state is (an order
    /// in time is no cause, a denial is kept), as a map in depth does, of these documents only; then each one
    /// read through is marked, and the living Wiki shows what was found (S480). A document already
    /// read in depth at its text is not read again. `stop` ends it between requests, what was found
    /// kept and the rest taken up the next time.
    pub(crate) async fn deepen(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        docs: &[String],
        stop: &dyn Fn() -> bool,
    ) -> Result<DeepReport> {
        let mut report = DeepReport::default();
        let store = self.open_project(&project.id)?;
        let routes = &routes.for_mapping();
        let (Some(r), Some(s1)) = (
            routes.system_one().filter(|_| !routes.system_one_off()),
            routes.decision_model(Some(&project.id)),
        ) else {
            report.why = Some(routes.no_decision_model());
            return Ok(report);
        };
        let ontology = self.modules().ontology_of(&store)?;
        let asked_under = cc_extract::prompt_version(&ontology);
        // What a reading in depth stands on: the decision model's build and the ontology (F13).
        let stood = crate::work::stood_on(&store, routes, &project.id)?;
        let under = stood.named(&asked_under);
        let current: Vec<(String, String)> = cc_ingest::folder_documents(&store)?
            .into_iter()
            .filter(|d| docs.contains(&d.id))
            .map(|d| (d.id, d.sha256))
            .collect();
        let deep = card::read_deep_under(&store, &current, &under).map_err(store_error)?;
        let todo: Vec<&(String, String)> = current
            .iter()
            .filter(|(id, _)| !deep.contains(id))
            .collect();
        report.already = current.len() - todo.len();
        if todo.is_empty() {
            return Ok(report);
        }
        let mut passages: Vec<cc_ingest::Chunk> = Vec::new();
        for (id, _) in &todo {
            passages.extend(cc_ingest::chunks(&store, id)?);
        }
        // Skim and focus look at these documents' passages only, never the folder's.
        let reading: std::collections::BTreeSet<String> =
            todo.iter().map(|(id, _)| id.clone()).collect();
        cc_models::trace!(
            "depth: {} documents to read, {} passages",
            todo.len(),
            passages.len()
        );
        let mut clock = Instant::now();
        let mut took = |step: &str, left: usize| {
            cc_models::trace!(
                "depth: {step} took {:.1} s, {left} left",
                clock.elapsed().as_secs_f64()
            );
            clock = Instant::now();
        };
        let ask = |task: &'static str| {
            let s1 = s1
                .clone()
                .for_task(task)
                .under_ontology(asked_under.clone());
            async move |state: &str, asks: &[cc_extract::focus::FocusAsk]| {
                if stop() {
                    return Err(crate::work::stopped_entry());
                }
                crate::reader::focus_ask(&s1, state, asks).await
            }
        };
        let extract_error = crate::work::extract_error;
        let found = Box::pin(cc_extract::found::find(
            &store,
            &ontology,
            cc_extract::found::FoundBy {
                model: &r.model,
                under: &under,
                cause_clauses: false,
            },
            &passages,
            ask("found"),
            stop,
        ))
        .await
        .map_err(extract_error)?;
        report.things = found.written;
        report.left = found.left + found.failed;
        took("found", found.left + found.failed);
        let mut ended = found.ended.clone();
        if ended.is_none() {
            let causes = Box::pin(cc_extract::causes::find(
                &store,
                &ontology,
                cc_extract::causes::CausesBy {
                    model: &r.model,
                    under: &under,
                },
                &passages,
                ask("causes"),
                stop,
            ))
            .await
            .map_err(extract_error)?;
            report.left += causes.left + causes.failed;
            took("causes", causes.left + causes.failed);
            ended = causes.ended.clone();
            if ended.is_none() {
                let who = Box::pin(cc_extract::who::find(
                    &store,
                    &ontology,
                    cc_extract::who::WhoBy {
                        model: &r.model,
                        under: &under,
                    },
                    &passages,
                    ask("who"),
                    stop,
                ))
                .await
                .map_err(extract_error)?;
                report.left += who.left + who.failed;
                took("who", who.left + who.failed);
                ended = who.ended.clone();
            }
        }
        // Then what each passage states of the things it pairs (S366), as the deep map does after
        // its readers: an order in time is no cause, and a denial is kept against what it denies.
        // Focus pairs only the passages a skim scored as likely to state a link: these documents'
        // passages are skimmed first, never the folder's.
        if ended.is_none() {
            let digest = cc_models::DecisionModel::provenance(&s1)
                .digest
                .unwrap_or_default();
            let digest = stood.digest(&digest);
            let skim_ask =
                async |state: &str, asks: &[cc_extract::reader::SkimAsk], revision: &str| {
                    if stop() {
                        return Err(crate::work::stopped_entry());
                    }
                    let s1 = s1
                        .clone()
                        .for_task("skim")
                        .under_ontology(asked_under.clone())
                        .calibrated(cc_extract::reader::lines())
                        .at_revision(revision)
                        .about(cc_extract::reader::skim_subject(state));
                    crate::reader::ask(&s1, state, asks).await
                };
            let skim = Box::pin(cc_extract::reader::skim(
                &store,
                &ontology,
                cc_extract::reader::SkimBy {
                    model: &r.model,
                    digest: &digest,
                    host: &r.address,
                    retries: self.reading_caps().retries,
                    at_once: crate::reader::SKIM_AT_ONCE,
                    only: Some(&reading),
                    // What the deep map's reader alone reads is not asked again here.
                    novelty: false,
                },
                &reading,
                &skim_ask,
                |_, _| {},
                stop,
            ))
            .await
            .map_err(extract_error)?;
            report.left += skim.failed;
            took("skim", skim.failed);
            if skim.stopped || skim.lost {
                ended = Some(if skim.lost {
                    "the decision model stopped answering".into()
                } else {
                    "the map was stopped".into()
                });
            }
        }
        if ended.is_none() {
            // The pairs' records name no model, so another model marks them too (S397).
            let unnamed = stood.unnamed(&asked_under);
            let locator = routes.locate_model(Some(&project.id));
            let locate = locator.as_ref().map(|m| {
                async move |state: &str, what: &str| {
                    crate::work::locate_watched(m, state, what, stop).await
                }
            });
            let focus = Box::pin(cc_extract::focus::focus(
                &store,
                &ontology,
                cc_extract::focus::FocusBy {
                    model: &r.model,
                    under: &unnamed,
                    causes: crate::work::CAUSES_BY_PAIRS,
                    only: Some(&reading),
                },
                ask("focus"),
                locate,
                stop,
            ))
            .await
            .map_err(extract_error)?;
            report.left += focus.left + focus.failed;
            took("focus", focus.left + focus.failed);
            ended = focus.ended.clone();
        }
        match ended {
            Some(why) => report.why = Some(why),
            None => {
                // A document is marked read in depth only once every reader read all of it: what a
                // cap or a failed request left is read the next time, from where it stopped.
                if report.left > 0 {
                    report.partly = todo.iter().map(|(id, _)| id.clone()).collect();
                } else {
                    let at = crate::utc_now_iso();
                    for (id, sha) in &todo {
                        card::mark_deep(&store, id, sha, &at, &under).map_err(store_error)?;
                        report.read.push(id.clone());
                    }
                }
                // What was found shows on the documents' cards (S480). Written on the question's
                // own task, the Wiki holds up its run meanwhile: the trace says for how long.
                self.write_living_wiki(&store)?;
                self.mirror_after(project, &store);
                took("writing the Wiki", 0);
            }
        }
        Ok(report)
    }

    /// Reads in depth, while no question is asked, the next `most` documents not yet read so
    /// (S481): those the folder links most first, by the documents near them and what System One
    /// said they hold. A question stops it at once, as does `stop`; what was found is kept. Returns
    /// what it did; nothing read when every document is read in depth already.
    pub async fn deepen_idle(
        &self,
        project: &ProjectEntry,
        routes: &Routes,
        most: usize,
        stop: &dyn Fn() -> bool,
    ) -> Result<DeepReport> {
        let store = self.open_project(&project.id)?;
        let kept = card::kept_cards(&store).map_err(store_error)?;
        let current: Vec<(String, String)> = folder_texts(&store)?
            .into_iter()
            .filter(|d| kept.contains_key(&d.id))
            .map(|d| (d.id, d.sha256))
            .collect();
        let ontology = self.modules().ontology_of(&store)?;
        let under = crate::work::stood_on(&store, routes, &project.id)?
            .named(&cc_extract::prompt_version(&ontology));
        let deep = card::read_deep_under(&store, &current, &under).map_err(store_error)?;
        let mut ranked: Vec<(usize, String)> = Vec::new();
        for (id, _) in current.iter().filter(|(id, _)| !deep.contains(id)) {
            let near = card::near(&store, id).map_err(store_error)?.len();
            let holds = kept[id].labels.map_or(0, |l| {
                [l.decisions, l.actions, l.causes, l.problems]
                    .iter()
                    .filter(|p| **p >= LABEL_LINE)
                    .count()
            });
            ranked.push((near + 2 * holds, id.clone()));
        }
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        let next: Vec<String> = ranked.into_iter().take(most).map(|(_, id)| id).collect();
        if next.is_empty() {
            return Ok(DeepReport::default());
        }
        let halt = || stop() || self.is_asking();
        Box::pin(self.deepen(project, routes, &next, &halt)).await
    }

    /// The living Wiki written again from the kept cards and topics (S477): every page code makes,
    /// the index after them. A page whose words are as they were is left as it was: a depth at
    /// question time rewrites only the pages its findings change. Returns how many pages the Wiki
    /// holds of those made, and each one it would not take.
    pub(crate) fn write_living_wiki(&self, store: &ProjectStore) -> Result<(usize, Vec<String>)> {
        let kept = card::kept_cards(store).map_err(store_error)?;
        let order: Vec<&Kept> = folder_texts(store)?
            .iter()
            .filter_map(|d| kept.get(&d.id))
            .collect();
        let docs: Vec<Doc<'_>> = order
            .iter()
            .map(|k| Doc {
                id: &k.doc_id,
                card: &k.card,
                labels: k.labels.as_ref(),
            })
            .collect();
        // The topics kept, each naming its documents by their place in `docs`.
        let mut by_topic: BTreeMap<usize, Topic> = BTreeMap::new();
        let kept_topics = card::kept_topics(store).map_err(store_error)?;
        for (i, k) in order.iter().enumerate() {
            if let Some((t, name)) = kept_topics.get(&k.doc_id) {
                by_topic
                    .entry(*t)
                    .or_insert_with(|| Topic {
                        name: name.clone(),
                        phrases: name.split(", ").map(str::to_string).collect(),
                        members: Vec::new(),
                    })
                    .members
                    .push(i);
            }
        }
        let topics: Vec<Topic> = by_topic.into_values().collect();
        let found = self.found_in_depth(store, &order)?;
        let mut pages = living_wiki::pages(&docs, &topics);
        living_wiki::write_back(&mut pages, &found, docs.len());
        let codex = cc_codex::Codex::new(store)
            .map_err(crate::work::codex_error)?
            .at(crate::utc_now_iso());
        let run = format!("map-{}", crate::work::now_secs());
        // One page the Wiki will not take is named, and the rest are written: never a failed map.
        let mut refused = Vec::new();
        for p in &pages {
            let by = if cc_codex::Writer::Cards.owns(&p.path) {
                cc_codex::Writer::Cards
            } else {
                cc_codex::Writer::Wiki
            };
            let wrote = codex.write_changed(
                by,
                &cc_codex::Page {
                    path: p.path.clone(),
                    title: p.title.clone(),
                    description: p.description.clone(),
                    body_md: p.body.clone(),
                    written_by_run: run.clone(),
                    as_of: run.clone(),
                    basis: cc_codex::Basis::None,
                    written_at: String::new(),
                    stale: None,
                    annotations: Vec::new(),
                },
            );
            if let Err(e) = wrote {
                refused.push(format!("{}: {e}", p.path));
            }
        }
        let facts = cc_codex::gather_case_facts(store).map_err(crate::work::codex_error)?;
        codex
            .write_index(&facts, &run)
            .map_err(crate::work::codex_error)?;
        Ok((pages.len() - refused.len(), refused))
    }

    /// What reading in depth found of each document read so (S480): its summary, where one was
    /// written, and the links the graph cites it for, by document id.
    pub(crate) fn found_in_depth(
        &self,
        store: &ProjectStore,
        docs: &[&Kept],
    ) -> Result<BTreeMap<String, living_wiki::Found>> {
        let summaries: BTreeMap<String, cc_extract::Summary> = cc_extract::summaries(store)
            .map_err(store_error)?
            .into_iter()
            .map(|s| (s.doc_id.clone(), s))
            .collect();
        let deep = card::read_deep(
            store,
            &docs
                .iter()
                .map(|k| (k.doc_id.clone(), k.sha256.clone()))
                .collect::<Vec<_>>(),
        )
        .map_err(store_error)?;
        let graph = cc_graph::Graph::new(store).map_err(crate::work::graph_error)?;
        let mut out = BTreeMap::new();
        for k in docs.iter().filter(|k| deep.contains(&k.doc_id)) {
            let cited = graph
                .cited_by_document(&k.doc_id)
                .map_err(crate::work::graph_error)?;
            let name = |id: &cc_graph::NodeId| {
                cited
                    .nodes
                    .iter()
                    .find(|n| &n.id == id)
                    .map(|n| n.name.clone())
            };
            let links = cited
                .edges
                .iter()
                .filter_map(|e| {
                    Some(format!(
                        "{} · {} · {}",
                        name(&e.from)?,
                        e.kind.to_lowercase().replace('_', " "),
                        name(&e.to)?
                    ))
                })
                .collect();
            let summary = summaries
                .get(&k.doc_id)
                .map(|s| s.sentences.iter().map(|x| x.text.clone()).collect())
                .unwrap_or_default();
            out.insert(k.doc_id.clone(), living_wiki::Found { summary, links });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_extract::card::cards;

    #[test]
    fn a_card_is_labelled_and_its_names_typed_from_one_request() {
        let made = cards(&[Source {
            path: "m.md",
            text: "# Minutes\n\nTom Reyes agreed to reorder the cases from Northwood Glass.\nTom Reyes will call Northwood Glass.\n",
        }]);
        let qs = label_questions(&made[0]);
        assert!(qs.contains_key("decisions") && qs.contains_key("problems"));
        assert!(qs.contains_key("name_0") && qs.contains_key("name_1"));
        let mut a: cc_models::Answers = BTreeMap::new();
        a.insert(
            "decisions".into(),
            Answer::Noul {
                yes: 0.9,
                confidence: 0.9,
            },
        );
        a.insert(
            "name_0".into(),
            Answer::Choice {
                choice: "person".into(),
                probabilities: BTreeMap::new(),
                confidence: 0.8,
            },
        );
        a.insert(
            "name_1".into(),
            Answer::Choice {
                choice: "organisation".into(),
                probabilities: BTreeMap::new(),
                confidence: 0.3,
            },
        );
        let (labels, kinds) = labels_of(&made[0], &a);
        assert_eq!(labels.words(), ["decisions"]);
        // A name typed with little confidence is left untyped.
        assert_eq!(kinds.len(), 1);
        assert_eq!(
            kinds.get(&made[0].names[0]).map(String::as_str),
            Some("PERSON")
        );
        assert!(label_state(&made[0]).starts_with("Document: m.md\nMinutes (minutes)"));
    }

    #[test]
    fn documents_near_in_meaning_and_a_reply_to_its_email_are_kept_near() {
        let made = cards(&[
            Source {
                path: "a.eml",
                text: "From: A <a@x.org>\nSubject: Display cases\n\nThe cases are late.\n",
            },
            Source {
                path: "b.eml",
                text: "From: B <b@x.org>\nSubject: RE: Display cases\n\nWhy are they late?\n",
            },
            Source {
                path: "c.md",
                text: "Nothing alike.\n",
            },
        ]);
        let ids: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let m = vec![
            Some(vec![1.0, 0.0]),
            Some(vec![0.9, 0.435_889_9]),
            Some(vec![0.0, 1.0]),
        ];
        let cards: Vec<&Card> = made.iter().collect();
        let near = near_of(&ids, &m, &cards);
        assert!(
            near.iter()
                .any(|n| n.0 == "a" && n.1 == "b" && n.3 == "meaning")
        );
        assert!(
            near.iter()
                .any(|n| n.0 == "b" && n.1 == "a" && n.3 == "reply")
        );
        assert!(!near.iter().any(|n| n.0 == "c" || n.1 == "c"));
    }
}
