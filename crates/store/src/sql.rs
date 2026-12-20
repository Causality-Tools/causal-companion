//! The small SQL surface owner crates use (`graph`, `codex`, `ingest`, …). It never exposes `rusqlite`:
//! values go in as [`Val`] and come back as [`Row`]s of `Val`, so only this crate names SQLite.

use crate::{Result, StoreError};
use rusqlite::Connection;
use rusqlite::types::{ToSqlOutput, ValueRef};

/// One SQL value, in or out.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl From<i64> for Val {
    fn from(v: i64) -> Self {
        Val::Int(v)
    }
}
impl From<usize> for Val {
    fn from(v: usize) -> Self {
        Val::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }
}
impl From<bool> for Val {
    fn from(v: bool) -> Self {
        Val::Int(i64::from(v))
    }
}
impl From<f64> for Val {
    fn from(v: f64) -> Self {
        Val::Real(v)
    }
}
impl From<&str> for Val {
    fn from(v: &str) -> Self {
        Val::Text(v.to_string())
    }
}
impl From<String> for Val {
    fn from(v: String) -> Self {
        Val::Text(v)
    }
}
impl From<&String> for Val {
    fn from(v: &String) -> Self {
        Val::Text(v.clone())
    }
}
impl From<Vec<u8>> for Val {
    fn from(v: Vec<u8>) -> Self {
        Val::Blob(v)
    }
}
impl From<&[u8]> for Val {
    fn from(v: &[u8]) -> Self {
        Val::Blob(v.to_vec())
    }
}
impl<T: Into<Val>> From<Option<T>> for Val {
    fn from(v: Option<T>) -> Self {
        v.map_or(Val::Null, Into::into)
    }
}

/// Binds a `Val` without copying it. Private, so `rusqlite` never shows in the public surface.
struct Bind<'a>(&'a Val);

impl rusqlite::ToSql for Bind<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(match self.0 {
            Val::Null => ValueRef::Null,
            Val::Int(i) => ValueRef::Integer(*i),
            Val::Real(r) => ValueRef::Real(*r),
            Val::Text(s) => ValueRef::Text(s.as_bytes()),
            Val::Blob(b) => ValueRef::Blob(b),
        }))
    }
}

/// One result row, read by column position with typed getters.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    values: Vec<Val>,
}

impl Row {
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn get(&self, i: usize) -> Option<&Val> {
        self.values.get(i)
    }
    pub fn values(&self) -> &[Val] {
        &self.values
    }
    pub fn int(&self, i: usize) -> Result<i64> {
        match self.values.get(i) {
            Some(Val::Int(v)) => Ok(*v),
            _ => Err(column(i, "a whole number")),
        }
    }
    pub fn real(&self, i: usize) -> Result<f64> {
        match self.values.get(i) {
            Some(Val::Real(v)) => Ok(*v),
            Some(Val::Int(v)) => Ok(*v as f64),
            _ => Err(column(i, "a number")),
        }
    }
    pub fn bool(&self, i: usize) -> Result<bool> {
        Ok(self.int(i)? != 0)
    }
    pub fn text(&self, i: usize) -> Result<&str> {
        match self.values.get(i) {
            Some(Val::Text(v)) => Ok(v),
            _ => Err(column(i, "text")),
        }
    }
    pub fn blob(&self, i: usize) -> Result<&[u8]> {
        match self.values.get(i) {
            Some(Val::Blob(v)) => Ok(v),
            _ => Err(column(i, "bytes")),
        }
    }
    pub fn opt_int(&self, i: usize) -> Result<Option<i64>> {
        match self.values.get(i) {
            Some(Val::Null) => Ok(None),
            _ => self.int(i).map(Some),
        }
    }
    pub fn opt_text(&self, i: usize) -> Result<Option<&str>> {
        match self.values.get(i) {
            Some(Val::Null) => Ok(None),
            _ => self.text(i).map(Some),
        }
    }
}

fn column(index: usize, wanted: &'static str) -> StoreError {
    StoreError::Column { index, wanted }
}

fn exec_on(conn: &Connection, sql: &str, params: &[Val]) -> Result<usize> {
    let mut s = conn.prepare_cached(sql)?;
    Ok(s.execute(rusqlite::params_from_iter(params.iter().map(Bind)))?)
}

fn rows_on(conn: &Connection, sql: &str, params: &[Val]) -> Result<Vec<Row>> {
    let mut s = conn.prepare_cached(sql)?;
    let n = s.column_count();
    let mut rows = s.query(rusqlite::params_from_iter(params.iter().map(Bind)))?;
    let mut out = Vec::new();
    while let Some(r) = rows.next()? {
        let mut values = Vec::with_capacity(n);
        for i in 0..n {
            values.push(match r.get_ref(i)? {
                ValueRef::Null => Val::Null,
                ValueRef::Integer(v) => Val::Int(v),
                ValueRef::Real(v) => Val::Real(v),
                ValueRef::Text(t) => Val::Text(String::from_utf8_lossy(t).into_owned()),
                ValueRef::Blob(b) => Val::Blob(b.to_vec()),
            });
        }
        out.push(Row { values });
    }
    Ok(out)
}

