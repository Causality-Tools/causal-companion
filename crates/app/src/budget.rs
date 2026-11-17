//! The extraction budget as the person meets it (S047): the tokens a month the maps the app starts
//! on its own may spend in a project, what this month's have spent, and the files the budget holds
//! back. The figure is the person's, set once in the app's settings for every project (S287): a
//! project's store keeps a copy, which a map and the window bring up to date before they read it,
//! so the window reads it beside a running map.

use crate::{AppError, Result};
use cc_catalogue::Catalogued;
use cc_store::{PersonStore, ProjectStore};

/// The person's setting that holds the budget every project follows, in tokens a month.
const APP_BUDGET: &str = "extraction.monthly_tokens";

/// The calendar month now, by UTC, as `2026-11`: the month a budget is counted over.
pub(crate) fn month_now() -> String {
    crate::utc_now_iso().chars().take(7).collect()
}

fn failed(e: cc_extract::ExtractError) -> AppError {
    AppError::Work(e.entry())
}

/// A project's extraction budget and where this month stands against it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetState {
    /// The budget, in tokens a month.
    pub tokens: u64,
    /// What the maps the app started on its own have spent this month.
    pub spent: u64,
    /// What the maps the person started have spent this month; held against nothing.
    pub asked: u64,
    /// The files the budget is holding back this month, by path.
    pub waiting: Vec<String>,
}

/// A count of tokens with its thousands apart: `2,000,000 tokens`.
fn tokens(n: u64) -> String {
    format!(
        "{} {}",
        thousands(n),
        if n == 1 { "token" } else { "tokens" }
    )
}

fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl BudgetState {
    /// Whether what the app's own maps spent this month has reached the budget.
    pub fn reached(&self) -> bool {
        self.spent >= self.tokens
    }

    /// The budget and the month so far, in a sentence or two.
    pub fn words(&self) -> String {
        let mut s = if self.tokens == 0 {
            "New and changed files are not read on their own: the budget is 0 tokens a month."
                .to_string()
        } else {
            format!(
                "New and changed files are read on their own up to {} a month; this month {} used.",
                tokens(self.tokens),
                match self.spent {
                    1 => "1 is".to_string(),
                    n => format!("{} are", thousands(n)),
                }
            )
        };
        if self.asked > 0 {
            s.push_str(&format!(
                " The maps you started used {} more, which the budget does not count.",
                thousands(self.asked)
            ));
        }
        s
    }

    /// What the Files panel says when files wait; none when none do.
    pub fn waiting_words(&self) -> Option<String> {
        let n = self.waiting.len();
        if n == 0 {
            return None;
        }
        let files = if n == 1 {
            "1 file waits".to_string()
        } else {
            format!("{n} files wait")
        };
        Some(if self.reached() {
            format!(
                "{files}: this month's extraction budget of {} is reached.",
                tokens(self.tokens)
            )
        } else {
            format!(
                "{files}: the budget has room again, and {} read when the project is next opened.",
                if n == 1 { "it is" } else { "they are" }
            )
        })
    }
}

/// The project's budget, this month's spend and the files it holds back.
pub fn budget_state(store: &ProjectStore) -> Result<BudgetState> {
    let month = month_now();
    let spent = cc_extract::spent(store, &month).map_err(failed)?;
    let held = cc_extract::waiting(store, &month).map_err(failed)?;
    let mut waiting: Vec<String> = cc_ingest::documents(store)?
        .into_iter()
        .filter(|d| held.contains(&d.id))
        .map(|d| d.path)
        .collect();
    waiting.sort();
    Ok(BudgetState {
        tokens: cc_extract::monthly_budget(store).map_err(failed)?,
        spent: spent.own,
        asked: spent.asked,
        waiting,
    })
}

/// Sets the project's budget in tokens a month, kept with the project. Nothing is read here: files
/// already waiting are read by the next map the app starts on its own, or by Map them now.
pub fn set_budget(store: &ProjectStore, tokens: u64) -> Result<()> {
    cc_extract::set_monthly_budget(store, tokens).map_err(failed)
}

/// The figure the person set for every project, if they have set one.
fn app_budget_set(person: &PersonStore) -> Result<Option<u64>> {
    Ok(person.setting(APP_BUDGET)?.and_then(|v| v.parse().ok()))
}

/// The budget every project follows, in tokens a month (S287): the figure the person set in the
/// app's settings, or the default until they set one.
pub fn app_budget(person: &PersonStore) -> Result<u64> {
    Ok(app_budget_set(person)?.unwrap_or(cc_extract::DEFAULT_MONTHLY_TOKENS))
}

/// Sets the budget every project follows, in tokens a month; 0 reads nothing on its own. Each
/// project takes it up when it is next mapped or its budget is next read.
pub fn set_app_budget(person: &PersonStore, tokens: u64) -> Result<()> {
    Ok(person.set_setting(APP_BUDGET, &tokens.to_string())?)
}

/// Brings a project's copy of the budget up to the figure the person set for every project. Until
/// they set one, the project keeps the figure it has.
pub fn follow_app_budget(person: &PersonStore, store: &ProjectStore) -> Result<()> {
    let Some(set) = app_budget_set(person)? else {
        return Ok(());
    };
    if cc_extract::monthly_budget(store).map_err(failed)? != set {
        cc_extract::set_monthly_budget(store, set).map_err(failed)?;
    }
    Ok(())
}

/// The budget every project follows, in a sentence, as the app's settings show it.
pub fn app_budget_words(budget: u64) -> String {
    if budget == 0 {
        "New and changed files are not read on their own: the budget is 0 tokens a month."
            .to_string()
    } else {
        format!(
            "New and changed files are read on their own up to {} a month in each project.",
            tokens(budget)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(tokens: u64, spent: u64, asked: u64, waiting: &[&str]) -> BudgetState {
        BudgetState {
            tokens,
            spent,
            asked,
            waiting: waiting.iter().map(|w| w.to_string()).collect(),
        }
    }

    #[test]
    fn the_budget_is_said_in_words_with_what_the_month_has_used() {
        assert_eq!(
            state(2_000_000, 1_250, 0, &[]).words(),
            "New and changed files are read on their own up to 2,000,000 tokens a month; this month 1,250 are used."
        );
        assert_eq!(
            state(500, 0, 43_000, &[]).words(),
            "New and changed files are read on their own up to 500 tokens a month; this month 0 are used. The maps you started used 43,000 more, which the budget does not count."
        );
        assert_eq!(
            state(0, 0, 0, &[]).words(),
            "New and changed files are not read on their own: the budget is 0 tokens a month."
        );
        assert_eq!(
            state(1, 1, 0, &[]).words(),
            "New and changed files are read on their own up to 1 token a month; this month 1 is used."
        );
    }

    #[test]
    fn files_that_wait_are_counted_with_why() {
        assert_eq!(state(100, 100, 0, &[]).waiting_words(), None);
        assert_eq!(
            state(1_000, 1_200, 0, &["a.md"]).waiting_words().as_deref(),
            Some("1 file waits: this month's extraction budget of 1,000 tokens is reached.")
        );
        assert_eq!(
            state(1_000, 1_000, 0, &["a.md", "b.md", "c.md"])
                .waiting_words()
                .as_deref(),
            Some("3 files wait: this month's extraction budget of 1,000 tokens is reached.")
        );
        assert_eq!(
            state(5_000, 1_200, 0, &["a.md", "b.md"])
                .waiting_words()
                .as_deref(),
            Some(
                "2 files wait: the budget has room again, and they are read when the project is next opened."
            )
        );
    }
}
