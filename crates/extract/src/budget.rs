//! The month's extraction budget (S047): how many tokens the maps the app starts on its own may spend
//! reading a project's new and changed files in a calendar month, what the month has spent, and the
//! documents the budget held back. All kept in the project's own file.
//!
//! Specified on the Causal Companion wiki: Product/Knowledge/Ingest.md (New files).

use crate::ExtractError;
use cc_store::{Migrations, ProjectStore, Val};

/// The budget's own migrations. Append a step; never edit one.
pub const BUDGET_MIGRATIONS: Migrations = (
    "extract-budget",
    &[
        // No budget row is the default budget. A month is `2026-11`. What a map the app started on
        // its own spent counts towards the budget; what a map the person started spent is kept beside
        // it and counts towards nothing.
        "CREATE TABLE extract_budget (
            only_row INTEGER PRIMARY KEY CHECK (only_row = 1),
            tokens INTEGER NOT NULL CHECK (tokens >= 0)
        );
        CREATE TABLE extract_spend (
            month TEXT PRIMARY KEY CHECK (length(month) = 7),
            own INTEGER NOT NULL DEFAULT 0 CHECK (own >= 0),
            asked INTEGER NOT NULL DEFAULT 0 CHECK (asked >= 0)
        );
        CREATE TABLE extract_waiting (
            doc_id TEXT PRIMARY KEY,
            month TEXT NOT NULL CHECK (length(month) = 7)
        );",
    ],
);

/// The tokens a month a project's own maps may spend until the person sets another figure: about 300
/// parts of a document read and summarised. An `assumption`, to be set against what real maps spend.
pub const DEFAULT_MONTHLY_TOKENS: u64 = 2_000_000;

/// Who started the map whose calls are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    /// The person: Map, Map them now, a project just made, the `harness` command. Read whatever the
    /// month has spent.
    ByPerson,
    /// The app, on its own, when a mapped project is opened: held to the month's budget.
    OnItsOwn,
}

/// What a map would still ask a model about one document, its text and the prompt being as they are:
/// what the budget may hold back, and what it may not call waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owed {
    /// Nothing: it is read, or summarised, or holds nothing to ask about.
    Nothing,
    /// Something no map has asked a model yet.
    Untried,
    /// Only what a map asked before and could not do, with why each time. Any map that may ask a
    /// model asks again; a document does not wait on a budget for it, as mapping it now may fail the
    /// same way.
    FailedBefore(Vec<String>),
}

/// What a month's maps have spent, in tokens read and written by calls that were made: a reply taken
/// from the response cache costs nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spent {
    /// By maps the app started on its own: what the budget is held against.
    pub own: u64,
    /// By maps the person started.
    pub asked: u64,
}

fn tokens(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn count(v: u64) -> Val {
    Val::Int(i64::try_from(v).unwrap_or(i64::MAX))
}

/// The project's budget in tokens a month: [`DEFAULT_MONTHLY_TOKENS`] until the person sets one. Zero
/// means nothing is read on its own.
pub fn monthly_budget(store: &ProjectStore) -> Result<u64, ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    let rows = store.db().rows("SELECT tokens FROM extract_budget", &[])?;
    Ok(match rows.first() {
        Some(r) => tokens(r.int(0)?),
        None => DEFAULT_MONTHLY_TOKENS,
    })
}

/// Sets the project's budget in tokens a month, kept with the project.
pub fn set_monthly_budget(store: &ProjectStore, budget: u64) -> Result<(), ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    store.db().exec(
        "INSERT INTO extract_budget (only_row, tokens) VALUES (1, ?)
         ON CONFLICT (only_row) DO UPDATE SET tokens = excluded.tokens",
        &[count(budget)],
    )?;
    Ok(())
}

/// What `month`'s maps have spent so far.
pub fn spent(store: &ProjectStore, month: &str) -> Result<Spent, ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT own, asked FROM extract_spend WHERE month = ?",
        &[month.into()],
    )?;
    Ok(match rows.first() {
        Some(r) => Spent {
            own: tokens(r.int(0)?),
            asked: tokens(r.int(1)?),
        },
        None => Spent::default(),
    })
}

/// Adds what one call that was made read and wrote to `month`'s count, under who started its map.
pub fn spend(
    store: &ProjectStore,
    month: &str,
    started: Started,
    used: u64,
) -> Result<(), ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    let (own, asked) = match started {
        Started::OnItsOwn => (used, 0),
        Started::ByPerson => (0, used),
    };
    store.db().exec(
        "INSERT INTO extract_spend (month, own, asked) VALUES (?1, ?2, ?3)
         ON CONFLICT (month) DO UPDATE SET own = own + excluded.own, asked = asked + excluded.asked",
        &[month.into(), count(own), count(asked)],
    )?;
    Ok(())
}

/// Whether what the app's own maps spent in `month` has reached the project's budget.
pub fn budget_reached(store: &ProjectStore, month: &str) -> Result<bool, ExtractError> {
    Ok(spent(store, month)?.own >= monthly_budget(store)?)
}