/// The time a file's statements have taken since it was opened (S449), in nanoseconds: a count
/// kept beside the connection, which holds no statement and none of its values.
pub(crate) type Spent = std::cell::Cell<u64>;

/// Runs `f` and adds the time it took to `spent`, where the file keeps one.
fn timed<T>(spent: Option<&Spent>, f: impl FnOnce() -> T) -> T {
    let Some(spent) = spent else {
        return f();
    };
    let began = std::time::Instant::now();
    let out = f();
    let took = u64::try_from(began.elapsed().as_nanos()).unwrap_or(u64::MAX);
    spent.set(spent.get().saturating_add(took));
    out
}

/// A database file, for the crate that owns the tables it names. Statements are cached per file.
#[derive(Clone, Copy)]
pub struct Db<'c> {
    conn: &'c Connection,
    spent: Option<&'c Spent>,
}

impl<'c> Db<'c> {
    pub(crate) fn new(conn: &'c Connection) -> Self {
        Self { conn, spent: None }
    }

    /// The same file, the time of each statement added to `spent` (S449).
    pub(crate) fn timed(conn: &'c Connection, spent: &'c Spent) -> Self {
        Self {
            conn,
            spent: Some(spent),
        }
    }

    /// Runs one statement; returns how many rows it changed.
    pub fn exec(&self, sql: &str, params: &[Val]) -> Result<usize> {
        timed(self.spent, || exec_on(self.conn, sql, params))
    }

    /// Runs one query and returns every row.
    pub fn rows(&self, sql: &str, params: &[Val]) -> Result<Vec<Row>> {
        timed(self.spent, || rows_on(self.conn, sql, params))
    }

    /// Runs `f` in one transaction: committed if it returns `Ok`, rolled back if it returns `Err`.
    /// Reads inside it see one snapshot of the file, so a walk never mixes two states. It takes its
    /// turn to write at the start (S464): a transaction begun as a read and then writing, after
    /// another connection wrote, is refused at once ("database is locked"), where one that begins
    /// as a writer waits for the other, within the connection's busy timeout. A map and an ask in
    /// the window each write the project's file.
    pub fn tx<T, E: From<StoreError>>(
        &self,
        f: impl FnOnce(&Tx<'_>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        // A file opened only to read (a project drawn on, `query_only`) never writes: its snapshot is
        // begun as one.
        let reads_only = self.conn.is_readonly(rusqlite::MAIN_DB).unwrap_or(true)
            || !self
                .conn
                .query_row("PRAGMA query_only", [], |r| r.get::<_, i64>(0))
                .is_ok_and(|on| on == 0);
        self.begun(reads_only, f)
    }

    /// Runs `f` in one snapshot that only reads, as [`Db::tx`] does but never taking the turn to
    /// write: a walk an ask makes runs beside a map's writes rather than waiting behind them. A
    /// write inside it may be refused while another connection writes.
    pub fn read_tx<T, E: From<StoreError>>(
        &self,
        f: impl FnOnce(&Tx<'_>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        self.begun(true, f)
    }

    fn begun<T, E: From<StoreError>>(
        &self,
        reads_only: bool,
        f: impl FnOnce(&Tx<'_>) -> std::result::Result<T, E>,
    ) -> std::result::Result<T, E> {
        let behaviour = match reads_only {
            false => rusqlite::TransactionBehavior::Immediate,
            true => rusqlite::TransactionBehavior::Deferred,
        };
        let t = timed(self.spent, || {
            rusqlite::Transaction::new_unchecked(self.conn, behaviour)
        })
        .map_err(|e| E::from(e.into()))?;
        let out = f(&Tx {
            conn: &t,
            spent: self.spent,
        })?;
        timed(self.spent, || t.commit()).map_err(|e| E::from(e.into()))?;
        Ok(out)
    }
}

/// A transaction in progress (see [`Db::tx`]).
pub struct Tx<'t> {
    conn: &'t Connection,
    spent: Option<&'t Spent>,
}

impl Tx<'_> {
    pub fn exec(&self, sql: &str, params: &[Val]) -> Result<usize> {
        timed(self.spent, || exec_on(self.conn, sql, params))
    }
    pub fn rows(&self, sql: &str, params: &[Val]) -> Result<Vec<Row>> {
        timed(self.spent, || rows_on(self.conn, sql, params))
    }
}
