//! The next actions code offers a run, and the check of a pick (S373, ADR 0125).
//!
//! Code lists what the run may do next: look-ups whose every argument it can bind itself, from the
//! task's own words and from the things and documents the composition root resolved in the project,
//! then writing, and handing the planning up to the chat model. System One sees the ids and what each
//! does, and picks; code checks every pick against this list before anything runs. Nothing here asks
//! a model or reads a file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::effect::{Question, ToolClass};
use crate::turn::{AskedCall, ToolOffer, check_call};

/// Something the task names that the project holds, resolved in code by the composition root.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "candidate", rename_all = "snake_case")]
pub enum Candidate {
    /// A thing of the project's map, by a name the map resolves, with the links the map holds of it,
    /// each as it reads and with a quote it was written from (S378): what System One is shown when
    /// it chooses whether the map answers the task as it stands.
    ///
    /// `found` marks a thing the task does not name, found in the passages search returned for it
    /// and offered beside the things it does name (S448): its walks are offered like theirs, and a
    /// path between it and a thing named, but a plain fact is never answered from it and it is not
    /// said to be named. Where the task names no thing, those found stand in for them (S414) and
    /// are not marked.
    Thing {
        name: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        links: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        found: bool,
    },
    /// A mapped document, by its path in the project folder.
    Document { path: String },
}

/// Where a look-up placed a passage (S415): its document, and the page `read_document` shows it on, 1
/// for a place given without one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedPlace")]
pub(crate) struct Place {
    pub path: String,
    pub page: u64,
}

/// A place as a saved run holds it: runs saved before places kept their page hold the path alone.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedPlace {
    Path(String),
    Place { path: String, page: u64 },
}

impl From<SavedPlace> for Place {
    fn from(saved: SavedPlace) -> Self {
        match saved {
            SavedPlace::Path(path) => Place { path, page: 1 },
            SavedPlace::Place { path, page } => Place { path, page },
        }
    }
}

impl Place {
    /// Whether a look-up already run read this page: `read_document` with no page reads the first.
    pub(crate) fn read_by(&self, call: &AskedCall) -> bool {
        call.name == READ_DOCUMENT
            && call.args.get("path").and_then(serde_json::Value::as_str) == Some(&self.path)
            && call
                .args
                .get("page")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(1)
                == self.page
    }
}

/// The way of working System One picks among: look things up first, write now, or hand the planning
/// up. Each is offered only where code's rules allow it.
pub const PICK_LOOK_UP: &str = "look_up";
pub const PICK_WRITE: &str = "write";
pub const PICK_HAND_UP: &str = "hand_up";
/// A plain fact the map may hold: code walks the map and writes the answer in a fixed form (S367).
pub const PICK_FACT: &str = "fact";

/// The answers to whether one offered look-up is taken.
pub const PICK_TAKE: &str = "take";
pub const PICK_LEAVE: &str = "leave";

/// The id of the dependent look-up: the quoted passages behind the links the picked walks show.
pub const PICK_EVIDENCE: &str = "evidence";

/// The provisional line a pick acts at (`assumption`, calibrated in the final phase): the way chosen
/// at 0.6 or more, and a look-up left out only when "leave" is at 0.6 or more.
pub const PICK_LINE: u16 = 600;

/// The most things, and the most documents, the task names that look-ups are offered for
/// (`assumption`).
const NAMED_MOST: usize = 3;

/// The most handles one call for the passages behind links takes, as the tool's schema says.
pub(crate) const EVIDENCE_MOST: usize = 20;

/// The most links a plain fact is answered from (`assumption`): each is fetched with its own quotes
/// and asked about once. As many of a thing the task names are shown to System One (S378).
pub const FACT_LINKS: usize = 8;

/// Words too common in a question to say what it is about.
const COMMON: &[&str] = &[
    "what", "when", "where", "which", "while", "with", "that", "this", "these", "those", "from",
    "have", "were", "does", "about", "there", "their", "they", "them", "into", "than", "then",
    "also", "been", "will", "would", "could", "should",
];

/// How many of the task's words a link's line shares, each word by its first five letters (S378): how
/// the links of a thing are ranked for a plain fact, so the few shown and fetched are those the task
/// asks about. Words of four letters or more count, and figures; common ones do not.
/// A link as System One is shown it among a thing's links (S378): its two ends and its kind in lower
/// case, `Helen Okafor decided postponement`. The quick answer finds a walked link among those shown
/// by it (S386).
pub fn link_reads(from: &str, kind: &str, to: &str) -> String {
    format!(
        "{from} {} {to}",
        kind.to_lowercase().replace(['_', '.'], " ")
    )
}

