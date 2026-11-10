//! A search's results put in order of relevance to the task by System One: one score question a result,
//! up to [`ORDER_MAX`] in a request. It orders and nothing else: every result is kept, and with no
//! System One, or when it cannot be asked, the engines' own order stands and is said.

use crate::SearchResult;
use cc_catalogue::Catalogued;
use cc_models::{Answer, DecisionModel, Question};
use std::collections::{BTreeMap, VecDeque};

/// The most results System One scores, one question each in one request; any past them follow in the
/// engines' own order.
pub const ORDER_MAX: usize = cc_models::MAX_QUESTIONS;

/// The scale each result is scored on, least relevant first.
pub const LEVELS: [&str; 4] = [
    "Not relevant to the task.",
    "On the task's subject, but unlikely to help with it.",
    "Likely to help with the task.",
    "Speaks directly to what the task needs.",
];

/// How a search's results were ordered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ordered {
    /// By System One's relevance score, most relevant first.
    ByRelevance,
    /// As the engines gave them, with why, in plain words.
    EnginesOrder(String),
}

impl Ordered {
    /// Why the engines' own order stands, when it does.
    pub fn note(&self) -> Option<&str> {
        match self {
            Ordered::ByRelevance => None,
            Ordered::EnginesOrder(why) => Some(why),
        }
    }
}

fn question(result: &SearchResult) -> Question {
    Question::Score {
        instructions: format!(
            "How relevant is this search result to the task?\nTitle: {}\nAddress: {}\nSnippet: {}",
            result.title, result.url, result.snippet
        ),
        levels: LEVELS.iter().map(|l| l.to_string()).collect(),
    }
}

/// `results` with the first [`ORDER_MAX`] by System One's relevance score against `task`, best first
/// (equal scores keep the engines' order), then any others as they were. Every result given comes back.
/// A request the model finds too long is asked again in halves, down to one result, which then counts as
/// least relevant rather than being dropped.
pub async fn order<M: DecisionModel>(
    model: Option<&M>,
    task: &str,
    results: Vec<SearchResult>,
) -> (Vec<SearchResult>, Ordered) {
    let Some(model) = model else {
        return (
            results,
            Ordered::EnginesOrder(
                "In the search engines' own order: there is no System One model to score them."
                    .into(),
            ),
        );
    };
    let depth = results.len().min(ORDER_MAX);
    if depth < 2 {
        return (results, Ordered::ByRelevance);
    }
    let state = format!("Task: {}", task.trim());
    let mut scores = vec![-1.0_f64; depth];
    let mut scored_any = false;
    let mut batches: VecDeque<(usize, usize)> = VecDeque::from([(0, depth)]);
    while let Some((from, to)) = batches.pop_front() {
        let questions: BTreeMap<String, Question> = (from..to)
            .map(|i| (format!("r{i:02}"), question(&results[i])))
            .collect();
        let answers = match model.decide(&state, &questions).await {
            Ok(a) => a,
            Err(e) => {
                return (
                    results,
                    Ordered::EnginesOrder(format!(
                        "In the search engines' own order: System One could not be asked ({}).",
                        e.entry().message.trim_end_matches('.')
                    )),
                );
            }
        };
        let read: Vec<Option<f64>> = (from..to)
            .map(|i| match answers.get(&format!("r{i:02}")) {
                Some(Answer::Score { score, .. }) => Some(*score),
                _ => None,
            })
            .collect();
        if read.iter().all(Option::is_none) && to - from > 1 {
            let mid = from + (to - from) / 2;
            batches.push_back((from, mid));
            batches.push_back((mid, to));
            continue;
        }
        for (i, score) in (from..to).zip(read) {
            if let Some(s) = score {
                scores[i] = s;
                scored_any = true;
            }
        }
    }
    if !scored_any {
        return (
            results,
            Ordered::EnginesOrder(
                "In the search engines' own order: System One gave no score for any of them."
                    .into(),
            ),
        );
    }
    let mut rest = results.into_iter();
    let mut head: Vec<(f64, SearchResult)> = scores.into_iter().zip(rest.by_ref()).collect();
    head.sort_by(|a, b| b.0.total_cmp(&a.0));
    (
        head.into_iter().map(|(_, r)| r).chain(rest).collect(),
        Ordered::ByRelevance,
    )
}
