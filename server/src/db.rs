use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::catalog::{Loudness, Manifest};
use crate::quiz::LEGACY_CODE;

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("sqlite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
    #[error("database lock poisoned")]
    Poisoned,
}

pub struct Db {
    conn: Mutex<Connection>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CachedAnalysis {
    pub audio_id: String,
    pub duration: f64,
    pub loudness: Loudness,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    Play { quiz: String, track: String },
    Complete { quiz: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackDelta {
    pub title: String,
    pub plays: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportData {
    pub period_start: i64,
    pub period_end: i64,
    pub changes: Vec<TrackDelta>,
    pub new_completions: i64,
    pub total_plays: i64,
    pub total_completions: i64,
    pub spike_plays: Option<i64>,
    pub spike_completions: Option<i64>,
    pub access: Option<crate::access::Counts>,
}

const SPIKE_HISTORY: i64 = 7;
const SPIKE_MIN_HISTORY: usize = 3;
const SPIKE_FACTOR: i64 = 5;
const SPIKE_MIN_PLAYS: i64 = 50;
const SPIKE_MIN_COMPLETIONS: i64 = 5;

fn spike(history: &[(i64, i64)], span: i64, value: i64, floor: i64) -> Option<i64> {
    if history.len() < SPIKE_MIN_HISTORY || span <= 0 || value < floor {
        return None;
    }
    let past_span: i64 = history.iter().map(|(s, _)| s).sum();
    let past: i64 = history.iter().map(|(_, v)| v).sum();
    if past_span <= 0 {
        return None;
    }
    // compare per-second rates without floats: value/span vs past/past_span
    let lhs = i128::from(value) * i128::from(past_span);
    let rhs = i128::from(past) * i128::from(span);
    if lhs <= rhs * i128::from(SPIKE_FACTOR) {
        return None;
    }
    if rhs == 0 {
        return Some(0);
    }
    i64::try_from(lhs / rhs).ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxItem {
    pub id: i64,
    pub text: String,
    pub attempts: i64,
}

const SCHEMA_VERSION: i64 = 3;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS analysis(
    source_hash TEXT PRIMARY KEY,
    audio_id TEXT NOT NULL,
    duration REAL NOT NULL,
    loudness REAL,
    true_peak REAL,
    analyzed_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS plays(
    quiz TEXT NOT NULL,
    track_id TEXT NOT NULL,
    title TEXT NOT NULL,
    ord INTEGER NOT NULL,
    count INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(quiz, track_id)
);
CREATE TABLE IF NOT EXISTS archived_plays(
    quiz TEXT NOT NULL,
    set_version TEXT NOT NULL,
    track_id TEXT NOT NULL,
    title TEXT NOT NULL,
    count INTEGER NOT NULL,
    archived_at INTEGER NOT NULL,
    PRIMARY KEY(quiz, set_version, track_id)
);
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS seen_events(id TEXT PRIMARY KEY, at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS seen_events_at ON seen_events(at);
CREATE TABLE IF NOT EXISTS report_snapshot(
    quiz TEXT NOT NULL,
    track_id TEXT NOT NULL,
    count INTEGER NOT NULL,
    PRIMARY KEY(quiz, track_id)
);
CREATE TABLE IF NOT EXISTS report_history(
    quiz TEXT NOT NULL,
    at INTEGER NOT NULL,
    span INTEGER NOT NULL,
    plays INTEGER NOT NULL,
    completions INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS report_history_quiz ON report_history(quiz, at);
CREATE TABLE IF NOT EXISTS outbox(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    text TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS tg_users(
    id INTEGER PRIMARY KEY,
    first_name TEXT NOT NULL,
    last_name TEXT,
    username TEXT,
    created_at INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS tg_users_username ON tg_users(username COLLATE NOCASE);
CREATE TABLE IF NOT EXISTS access(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL,
    quiz TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending', 'granted', 'denied')),
    updated_at INTEGER NOT NULL,
    UNIQUE(user_id, quiz)
);
CREATE TABLE IF NOT EXISTS pending_grants(
    username TEXT NOT NULL COLLATE NOCASE,
    quiz TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY(username, quiz)
);
CREATE TABLE IF NOT EXISTS sessions(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    token_hash BLOB NOT NULL UNIQUE,
    user_id INTEGER NOT NULL,
    device TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_user ON sessions(user_id);
CREATE TABLE IF NOT EXISTS logins(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    code_hash BLOB NOT NULL UNIQUE,
    secret_hash BLOB NOT NULL UNIQUE,
    device TEXT NOT NULL,
    quiz TEXT,
    created_at INTEGER NOT NULL,
    user_id INTEGER,
    state TEXT NOT NULL CHECK(state IN ('new', 'opened', 'confirmed', 'cancelled', 'used'))
);
CREATE TABLE IF NOT EXISTS access_events(
    at INTEGER NOT NULL,
    quiz TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('request', 'grant', 'login'))
);
CREATE INDEX IF NOT EXISTS access_events_at ON access_events(at);
";

// databases from before quizzes had a code: everything belongs to the old quiz
const COPY_V1: [(&str, &str); 4] = [
    (
        "plays",
        "INSERT INTO plays(quiz, track_id, title, ord, count) SELECT ?1, track_id, title, ord, count FROM plays_v1",
    ),
    (
        "archived_plays",
        "INSERT INTO archived_plays(quiz, set_version, track_id, title, count, archived_at)          SELECT ?1, set_version, track_id, title, count, archived_at FROM archived_plays_v1",
    ),
    (
        "report_snapshot",
        "INSERT INTO report_snapshot(quiz, track_id, count) SELECT ?1, track_id, count FROM report_snapshot_v1",
    ),
    (
        "report_history",
        "INSERT INTO report_history(quiz, at, span, plays, completions)          SELECT ?1, at, span, plays, completions FROM report_history_v1",
    ),
];

const META_V1: [&str; 5] = [
    "current_set",
    "completions",
    "completions_snapshot",
    "last_report_at",
    "problems_fingerprint",
];

fn has_table(conn: &Connection, name: &str) -> Result<bool, DbError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, DbError> {
    let mut st = conn.prepare("SELECT name FROM pragma_table_info(?1)")?;
    let names = st.query_map([table], |r| r.get::<_, String>(0))?;
    for n in names {
        if n? == column {
            return Ok(true);
        }
    }
    Ok(false)
}

fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    let tx = conn.transaction()?;
    if version < SCHEMA_VERSION && has_table(&tx, "plays")? && !has_column(&tx, "plays", "quiz")? {
        let mut moved = Vec::new();
        for (table, _) in COPY_V1 {
            if has_table(&tx, table)? {
                tx.execute_batch(&format!("ALTER TABLE {table} RENAME TO {table}_v1"))?;
                moved.push(table);
            }
        }
        tx.execute_batch(SCHEMA)?;
        for (table, copy) in COPY_V1 {
            if moved.contains(&table) {
                tx.execute(copy, [LEGACY_CODE])?;
                tx.execute_batch(&format!("DROP TABLE {table}_v1"))?;
            }
        }
        for key in META_V1 {
            tx.execute(
                "UPDATE meta SET key = ?2 WHERE key = ?1",
                params![key, qkey(key, LEGACY_CODE)],
            )?;
        }
        tracing::info!("statistics database moved to per-quiz tables");
    } else {
        tx.execute_batch(SCHEMA)?;
    }
    if version < SCHEMA_VERSION {
        tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn qkey(name: &str, quiz: &str) -> String {
    format!("{name}:{quiz}")
}

impl Db {
    pub fn open(path: &Path) -> Result<Arc<Self>, DbError> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Arc<Self>, DbError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Arc<Self>, DbError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Arc::new(Self {
            conn: Mutex::new(conn),
        }))
    }

    pub async fn call<R, F>(self: &Arc<Self>, f: F) -> Result<R, DbError>
    where
        R: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<R, DbError> + Send + 'static,
    {
        let db = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let mut conn = db.conn.lock().map_err(|_| DbError::Poisoned)?;
            f(&mut conn)
        })
        .await?
    }
}

pub fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
        .optional()?)
}

pub fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn meta_i64(conn: &Connection, key: &str) -> Result<i64, DbError> {
    Ok(meta_get(conn, key)?
        .and_then(|v| v.parse().ok())
        .unwrap_or(0))
}

pub fn analysis_get(
    conn: &Connection,
    source_hash: &str,
) -> Result<Option<CachedAnalysis>, DbError> {
    Ok(conn
        .query_row(
            "SELECT audio_id, duration, loudness, true_peak FROM analysis WHERE source_hash = ?1",
            [source_hash],
            |r| {
                Ok(CachedAnalysis {
                    audio_id: r.get(0)?,
                    duration: r.get(1)?,
                    loudness: Loudness {
                        integrated_lufs: r.get(2)?,
                        true_peak_dbtp: r.get(3)?,
                    },
                })
            },
        )
        .optional()?)
}

pub fn analysis_put(
    conn: &Connection,
    source_hash: &str,
    a: &CachedAnalysis,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT OR REPLACE INTO analysis(source_hash, audio_id, duration, loudness, true_peak, analyzed_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6)",
        params![source_hash, a.audio_id, a.duration, a.loudness.integrated_lufs, a.loudness.true_peak_dbtp, now],
    )?;
    Ok(())
}

pub fn apply_set(
    conn: &mut Connection,
    quiz: &str,
    manifest: &Manifest,
    now: i64,
) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    let set_key = qkey("current_set", quiz);
    let previous = meta_get(&tx, &set_key)?.unwrap_or_else(|| "initial".to_owned());
    if previous != manifest.version {
        let keep: HashSet<&str> = manifest.tracks.iter().map(|t| t.id.as_str()).collect();
        let existing: Vec<(String, String, i64)> = {
            let mut st = tx.prepare("SELECT track_id, title, count FROM plays WHERE quiz = ?1")?;
            st.query_map([quiz], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?
        };
        for (id, title, count) in existing
            .into_iter()
            .filter(|(id, _, _)| !keep.contains(id.as_str()))
        {
            tx.execute(
                "INSERT INTO archived_plays(quiz, set_version, track_id, title, count, archived_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(quiz, set_version, track_id) DO UPDATE SET count = count + excluded.count",
                params![quiz, previous, id, title, count, now],
            )?;
            tx.execute(
                "DELETE FROM plays WHERE quiz = ?1 AND track_id = ?2",
                params![quiz, id],
            )?;
        }
    }
    for (ord, t) in manifest.tracks.iter().enumerate() {
        tx.execute(
            "INSERT INTO plays(quiz, track_id, title, ord, count) VALUES(?1, ?2, ?3, ?4, 0)
             ON CONFLICT(quiz, track_id) DO UPDATE SET title = excluded.title, ord = excluded.ord",
            params![
                quiz,
                t.id,
                t.title(),
                i64::try_from(ord).unwrap_or(i64::MAX)
            ],
        )?;
    }
    meta_set(&tx, &set_key, &manifest.version)?;
    tx.commit()?;
    Ok(())
}

pub fn record_events(conn: &mut Connection, events: &[Event], now: i64) -> Result<usize, DbError> {
    let tx = conn.transaction()?;
    let mut applied = 0;
    for e in events {
        if tx.execute(
            "INSERT OR IGNORE INTO seen_events(id, at) VALUES(?1, ?2)",
            params![e.id, now],
        )? == 0
        {
            continue;
        }
        match &e.kind {
            EventKind::Play { quiz, track } => {
                tx.execute(
                    "UPDATE plays SET count = count + 1 WHERE quiz = ?1 AND track_id = ?2",
                    params![quiz, track],
                )?;
            }
            EventKind::Complete { quiz } => {
                let key = qkey("completions", quiz);
                let total = meta_i64(&tx, &key)? + 1;
                meta_set(&tx, &key, &total.to_string())?;
            }
        }
        applied += 1;
    }
    tx.commit()?;
    Ok(applied)
}

pub fn prune_seen(conn: &Connection, before: i64) -> Result<usize, DbError> {
    Ok(conn.execute("DELETE FROM seen_events WHERE at < ?1", [before])?)
}

pub fn last_report_at(conn: &Connection, quiz: &str) -> Result<Option<i64>, DbError> {
    Ok(meta_get(conn, &qkey("last_report_at", quiz))?.and_then(|v| v.parse().ok()))
}

pub fn init_report_clock(conn: &mut Connection, quiz: &str, now: i64) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    if last_report_at(&tx, quiz)?.is_none() {
        snapshot(&tx, quiz)?;
        meta_set(&tx, &qkey("last_report_at", quiz), &now.to_string())?;
    }
    tx.commit()?;
    Ok(())
}

pub fn close_report_period(
    conn: &mut Connection,
    quiz: &str,
    now: i64,
    with_access: bool,
    render: impl FnOnce(&ReportData) -> Vec<String>,
) -> Result<ReportData, DbError> {
    let tx = conn.transaction()?;
    let period_start = last_report_at(&tx, quiz)?.unwrap_or(now);

    let snap: HashMap<String, i64> = {
        let mut st = tx.prepare("SELECT track_id, count FROM report_snapshot WHERE quiz = ?1")?;
        st.query_map([quiz], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    let mut rows: Vec<(String, String, i64)> = {
        let mut st =
            tx.prepare("SELECT track_id, title, count FROM plays WHERE quiz = ?1 ORDER BY ord")?;
        st.query_map([quiz], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?
    };
    let total_plays = rows.iter().map(|(_, _, c)| c).sum();
    {
        let mut st = tx.prepare(
            "SELECT track_id, title, SUM(count) FROM archived_plays WHERE quiz = ?1 AND archived_at >= ?2 GROUP BY track_id, title",
        )?;
        let archived = st.query_map(params![quiz, period_start], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        for row in archived {
            rows.push(row?);
        }
    }
    let changes: Vec<TrackDelta> = rows
        .into_iter()
        .filter_map(|(id, title, count)| {
            let plays = count - snap.get(&id).copied().unwrap_or(0);
            (plays > 0).then_some(TrackDelta { title, plays })
        })
        .collect();
    let total_completions = meta_i64(&tx, &qkey("completions", quiz))?;
    let new_completions =
        (total_completions - meta_i64(&tx, &qkey("completions_snapshot", quiz))?).max(0);
    let new_plays: i64 = changes.iter().map(|c| c.plays).sum();
    let span = now - period_start;
    let history: Vec<(i64, i64, i64)> = {
        let mut st = tx.prepare(
            "SELECT span, plays, completions FROM report_history WHERE quiz = ?1 ORDER BY at DESC LIMIT ?2",
        )?;
        st.query_map(params![quiz, SPIKE_HISTORY], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<Result<_, _>>()?
    };
    let plays_history: Vec<(i64, i64)> = history.iter().map(|(s, p, _)| (*s, *p)).collect();
    let completions_history: Vec<(i64, i64)> = history.iter().map(|(s, _, c)| (*s, *c)).collect();
    let data = ReportData {
        period_start,
        period_end: now,
        spike_plays: spike(&plays_history, span, new_plays, SPIKE_MIN_PLAYS),
        spike_completions: spike(
            &completions_history,
            span,
            new_completions,
            SPIKE_MIN_COMPLETIONS,
        ),
        access: if with_access {
            Some(crate::access::counts(&tx, quiz, period_start, now)?)
        } else {
            None
        },
        changes,
        new_completions,
        total_plays,
        total_completions,
    };
    if span > 0 {
        tx.execute(
            "INSERT INTO report_history(quiz, at, span, plays, completions) VALUES(?1, ?2, ?3, ?4, ?5)",
            params![quiz, now, span, new_plays, new_completions],
        )?;
        tx.execute(
            "DELETE FROM report_history WHERE quiz = ?1 AND at < ?2",
            params![quiz, now - 60 * 86_400],
        )?;
    }
    for text in render(&data) {
        enqueue(&tx, &text, now)?;
    }
    snapshot(&tx, quiz)?;
    meta_set(&tx, &qkey("last_report_at", quiz), &now.to_string())?;
    tx.commit()?;
    Ok(data)
}

fn snapshot(tx: &Transaction<'_>, quiz: &str) -> Result<(), DbError> {
    tx.execute("DELETE FROM report_snapshot WHERE quiz = ?1", [quiz])?;
    tx.execute(
        "INSERT INTO report_snapshot(quiz, track_id, count) SELECT quiz, track_id, count FROM plays WHERE quiz = ?1",
        [quiz],
    )?;
    let completions = meta_i64(tx, &qkey("completions", quiz))?;
    meta_set(
        tx,
        &qkey("completions_snapshot", quiz),
        &completions.to_string(),
    )?;
    Ok(())
}

fn enqueue(conn: &Connection, text: &str, now: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO outbox(text, created_at) VALUES(?1, ?2)",
        params![text, now],
    )?;
    Ok(())
}

pub fn enqueue_messages(conn: &mut Connection, texts: &[String], now: i64) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    for t in texts {
        enqueue(&tx, t, now)?;
    }
    tx.commit()?;
    Ok(())
}

pub fn outbox_next(conn: &Connection) -> Result<Option<OutboxItem>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id, text, attempts FROM outbox ORDER BY id LIMIT 1",
            [],
            |r| {
                Ok(OutboxItem {
                    id: r.get(0)?,
                    text: r.get(1)?,
                    attempts: r.get(2)?,
                })
            },
        )
        .optional()?)
}

pub fn outbox_done(conn: &Connection, id: i64) -> Result<(), DbError> {
    conn.execute("DELETE FROM outbox WHERE id = ?1", [id])?;
    Ok(())
}

pub fn outbox_failed(conn: &Connection, id: i64) -> Result<(), DbError> {
    conn.execute(
        "UPDATE outbox SET attempts = attempts + 1 WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

pub fn backup_to(conn: &Connection, path: &Path) -> Result<(), DbError> {
    conn.execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Track;

    const Q: &str = "quiz-a";
    const R: &str = "quiz-b";

    fn manifest(ids: &[&str]) -> Manifest {
        Manifest::new(
            ids.iter()
                .map(|id| Track {
                    id: (*id).into(),
                    composer: "C".into(),
                    work: format!("W{id}"),
                    part: None,
                    section: None,
                    duration: 10.0,
                    gain: 0.0,
                })
                .collect(),
        )
    }

    fn play(id: &str, quiz: &str, track: &str) -> Event {
        Event {
            id: id.into(),
            kind: EventKind::Play {
                quiz: quiz.into(),
                track: track.into(),
            },
        }
    }

    fn complete(id: &str, quiz: &str) -> Event {
        Event {
            id: id.into(),
            kind: EventKind::Complete { quiz: quiz.into() },
        }
    }

    fn with_conn<R>(f: impl FnOnce(&mut Connection) -> R) -> R {
        let db = Db::open_in_memory().expect("in-memory db");
        let mut conn = db.conn.lock().expect("unpoisoned");
        f(&mut conn)
    }

    fn count(c: &Connection, quiz: &str, track: &str) -> Option<i64> {
        c.query_row(
            "SELECT count FROM plays WHERE quiz = ?1 AND track_id = ?2",
            params![quiz, track],
            |r| r.get(0),
        )
        .optional()
        .expect("query")
    }

    #[test]
    fn events_are_counted_once() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a", "b"]), 0).expect("apply");
            let batch = [play("e1", Q, "a"), play("e2", Q, "a"), complete("e3", Q)];
            assert_eq!(record_events(c, &batch, 1).expect("record"), 3);
            assert_eq!(record_events(c, &batch, 2).expect("record"), 0);
            assert_eq!(count(c, Q, "a"), Some(2));
            assert_eq!(meta_i64(c, &qkey("completions", Q)).expect("meta"), 1);
        });
    }

    #[test]
    fn same_event_id_twice_in_one_batch_counts_once() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            let batch = [play("e1", Q, "a"), play("e1", Q, "a")];
            assert_eq!(record_events(c, &batch, 1).expect("record"), 1);
            assert_eq!(count(c, Q, "a"), Some(1));
        });
    }

    #[test]
    fn quizzes_do_not_share_counts_even_for_the_same_audio() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a", "shared"]), 0).expect("apply");
            apply_set(c, R, &manifest(&["shared", "z"]), 0).expect("apply");
            record_events(
                c,
                &[
                    play("e1", Q, "shared"),
                    play("e2", R, "shared"),
                    play("e3", R, "shared"),
                    complete("e4", R),
                ],
                1,
            )
            .expect("record");
            assert_eq!(count(c, Q, "shared"), Some(1));
            assert_eq!(count(c, R, "shared"), Some(2));
            assert_eq!(meta_i64(c, &qkey("completions", Q)).expect("meta"), 0);
            assert_eq!(meta_i64(c, &qkey("completions", R)).expect("meta"), 1);
        });
    }

    #[test]
    fn plays_of_unknown_tracks_or_quizzes_change_nothing() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            record_events(c, &[play("e1", Q, "nope"), play("e2", "ghost", "a")], 1)
                .expect("record");
            assert_eq!(count(c, Q, "a"), Some(0));
            assert_eq!(count(c, "ghost", "a"), None);
        });
    }

    #[test]
    fn report_reflects_only_new_activity() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a", "b"]), 0).expect("apply");
            init_report_clock(c, Q, 0).expect("init");
            record_events(
                c,
                &[play("e1", Q, "a"), play("e2", Q, "a"), play("e3", Q, "b")],
                1,
            )
            .expect("record");
            let r = close_report_period(c, Q, 100, false, |_| vec!["r1".into()]).expect("report");
            assert_eq!(r.period_start, 0);
            assert_eq!(r.changes.len(), 2);
            assert_eq!(r.changes[0].plays, 2);
            assert_eq!(r.total_plays, 3);
            record_events(c, &[play("e4", Q, "b")], 101).expect("record");
            let r = close_report_period(c, Q, 200, false, |_| vec!["r2".into()]).expect("report");
            assert_eq!(r.period_start, 100);
            assert_eq!(
                r.changes,
                vec![TrackDelta {
                    title: "C - Wb".into(),
                    plays: 1
                }]
            );
            assert_eq!(r.new_completions, 0);
            let r = close_report_period(c, Q, 300, false, |_| Vec::new()).expect("report");
            assert!(r.changes.is_empty());
            let first = outbox_next(c).expect("outbox").expect("item");
            assert_eq!(first.text, "r1");
        });
    }

    #[test]
    fn reports_of_one_quiz_ignore_the_other() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            apply_set(c, R, &manifest(&["b"]), 0).expect("apply");
            init_report_clock(c, Q, 0).expect("init");
            init_report_clock(c, R, 50).expect("init");
            record_events(c, &[play("e1", R, "b"), complete("e2", R)], 60).expect("record");
            let q = close_report_period(c, Q, 100, false, |_| Vec::new()).expect("report");
            assert!(q.changes.is_empty());
            assert_eq!((q.total_plays, q.total_completions), (0, 0));
            let r = close_report_period(c, R, 100, false, |_| Vec::new()).expect("report");
            assert_eq!(r.period_start, 50);
            assert_eq!((r.total_plays, r.new_completions), (1, 1));
            assert_eq!(last_report_at(c, Q).expect("clock"), Some(100));
            assert_eq!(last_report_at(c, "never").expect("clock"), None);
        });
    }

    #[test]
    fn report_clock_is_not_reset_by_a_second_init() {
        with_conn(|c| {
            init_report_clock(c, Q, 10).expect("init");
            init_report_clock(c, Q, 999).expect("init");
            assert_eq!(last_report_at(c, Q).expect("clock"), Some(10));
        });
    }

    #[test]
    fn report_with_a_clock_in_the_future_is_harmless() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            init_report_clock(c, Q, 1000).expect("init");
            record_events(c, &[play("e1", Q, "a")], 5).expect("record");
            let r = close_report_period(c, Q, 500, false, |_| Vec::new()).expect("report");
            assert_eq!(r.changes.len(), 1);
            let history: i64 = c
                .query_row("SELECT COUNT(*) FROM report_history", [], |r| r.get(0))
                .expect("count");
            assert_eq!(history, 0);
        });
    }

    #[test]
    fn removed_tracks_are_archived_and_still_reported() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a", "b"]), 0).expect("apply");
            init_report_clock(c, Q, 0).expect("init");
            record_events(c, &[play("e1", Q, "a"), play("e2", Q, "b")], 1).expect("record");
            apply_set(c, Q, &manifest(&["b", "c"]), 5).expect("apply");
            let archived: i64 = c
                .query_row(
                    "SELECT count FROM archived_plays WHERE quiz = ?1 AND track_id='a'",
                    [Q],
                    |r| r.get(0),
                )
                .expect("row");
            assert_eq!(archived, 1);
            record_events(c, &[play("e3", Q, "a")], 6).expect("record");
            let r = close_report_period(c, Q, 10, false, |_| Vec::new()).expect("report");
            assert_eq!(r.total_plays, 1);
            assert_eq!(r.changes.len(), 2);
        });
    }

    #[test]
    fn replacing_one_quiz_set_keeps_the_other_untouched() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            apply_set(c, R, &manifest(&["a", "b"]), 0).expect("apply");
            record_events(c, &[play("e1", R, "a")], 1).expect("record");
            apply_set(c, Q, &manifest(&["x"]), 2).expect("apply");
            assert_eq!(count(c, R, "a"), Some(1));
            assert_eq!(count(c, Q, "a"), None);
            assert_eq!(count(c, Q, "x"), Some(0));
        });
    }

    #[test]
    fn reapplying_the_same_set_keeps_counts_and_renames_titles() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            record_events(c, &[play("e1", Q, "a")], 1).expect("record");
            apply_set(c, Q, &manifest(&["a"]), 2).expect("apply");
            assert_eq!(count(c, Q, "a"), Some(1));
            let mut renamed = manifest(&["a"]);
            renamed.tracks[0].work = "New".into();
            renamed.version = "other".into();
            apply_set(c, Q, &renamed, 3).expect("apply");
            let title: String = c
                .query_row("SELECT title FROM plays WHERE quiz = ?1", [Q], |r| r.get(0))
                .expect("row");
            assert_eq!((title.as_str(), count(c, Q, "a")), ("C - New", Some(1)));
        });
    }

    #[test]
    fn archiving_twice_into_the_same_version_adds_up() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            record_events(c, &[play("e1", Q, "a")], 1).expect("record");
            apply_set(c, Q, &manifest(&["b"]), 2).expect("apply");
            // the old set comes back and goes away again under the same version name
            apply_set(c, Q, &manifest(&["a"]), 3).expect("apply");
            record_events(c, &[play("e2", Q, "a")], 4).expect("record");
            apply_set(c, Q, &manifest(&["b"]), 5).expect("apply");
            let total: i64 = c
                .query_row(
                    "SELECT SUM(count) FROM archived_plays WHERE quiz = ?1 AND track_id = 'a'",
                    [Q],
                    |r| r.get(0),
                )
                .expect("row");
            assert_eq!(total, 2);
        });
    }

    #[test]
    fn outbox_is_fifo() {
        with_conn(|c| {
            enqueue_messages(c, &["one".into(), "two".into()], 0).expect("enqueue");
            let first = outbox_next(c).expect("next").expect("item");
            outbox_failed(c, first.id).expect("fail");
            let again = outbox_next(c).expect("next").expect("item");
            assert_eq!((again.text.as_str(), again.attempts), ("one", 1));
            outbox_done(c, again.id).expect("done");
            assert_eq!(outbox_next(c).expect("next").expect("item").text, "two");
            outbox_done(c, 999).expect("unknown id is fine");
        });
    }

    #[test]
    fn spike_needs_history_and_volume() {
        let day = 86_400;
        let quiet = vec![(day, 20), (day, 30), (day, 25)];
        assert_eq!(spike(&quiet[..2], day, 500, 50), None);
        assert_eq!(spike(&quiet, day, 100, 50), None);
        assert_eq!(spike(&quiet, day, 40, 50), None);
        assert_eq!(spike(&quiet, day, 500, 50), Some(20));
        assert_eq!(spike(&[(day, 0), (day, 0), (day, 0)], day, 60, 50), Some(0));
        assert_eq!(spike(&quiet, 0, 500, 50), None);
        assert_eq!(spike(&quiet, -5, 500, 50), None);
        assert_eq!(spike(&[(0, 5), (0, 5), (0, 5)], day, 500, 50), None);
        assert_eq!(
            spike(&quiet, day, i64::MAX, 50),
            i64::try_from(i128::from(i64::MAX) * 3 / 75).ok()
        );
    }

    #[test]
    fn spike_compares_rates_not_totals() {
        let day = 86_400;
        let weekly = vec![(7 * day, 700), (7 * day, 700), (7 * day, 700)];
        assert_eq!(spike(&weekly, day, 400, 50), None);
        assert_eq!(spike(&weekly, day, 600, 50), Some(6));
    }

    const OLD_SCHEMA: &str = "
        CREATE TABLE analysis(source_hash TEXT PRIMARY KEY, audio_id TEXT NOT NULL, duration REAL NOT NULL,
            loudness REAL, true_peak REAL, analyzed_at INTEGER NOT NULL);
        CREATE TABLE plays(track_id TEXT PRIMARY KEY, title TEXT NOT NULL, ord INTEGER NOT NULL, count INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE archived_plays(set_version TEXT NOT NULL, track_id TEXT NOT NULL, title TEXT NOT NULL,
            count INTEGER NOT NULL, archived_at INTEGER NOT NULL, PRIMARY KEY(set_version, track_id));
        CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE seen_events(id TEXT PRIMARY KEY, at INTEGER NOT NULL);
        CREATE TABLE report_snapshot(track_id TEXT PRIMARY KEY, count INTEGER NOT NULL);
        CREATE TABLE report_history(at INTEGER NOT NULL, span INTEGER NOT NULL, plays INTEGER NOT NULL, completions INTEGER NOT NULL);
        CREATE TABLE outbox(id INTEGER PRIMARY KEY AUTOINCREMENT, text TEXT NOT NULL, created_at INTEGER NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0);
        INSERT INTO plays VALUES('a', 'Вебер - A', 0, 7), ('b', 'Шуберт - B', 1, 3);
        INSERT INTO archived_plays VALUES('v0', 'old', 'Old', 2, 100);
        INSERT INTO meta VALUES('current_set', 'v1'), ('completions', '5'), ('completions_snapshot', '4'),
            ('last_report_at', '1000'), ('problems_fingerprint', 'fp'), ('unrelated', 'x');
        INSERT INTO seen_events VALUES('e-old', 900);
        INSERT INTO report_snapshot VALUES('a', 6), ('b', 3);
        INSERT INTO report_history VALUES(900, 86400, 12, 1);
        INSERT INTO outbox(text, created_at) VALUES('pending', 950);
    ";

    fn old_db(sql: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("stats.sqlite");
        let c = Connection::open(&path).expect("open");
        c.execute_batch(sql).expect("old schema");
        (dir, path)
    }

    #[test]
    fn old_database_moves_into_the_legacy_quiz() {
        let (_dir, path) = old_db(OLD_SCHEMA);
        let db = Db::open(&path).expect("migrated");
        let mut c = db.conn.lock().expect("lock");
        let c = &mut *c;
        assert_eq!(count(c, LEGACY_CODE, "a"), Some(7));
        assert_eq!(count(c, LEGACY_CODE, "b"), Some(3));
        assert_eq!(
            meta_get(c, &qkey("current_set", LEGACY_CODE))
                .expect("meta")
                .as_deref(),
            Some("v1")
        );
        assert_eq!(
            meta_i64(c, &qkey("completions", LEGACY_CODE)).expect("meta"),
            5
        );
        assert_eq!(last_report_at(c, LEGACY_CODE).expect("clock"), Some(1000));
        assert_eq!(meta_get(c, "completions").expect("meta"), None);
        assert_eq!(
            meta_get(c, "unrelated").expect("meta").as_deref(),
            Some("x")
        );
        assert_eq!(
            outbox_next(c).expect("outbox").expect("item").text,
            "pending"
        );
        // events seen before the move are still deduplicated
        let applied = record_events(
            c,
            &[
                play("e-old", LEGACY_CODE, "a"),
                play("e-new", LEGACY_CODE, "a"),
            ],
            1001,
        )
        .expect("record");
        assert_eq!(applied, 1);
        let r = close_report_period(c, LEGACY_CODE, 1000 + 86_400, false, |_| Vec::new())
            .expect("report");
        assert_eq!(r.period_start, 1000);
        assert_eq!(
            r.changes,
            vec![TrackDelta {
                title: "Вебер - A".into(),
                plays: 2
            }]
        );
        assert_eq!(r.new_completions, 1);
        let archived: i64 = c
            .query_row(
                "SELECT count FROM archived_plays WHERE quiz = ?1",
                [LEGACY_CODE],
                |r| r.get(0),
            )
            .expect("row");
        assert_eq!(archived, 2);
        let history: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM report_history WHERE quiz = ?1",
                [LEGACY_CODE],
                |r| r.get(0),
            )
            .expect("row");
        assert_eq!(history, 2);
    }

    #[test]
    fn migration_runs_once_and_reopening_is_stable() {
        let (_dir, path) = old_db(OLD_SCHEMA);
        drop(Db::open(&path).expect("first"));
        let db = Db::open(&path).expect("second");
        let c = db.conn.lock().expect("lock");
        assert_eq!(count(&c, LEGACY_CODE, "a"), Some(7));
        let v: i64 = c
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .expect("version");
        assert_eq!(v, SCHEMA_VERSION);
        let leftovers: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE '%_v1'",
                [],
                |r| r.get(0),
            )
            .expect("row");
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn very_old_database_without_report_tables_migrates() {
        let (_dir, path) = old_db(
            "CREATE TABLE plays(track_id TEXT PRIMARY KEY, title TEXT NOT NULL, ord INTEGER NOT NULL, count INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             INSERT INTO plays VALUES('a', 'A', 0, 4);",
        );
        let db = Db::open(&path).expect("migrated");
        let mut c = db.conn.lock().expect("lock");
        assert_eq!(count(&c, LEGACY_CODE, "a"), Some(4));
        init_report_clock(&mut c, LEGACY_CODE, 0).expect("report tables exist now");
    }

    #[test]
    fn empty_old_database_migrates() {
        let (_dir, path) = old_db(
            "CREATE TABLE plays(track_id TEXT PRIMARY KEY, title TEXT NOT NULL, ord INTEGER NOT NULL, count INTEGER NOT NULL DEFAULT 0);",
        );
        let db = Db::open(&path).expect("migrated");
        let c = db.conn.lock().expect("lock");
        assert!(has_column(&c, "plays", "quiz").expect("columns"));
    }

    #[test]
    fn fresh_database_gets_the_new_schema() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("new.sqlite");
        let db = Db::open(&path).expect("open");
        let c = db.conn.lock().expect("lock");
        assert!(has_column(&c, "plays", "quiz").expect("columns"));
        assert!(has_column(&c, "report_history", "quiz").expect("columns"));
        assert!(!has_table(&c, "plays_v1").expect("tables"));
    }

    #[test]
    fn backup_is_a_readable_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("s.sqlite")).expect("open");
        let target = dir.path().join("backup.sqlite");
        {
            let mut c = db.conn.lock().expect("lock");
            apply_set(&mut c, Q, &manifest(&["a"]), 0).expect("apply");
            record_events(&mut c, &[play("e1", Q, "a")], 1).expect("record");
            backup_to(&c, &target).expect("backup");
        }
        let copy = Db::open(&target).expect("open backup");
        let c = copy.conn.lock().expect("lock");
        assert_eq!(count(&c, Q, "a"), Some(1));
    }

    #[test]
    fn prune_seen_forgets_only_old_events() {
        with_conn(|c| {
            apply_set(c, Q, &manifest(&["a"]), 0).expect("apply");
            record_events(c, &[play("old", Q, "a")], 10).expect("record");
            record_events(c, &[play("new", Q, "a")], 100).expect("record");
            assert_eq!(prune_seen(c, 50).expect("prune"), 1);
            assert_eq!(
                record_events(c, &[play("new", Q, "a")], 101).expect("record"),
                0
            );
            assert_eq!(
                record_events(c, &[play("old", Q, "a")], 101).expect("record"),
                1
            );
        });
    }

    #[test]
    fn analysis_cache_round_trips() {
        with_conn(|c| {
            let a = CachedAnalysis {
                audio_id: "x".into(),
                duration: 12.5,
                loudness: Loudness {
                    integrated_lufs: None,
                    true_peak_dbtp: Some(-1.0),
                },
            };
            assert_eq!(analysis_get(c, "h").expect("get"), None);
            analysis_put(c, "h", &a, 0).expect("put");
            analysis_put(c, "h", &a, 1).expect("put again");
            assert_eq!(analysis_get(c, "h").expect("get"), Some(a));
        });
    }
}