pub fn bears_on(task: &str, line: &str) -> usize {
    let asked = stems(task);
    stems(line).intersection(&asked).count()
}

/// The words a task asks by, each by its first five letters, as [`bears_on`] counts them (S378): what
/// the map's links are searched for when the task names no thing of it whole.
pub fn asked_words(task: &str) -> Vec<String> {
    stems(task).into_iter().collect()
}

fn stems(text: &str) -> std::collections::BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| {
            (w.chars().count() >= 4 && !COMMON.contains(&w.as_str()))
                || w.chars().all(|c| c.is_ascii_digit()) && !w.is_empty()
        })
        .map(|w| w.chars().take(5).collect())
        .collect()
}

const SEARCH_PROJECT: &str = "search_project";
const WIKI: &str = "codex";
const NEIGHBOURHOOD: &str = "neighbourhood";
const TIMELINE: &str = "timeline";
const CAUSAL_PATHS: &str = "causal_paths";
const READ_DOCUMENT: &str = "read_document";
const EVIDENCE: &str = "evidence";

/// What an offered action does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "snake_case")]
pub enum Act {
    /// A look-up with every argument bound.
    Lookup { call: AskedCall },
    /// The quoted passages behind the links the picked walks show. Its handles are bound from the
    /// run's book once the walks have returned, never before.
    Evidence,
    /// Answer a plain fact from the map's links as they stand, in a fixed form, with no model
    /// writing (S367): what touches each thing the task names, and the quotes behind each link.
    Fact,
    /// Write now, looking nothing up.
    Write,
    /// Hand the planning up to the chat model.
    HandUp,
}

/// What must be true before an offered action runs. Code checks each when it offers the action, and
/// again on the pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "need", rename_all = "snake_case")]
pub enum Need {
    /// The tool is one of the run's look-ups: offered to it, not withheld, and changing nothing.
    Lookup { tool: String },
    /// A walk picked with it has shown at least one link.
    LinksShown,
    /// Something to write from: an unchecked kind's task, or material given with a checked one.
    SomethingToWriteFrom,
}

/// What an action uses of the run's budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cost {
    pub tool_calls: u32,
    pub model_calls: u32,
}

/// One action code offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offered {
    pub id: String,
    pub act: Act,
    /// What the action does, in the words System One and the step list are shown.
    pub words: String,
    pub needs: Vec<Need>,
    /// The approval class it runs under: its tool's own.
    pub permission: ToolClass,
    pub cost: Cost,
}

impl Offered {
    /// The action as a record keeps it: its id and what it does.
    pub fn line(&self) -> String {
        format!("{} {}", self.id, self.words)
    }

    fn looks_up(&self) -> bool {
        matches!(self.act, Act::Lookup { .. } | Act::Evidence)
    }
}

/// The actions code offers at one step, in a fixed order.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Offer {
    pub actions: Vec<Offered>,
    /// The links the map holds of the things the task names, as System One is shown them (S378).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<String>,
}