/// Marks a document as held back by `month`'s budget.
pub fn hold(store: &ProjectStore, doc_id: &str, month: &str) -> Result<(), ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    store.db().exec(
        "INSERT INTO extract_waiting (doc_id, month) VALUES (?1, ?2)
         ON CONFLICT (doc_id) DO UPDATE SET month = excluded.month",
        &[doc_id.into(), month.into()],
    )?;
    Ok(())
}

/// Takes a document's mark away: a map has taken it up.
pub fn release(store: &ProjectStore, doc_id: &str) -> Result<(), ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    store.db().exec(
        "DELETE FROM extract_waiting WHERE doc_id = ?",
        &[doc_id.into()],
    )?;
    Ok(())
}

/// Takes away the mark of every document not among `kept`: one that left the folders waits for
/// nothing.
pub fn release_all_but(store: &ProjectStore, kept: &[&str]) -> Result<(), ExtractError> {
    for id in waiting_in_any_month(store)? {
        if !kept.contains(&id.as_str()) {
            release(store, &id)?;
        }
    }
    Ok(())
}

fn waiting_in_any_month(store: &ProjectStore) -> Result<Vec<String>, ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    let rows = store
        .db()
        .rows("SELECT doc_id FROM extract_waiting ORDER BY doc_id", &[])?;
    rows.iter()
        .map(|r| Ok(r.text(0)?.to_string()))
        .collect::<Result<_, ExtractError>>()
}

/// The documents `month`'s budget is holding back, by id. One held back in an earlier month is not
/// among them: a new month's budget is whole, and the next map on its own reads it.
pub fn waiting(store: &ProjectStore, month: &str) -> Result<Vec<String>, ExtractError> {
    store.migrate(BUDGET_MIGRATIONS)?;
    let rows = store.db().rows(
        "SELECT doc_id FROM extract_waiting WHERE month = ? ORDER BY doc_id",
        &[month.into()],
    )?;
    rows.iter()
        .map(|r| Ok(r.text(0)?.to_string()))
        .collect::<Result<_, ExtractError>>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_store::testing::temp_project;

    #[test]
    fn a_project_has_the_default_budget_until_one_is_set_and_zero_is_a_budget() {
        let (_t, store) = temp_project("budget-set").expect("project");
        assert_eq!(
            monthly_budget(&store).expect("read"),
            DEFAULT_MONTHLY_TOKENS
        );
        set_monthly_budget(&store, 150_000).expect("set");
        assert_eq!(monthly_budget(&store).expect("read"), 150_000);
        set_monthly_budget(&store, 0).expect("set");
        assert_eq!(monthly_budget(&store).expect("read"), 0);
        assert!(
            budget_reached(&store, "2026-11").expect("read"),
            "a budget of nothing is reached before anything is spent"
        );
    }

    #[test]
    fn only_what_the_apps_own_maps_spend_in_the_month_counts_towards_the_budget() {
        let (_t, store) = temp_project("budget-spend").expect("project");
        set_monthly_budget(&store, 100).expect("set");
        spend(&store, "2026-11", Started::ByPerson, 5_000).expect("spent");
        spend(&store, "2026-11", Started::OnItsOwn, 60).expect("spent");
        assert_eq!(
            spent(&store, "2026-11").expect("read"),
            Spent {
                own: 60,
                asked: 5_000
            }
        );
        assert!(
            !budget_reached(&store, "2026-11").expect("read"),
            "what the person's own map spent is not held against it"
        );
        spend(&store, "2026-11", Started::OnItsOwn, 40).expect("spent");
        assert!(budget_reached(&store, "2026-11").expect("read"));
        // A new month starts from nothing.
        assert_eq!(spent(&store, "2026-12").expect("read"), Spent::default());
        assert!(!budget_reached(&store, "2026-12").expect("read"));
    }

    #[test]
    fn a_document_held_back_waits_for_its_month_only_and_until_a_map_takes_it_up() {
        let (_t, store) = temp_project("budget-wait").expect("project");
        hold(&store, "doc_b", "2026-11").expect("held");
        hold(&store, "doc_a", "2026-11").expect("held");
        hold(&store, "doc_a", "2026-11").expect("held again, once");
        assert_eq!(
            waiting(&store, "2026-11").expect("read"),
            vec!["doc_a".to_string(), "doc_b".to_string()]
        );
        assert!(
            waiting(&store, "2026-12").expect("read").is_empty(),
            "the next month's budget is whole"
        );
        release(&store, "doc_a").expect("released");
        assert_eq!(
            waiting(&store, "2026-11").expect("read"),
            vec!["doc_b".to_string()]
        );
        hold(&store, "doc_gone", "2026-11").expect("held");
        release_all_but(&store, &["doc_b"]).expect("released");
        assert_eq!(
            waiting(&store, "2026-11").expect("read"),
            vec!["doc_b".to_string()]
        );
    }
}