impl Offer {
    /// The action a pick names, or why it is refused: only what code offered can be picked.
    pub fn pick(&self, id: &str) -> Result<&Offered, String> {
        self.actions
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| format!("{id} is not an action code offered"))
    }

    /// The look-ups offered, the dependent one among them.
    pub fn lookups(&self) -> impl Iterator<Item = &Offered> {
        self.actions.iter().filter(|a| a.looks_up())
    }

    pub fn ids(&self) -> Vec<String> {
        self.actions.iter().map(|a| a.id.clone()).collect()
    }

    fn offers(&self, act: &Act) -> bool {
        self.actions.iter().any(|a| &a.act == act)
    }

    /// The ways of working offered, as the way question's keys.
    pub fn ways(&self) -> Vec<&'static str> {
        let mut ways = Vec::new();
        if self.lookups().next().is_some() {
            ways.push(PICK_LOOK_UP);
        }
        if self.offers(&Act::Fact) {
            ways.push(PICK_FACT);
        }
        if self.offers(&Act::Write) {
            ways.push(PICK_WRITE);
        }
        if self.offers(&Act::HandUp) {
            ways.push(PICK_HAND_UP);
        }
        ways
    }

    /// The state the way question is asked about: the task, the kind of work, and each look-up by its
    /// id and what it does. The least System One needs, and no more.
    pub fn way_state(&self, task: &str, kind: &str) -> String {
        let mut s = format!("Task: {task}\nKind of work: {kind}\n");
        let listed: Vec<String> = self.lookups().map(Offered::line).collect();
        if listed.is_empty() {
            s.push_str("\nCode can list no look-up for this task.");
        } else {
            s.push_str("\nThe look-ups code offers:\n");
            s.push_str(&listed.join("\n"));
        }
        if !self.shown.is_empty() {
            s.push_str(
                "\n\nWhat the map holds of the things the task names, each link with a quote it was written from:\n",
            );
            let lines: Vec<String> = self.shown.iter().map(|l| format!("- {l}")).collect();
            s.push_str(&lines.join("\n"));
        }
        s
    }

    /// What System One is asked first: which way to work, among the ways offered.
    pub fn way_question(&self) -> Question {
        let meaning = |way: &str| match way {
            PICK_LOOK_UP => {
                "Look up what the task needs first, with the look-ups offered, then write from what they find."
            }
            PICK_FACT => {
                "The task asks for a plain fact about a thing it names: who, what, when, where, or what is linked to it, and the links of the map listed with the task state that fact as they stand, with nothing to explain, weigh or summarise."
            }
            PICK_WRITE => {
                "Write now: the task and what the run already holds are enough, and nothing more needs looking up."
            }
            _ => {
                "None of the look-ups offered fits what the task needs, or it needs steps that are not listed: the chat model plans."
            }
        };
        Question::Choice {
            instructions: "How should the run go about this task?".to_string(),
            criteria: self
                .ways()
                .into_iter()
                .map(|w| (w.to_string(), meaning(w).to_string()))
                .collect::<BTreeMap<_, _>>(),
        }
    }
}

impl Offer {
    /// The offer without the look-ups already run (S415): an action is never offered twice. The quotes
    /// behind the walks stay only beside a walk still offered.
    pub(crate) fn without(mut self, ran: &[AskedCall]) -> Offer {
        self.actions.retain(|a| match &a.act {
            Act::Lookup { call } => !ran
                .iter()
                .any(|c| c.name == call.name && c.args == call.args),
            _ => true,
        });
        let walks = self.actions.iter().any(|a| {
            matches!(&a.act, Act::Lookup { call }
                if [NEIGHBOURHOOD, TIMELINE, CAUSAL_PATHS].contains(&call.name.as_str()))
        });
        if !walks {
            self.actions.retain(|a| a.act != Act::Evidence);
        }
        self
    }
}

/// The state the take-or-leave question is asked about: the task and the one look-up.
pub fn take_state(task: &str, action: &Offered) -> String {
    format!("Task: {task}\n\nA look-up code offers: {}", action.words)
}

/// What System One is asked of each look-up offered: whether to take it.
pub fn take_question() -> Question {
    let criteria = [
        (
            PICK_TAKE,
            "The look-up could find a fact, a name, a date or a passage the task needs.",
        ),
        (
            PICK_LEAVE,
            "The look-up has nothing to do with what the task asks.",
        ),
    ];
    Question::Choice {
        instructions: "Should the run make this look-up before it writes?".to_string(),
        criteria: criteria
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
    }
}

/// What is known when an offer is made.
pub(crate) struct Known<'a> {
    /// The task's own words, as many as the search takes.
    pub query: Option<String>,
    pub candidates: &'a [Candidate],
    /// Where the look-ups so far placed their passages, each page not read yet (S415).
    pub places: &'a [Place],
    /// The run's look-up tools: offered, not withheld, changing nothing.
    pub lookups: &'a [ToolOffer],
    /// Whether code's rules allow a plain fact answered from the map alone (S367).
    pub may_answer_a_fact: bool,
    /// Whether code's rules allow writing with nothing looked up.
    pub may_write: bool,
    /// Whether the run has a planner to hand up to.
    pub may_hand_up: bool,
}

/// The actions code offers: every look-up it can bind, then writing and the hand-up where its rules
/// allow them. A look-up whose bound call does not fit its tool's schema is not offered.
pub(crate) fn offer(known: &Known<'_>) -> Offer {
    let mut calls: Vec<(AskedCall, String)> = Vec::new();
    let mut add = |name: &str, args: serde_json::Value, words: String| {
        let call = AskedCall {
            name: name.to_string(),
            args,
            why: words.clone(),
            part: None,
        };
        let twice = calls
            .iter()
            .any(|(c, _)| c.name == call.name && c.args == call.args);
        if !twice && check_call(known.lookups, &call).is_ok() {
            calls.push((call, words));
        }
    };
    if let Some(query) = &known.query {
        add(
            SEARCH_PROJECT,
            json!({ "query": query }),
            format!("search the documents for: {query}"),
        );
        add(
            WIKI,
            json!({ "op": "search", "query": query }),
            format!("search the Wiki for: {query}"),
        );
    }
    let things: Vec<&str> = known
        .candidates
        .iter()
        .filter_map(|c| match c {
            Candidate::Thing { name, .. } => Some(name.trim()),
            Candidate::Document { .. } => None,
        })
        .filter(|n| !n.is_empty())
        .take(NAMED_MOST)
        .collect();
    // What the map holds of those things, as System One is shown it (S378).
    let shown: Vec<String> = known
        .candidates
        .iter()
        .filter_map(|c| match c {
            Candidate::Thing {
                name,
                links,
                found: false,
            } if !name.trim().is_empty() => Some(links),
            _ => None,
        })
        .take(NAMED_MOST)
        .flatten()
        .fold(Vec::new(), |mut all, l| {
            if !all.contains(l) {
                all.push(l.clone());
            }
            all
        });
    for name in &things {
        add(
            NEIGHBOURHOOD,
            json!({ "node": name }),
            format!("what touches {name} in the map, and why"),
        );
        add(
            TIMELINE,
            json!({ "around": name }),
            format!("what happened around {name}, in date order"),
        );
    }
    if let [a, b, ..] = things.as_slice() {
        for (from, to) in [(a, b), (b, a)] {
            add(
                CAUSAL_PATHS,
                json!({ "from": from, "to": to }),
                format!("how {from} led to {to}"),
            );
        }
    }
    let documents = known
        .candidates
        .iter()
        .filter_map(|c| match c {
            Candidate::Document { path } => Some((path.trim(), 1)),
            Candidate::Thing { .. } => None,
        })
        .chain(known.places.iter().map(|p| (p.path.trim(), p.page)))
        .filter(|(p, _)| !p.is_empty())
        .take(NAMED_MOST);
    for (path, page) in documents {
        // The first page is asked for without its number, so one page is always one call.
        match page {
            1 => add(
                READ_DOCUMENT,
                json!({ "path": path }),
                format!("read the document {path}"),
            ),
            _ => add(
                READ_DOCUMENT,
                json!({ "path": path, "page": page }),
                format!("read page {page} of the document {path}"),
            ),
        }
    }
    let class_of = |tool: &str| {
        known
            .lookups
            .iter()
            .find(|t| t.name == tool)
            .map_or(ToolClass::A, |t| t.class)
    };
    let walks = calls
        .iter()
        .any(|(c, _)| [NEIGHBOURHOOD, TIMELINE, CAUSAL_PATHS].contains(&c.name.as_str()));
    let mut actions: Vec<Offered> = calls
        .into_iter()
        .enumerate()
        .map(|(i, (call, words))| Offered {
            id: format!("a{}", i + 1),
            needs: vec![Need::Lookup {
                tool: call.name.clone(),
            }],
            permission: class_of(&call.name),
            cost: Cost {
                tool_calls: 1,
                model_calls: 0,
            },
            act: Act::Lookup { call },
            words,
        })
        .collect();
    // The passages behind the links depend on a walk: offered only beside one.
    if walks && known.lookups.iter().any(|t| t.name == EVIDENCE) {
        actions.push(Offered {
            id: PICK_EVIDENCE.to_string(),
            act: Act::Evidence,
            words: "the quoted passages behind the links those walks of the map show".to_string(),
            needs: vec![
                Need::Lookup {
                    tool: EVIDENCE.to_string(),
                },
                Need::LinksShown,
            ],
            permission: class_of(EVIDENCE),
            cost: Cost {
                tool_calls: 1,
                model_calls: 0,
            },
        });
    }
    // A plain fact from the map needs a walk code could bind, the quotes behind its links, and a
    // link of the map to show System One (S378): with none, nothing says the map answers it.
    let walked = actions
        .iter()
        .any(|a| matches!(&a.act, Act::Lookup { call } if call.name == NEIGHBOURHOOD));
    if known.may_answer_a_fact
        && walked
        && !shown.is_empty()
        && known.lookups.iter().any(|t| t.name == EVIDENCE)
    {
        actions.push(Offered {
            id: PICK_FACT.to_string(),
            act: Act::Fact,
            words: "answer a plain fact from the map's links as they stand, in a fixed form"
                .to_string(),
            needs: vec![
                Need::Lookup {
                    tool: NEIGHBOURHOOD.to_string(),
                },
                Need::Lookup {
                    tool: EVIDENCE.to_string(),
                },
                Need::LinksShown,
            ],
            permission: class_of(NEIGHBOURHOOD),
            cost: Cost {
                tool_calls: 1 + u32::try_from(FACT_LINKS).unwrap_or(u32::MAX),
                model_calls: 0,
            },
        });
    }
    if known.may_write {
        actions.push(Offered {
            id: PICK_WRITE.to_string(),
            act: Act::Write,
            words: "write now, looking nothing up".to_string(),
            needs: vec![Need::SomethingToWriteFrom],
            permission: ToolClass::A,
            cost: Cost {
                tool_calls: 0,
                model_calls: 1,
            },
        });
    }
    if known.may_hand_up {
        actions.push(Offered {
            id: PICK_HAND_UP.to_string(),
            act: Act::HandUp,
            words: "hand the planning up to the chat model".to_string(),
            needs: Vec::new(),
            permission: ToolClass::A,
            cost: Cost {
                tool_calls: 0,
                model_calls: 1,
            },
        });
    }
    // The links are shown only beside the way they bear on.
    let shown = match actions.iter().any(|a| a.act == Act::Fact) {
        true => shown,
        false => Vec::new(),
    };
    Offer { actions, shown }
}

/// Whether a call is the walk of what touches a thing: the one a plain fact is answered from.
pub(crate) fn walks_what_touches(call: &AskedCall) -> bool {
    call.name == NEIGHBOURHOOD
}

/// Whether a call fetches the quotes behind links.
pub(crate) fn fetches_quotes(call: &AskedCall) -> bool {
    call.name == EVIDENCE
}

/// Whether a task's own words ask for more than a plain fact: to explain, weigh or sum up. Code's
/// rule, before System One is asked: an explanation is never answered by a list of links (S367).
pub(crate) fn asks_to_explain(task: &str) -> bool {
    // "What led to", a cause or a reason asks why in other words (S378, `assumption`).
    const WORDS: [&str; 28] = [
        "why",
        "led",
        "cause",
        "caused",
        "causes",
        "reason",
        "reasons",
        "explain",
        "explains",
        "explanation",
        "describe",
        "summarise",
        "summarize",
        "summary",
        "compare",
        "comparison",
        "analyse",
        "analyze",
        "analysis",
        "discuss",
        "assess",
        "evaluate",
        "review",
        "implications",
        "argue",
        "outline",
        "overview",
        "because",
    ];
    // "How" asks for an explanation unless it counts: how many, how much, how long, how often.
    const COUNTS: [&str; 6] = ["many", "much", "long", "often", "old", "far"];
    // Each word with the sentence it is in, and whether a comma comes just before it. A sentence
    // ends at ; ? ! and at a full stop before a capital or the end ("Gen. led" goes on).
    let chars: Vec<char> = task.chars().collect();
    let mut words: Vec<(usize, bool, String)> = Vec::new();
    let (mut sentence, mut comma, mut word) = (0usize, false, String::new());
    for (i, c) in chars.iter().enumerate() {
        if c.is_alphanumeric() {
            word.push(*c);
            continue;
        }
        if !word.is_empty() {
            words.push((sentence, comma, word.to_lowercase()));
            word.clear();
            comma = false;
        }
        match c {
            ',' => comma = true,
            ';' | '?' | '!' => sentence += 1,
            '.' if chars[i + 1..]
                .iter()
                .find(|n| !n.is_whitespace())
                .is_none_or(|n| n.is_uppercase()) =>
            {
                sentence += 1;
            }
            _ => {}
        }
    }
    if !word.is_empty() {
        words.push((sentence, comma, word.to_lowercase()));
    }
    words.iter().enumerate().any(|(i, (at, _, w))| {
        let next = words.get(i + 1).map(|(_, _, n)| n.as_str());
        // "Led to" and "led up to" ask why. A "to" further on ("led the board to postpone") asks why
        // only where the question word nearest before it in its sentence is no "who" or "which" asking
        // for the one who led ("which general, in 1814, led the army to Paris?", "who led the team to
        // the final?"): "which X led Y to Z" is read as asking who, as a person reading it might,
        // and "who wrote the memo, and what led the board to postpone?" as asking why. A "who" or
        // "which" between commas, with a comma before "led", is a clause about something else ("the
        // report, which Helen wrote, led …") and does not count; one after a fronted phrase does
        // ("after the fire, who led …").
        let asks_who = words[..i]
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, (s, _, _))| s == at)
            .find(|(j, (_, after_comma, p))| {
                p == "what"
                    || ((p == "who" || p == "which")
                        && !(*after_comma && words[j + 1..=i].iter().any(|(_, comma, _)| *comma)))
            })
            .is_some_and(|(_, (_, _, p))| p != "what");
        let led_to = next == Some("to")
            || (next == Some("up") && words.get(i + 2).is_some_and(|(_, _, n)| n == "to"))
            || (!asks_who && words.iter().skip(i + 1).take(4).any(|(_, _, n)| n == "to"));
        (WORDS.contains(&w.as_str()) && (w != "led" || led_to))
            || (w == "how" && !next.is_some_and(|n| COUNTS.contains(&n)))
    })
}

/// Whether a task asks only why (S412): every word of explaining it holds is one of cause or reason
/// ("why was the opening postponed?", "what led to the delay?"), none of weighing, describing or
/// summing up. Such a task may be answered from the causes the map states.
pub(crate) fn asks_why(task: &str) -> bool {
    const WHY: [&str; 8] = [
        "why", "led", "cause", "caused", "causes", "reason", "reasons", "because",
    ];
    let rest: Vec<&str> = task
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !WHY.contains(&w.to_lowercase().as_str()))
        .collect();
    asks_to_explain(task) && !asks_to_explain(&rest.join(" "))
}

/// Whether a task asks after several things and the state of each (S462): a word that asks after
/// more than one, such as which or each, beside a state said of them ("are done", "still open",
/// "been finished") or asked for by name (status, progress). Words alone, not the task's kind: the
/// caller asks it only of a question.
pub(crate) fn asks_each_state(task: &str) -> bool {
    const SEVERAL: [&str; 6] = ["which", "each", "every", "all", "list", "them"];
    const SAID: [&str; 10] = [
        "done",
        "complete",
        "completed",
        "finished",
        "closed",
        "open",
        "outstanding",
        "pending",
        "resolved",
        "delivered",
    ];
    const BEFORE: [&str; 9] = [
        "is", "are", "was", "were", "been", "be", "still", "yet", "now",
    ];
    const NAMED: [&str; 2] = ["status", "progress"];
    let words: Vec<String> = task
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let several = words.iter().any(|w| SEVERAL.contains(&w.as_str()));
    let state = words.iter().enumerate().any(|(i, w)| {
        NAMED.contains(&w.as_str())
            || (SAID.contains(&w.as_str()) && i > 0 && BEFORE.contains(&words[i - 1].as_str()))
    });
    several && state
}

/// The link kinds that state a cause (S412): the base ontology's.
pub(crate) const CAUSAL_KINDS: [&str; 2] = ["CAUSED", "CONTRIBUTED_TO"];

/// Whether a link as System One is shown it among a thing's links ([`link_reads`]) states a cause:
/// its reading alone, never the quote shown after it (`reads: "quote"`).
pub(crate) fn reads_as_a_cause(shown: &str) -> bool {
    let reads = shown.split_once(": \"").map_or(shown, |(reads, _)| reads);
    CAUSAL_KINDS.iter().any(|k| {
        let kind = format!(" {} ", k.to_lowercase().replace(['_', '.'], " "));
        reads.contains(&kind)
    })
}

/// The call for the passages behind links, its handles bound: at most [`EVIDENCE_MOST`].
pub(crate) fn evidence_call(handles: &[String]) -> AskedCall {
    let of: Vec<&String> = handles.iter().take(EVIDENCE_MOST).collect();
    AskedCall {
        name: EVIDENCE.to_string(),
        args: json!({ "of": of }),
        why: "the quoted passages behind the links the walks showed".to_string(),
        part: None,
    }
}
