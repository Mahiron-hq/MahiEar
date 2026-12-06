use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::db::DbError;

pub const SESSION_TTL: i64 = 90 * 86_400;
pub const LOGIN_TTL: i64 = 300;
pub const MAX_SESSIONS: usize = 3;
const SEEN_STEP: i64 = 3600;
const EVENTS_KEPT: i64 = 400 * 86_400;

pub const SESSION_COOKIE: &str = "__Host-mahiear_session";
pub const LOGIN_COOKIE: &str = "__Host-mahiear_login";

pub fn random_token(bytes: usize) -> Result<String, getrandom::Error> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf)?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

// no 0/O, 1/I: the code is typed by hand when the bot link does not start the chat
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
pub const LOGIN_CODE_LEN: usize = 8;

pub fn login_code() -> Result<String, getrandom::Error> {
    let mut buf = [0u8; LOGIN_CODE_LEN];
    getrandom::fill(&mut buf)?;
    Ok(buf
        .iter()
        .map(|b| CODE_ALPHABET[usize::from(b & 31)] as char)
        .collect())
}

// accepts the code as typed: any case, spaces and dashes
pub fn normalize_code(s: &str) -> Option<String> {
    let code: String = s
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '\u{2013}'))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == LOGIN_CODE_LEN && code.bytes().all(|b| CODE_ALPHABET.contains(&b)))
        .then_some(code)
}

pub fn show_code(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

pub fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub fn is_token(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

// 8 hex digits, short enough for Telegram button data
pub fn quiz_tag(code: &str) -> String {
    hex::encode(&Sha256::digest(code.as_bytes())[..4])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TgUser {
    pub id: i64,
    pub first_name: String,
    pub last_name: Option<String>,
    pub username: Option<String>,
}

impl TgUser {
    pub fn name(&self) -> String {
        match &self.last_name {
            Some(l) if !l.is_empty() => format!("{} {l}", self.first_name),
            _ => self.first_name.clone(),
        }
    }
}

fn clip(s: &str, max: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

pub fn clean_username(s: &str) -> Option<String> {
    let u = s.trim().trim_start_matches('@');
    (u.len() >= 4 && u.len() <= 32 && u.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
        .then(|| u.to_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Pending,
    Granted,
    Denied,
}

impl State {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "pending" => Some(Self::Pending),
            "granted" => Some(Self::Granted),
            "denied" => Some(Self::Denied),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Granted => "granted",
            Self::Denied => "denied",
        }
    }
}

fn user_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TgUser> {
    Ok(TgUser {
        id: r.get(0)?,
        first_name: r.get(1)?,
        last_name: r.get(2)?,
        username: r.get(3)?,
    })
}

fn event(conn: &Connection, quiz: &str, kind: &str, now: i64) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO access_events(at, quiz, kind) VALUES(?1, ?2, ?3)",
        params![now, quiz, kind],
    )?;
    Ok(())
}

// Stores the latest name and username; returns quizzes granted in advance to this username.
pub fn upsert_user(conn: &mut Connection, u: &TgUser, now: i64) -> Result<Vec<String>, DbError> {
    let first = clip(&u.first_name, 64);
    let first = if first.is_empty() {
        "Без имени".to_owned()
    } else {
        first
    };
    let last = u
        .last_name
        .as_deref()
        .map(|l| clip(l, 64))
        .filter(|l| !l.is_empty());
    let username = u.username.as_deref().and_then(clean_username);
    let tx = conn.transaction()?;
    tx.execute(
        "INSERT INTO tg_users(id, first_name, last_name, username, created_at, seen_at) VALUES(?1, ?2, ?3, ?4, ?5, ?5)
         ON CONFLICT(id) DO UPDATE SET first_name = excluded.first_name, last_name = excluded.last_name,
         username = excluded.username, seen_at = excluded.seen_at",
        params![u.id, first, last, username, now],
    )?;
    let mut granted = Vec::new();
    if let Some(name) = &username {
        let quizzes: Vec<String> = {
            let mut st = tx.prepare("SELECT quiz FROM pending_grants WHERE username = ?1")?;
            st.query_map([name], |r| r.get(0))?
                .collect::<Result<_, _>>()?
        };
        for q in quizzes {
            if set_state(&tx, u.id, &q, State::Granted, now)? != Some(State::Granted) {
                granted.push(q);
            }
        }
        tx.execute("DELETE FROM pending_grants WHERE username = ?1", [name])?;
    }
    tx.commit()?;
    Ok(granted)
}

pub fn user(conn: &Connection, id: i64) -> Result<Option<TgUser>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id, first_name, last_name, username FROM tg_users WHERE id = ?1",
            [id],
            user_row,
        )
        .optional()?)
}

pub fn user_by_username(conn: &Connection, name: &str) -> Result<Option<TgUser>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id, first_name, last_name, username FROM tg_users WHERE username = ?1 COLLATE NOCASE",
            [name],
            user_row,
        )
        .optional()?)
}

fn state_of(conn: &Connection, user: i64, quiz: &str) -> Result<Option<State>, DbError> {
    let s: Option<String> = conn
        .query_row(
            "SELECT state FROM access WHERE user_id = ?1 AND quiz = ?2",
            params![user, quiz],
            |r| r.get(0),
        )
        .optional()?;
    Ok(s.as_deref().and_then(State::parse))
}

// returns the previous state
fn set_state(
    conn: &Connection,
    user: i64,
    quiz: &str,
    state: State,
    now: i64,
) -> Result<Option<State>, DbError> {
    let prev = state_of(conn, user, quiz)?;
    if prev != Some(state) {
        conn.execute(
            "INSERT INTO access(user_id, quiz, state, updated_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(user_id, quiz) DO UPDATE SET state = excluded.state, updated_at = excluded.updated_at",
            params![user, quiz, state.as_str(), now],
        )?;
        if state == State::Granted {
            event(conn, quiz, "grant", now)?;
        }
    }
    Ok(prev)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Created(i64),
    Pending,
    Granted,
    Denied,
}

pub fn request(conn: &mut Connection, user: i64, quiz: &str, now: i64) -> Result<Request, DbError> {
    let tx = conn.transaction()?;
    let out = match state_of(&tx, user, quiz)? {
        Some(State::Pending) => Request::Pending,
        Some(State::Granted) => Request::Granted,
        Some(State::Denied) => Request::Denied,
        None => {
            set_state(&tx, user, quiz, State::Pending, now)?;
            let id = tx.query_row(
                "SELECT id FROM access WHERE user_id = ?1 AND quiz = ?2",
                params![user, quiz],
                |r| r.get(0),
            )?;
            event(&tx, quiz, "request", now)?;
            Request::Created(id)
        }
    };
    tx.commit()?;
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessRow {
    pub id: i64,
    pub user: TgUser,
    pub quiz: String,
    pub state: State,
    pub updated_at: i64,
}

fn access_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<AccessRow> {
    let state: String = r.get(2)?;
    Ok(AccessRow {
        id: r.get(0)?,
        quiz: r.get(1)?,
        state: State::parse(&state).unwrap_or(State::Denied),
        updated_at: r.get(3)?,
        user: TgUser {
            id: r.get(4)?,
            first_name: r.get(5)?,
            last_name: r.get(6)?,
            username: r.get(7)?,
        },
    })
}

const ACCESS_SELECT: &str =
    "SELECT a.id, a.quiz, a.state, a.updated_at, u.id, u.first_name, u.last_name, u.username
     FROM access a JOIN tg_users u ON u.id = a.user_id";

pub fn access_by_id(conn: &Connection, id: i64) -> Result<Option<AccessRow>, DbError> {
    Ok(conn
        .query_row(
            &format!("{ACCESS_SELECT} WHERE a.id = ?1"),
            [id],
            access_row,
        )
        .optional()?)
}

// Admin decision on a pending request; None when it was already decided or is gone.
pub fn decide(
    conn: &mut Connection,
    id: i64,
    grant: bool,
    now: i64,
) -> Result<Option<AccessRow>, DbError> {
    let tx = conn.transaction()?;
    let Some(row) = access_by_id(&tx, id)? else {
        return Ok(None);
    };
    if row.state != State::Pending {
        return Ok(None);
    }
    let state = if grant { State::Granted } else { State::Denied };
    set_state(&tx, row.user.id, &row.quiz, state, now)?;
    tx.commit()?;
    Ok(Some(AccessRow {
        state,
        updated_at: now,
        ..row
    }))
}

// returns the previous state
pub fn grant(
    conn: &mut Connection,
    user: i64,
    quiz: &str,
    now: i64,
) -> Result<Option<State>, DbError> {
    let tx = conn.transaction()?;
    let prev = set_state(&tx, user, quiz, State::Granted, now)?;
    tx.commit()?;
    Ok(prev)
}

pub fn revoke(conn: &Connection, user: i64, quiz: &str) -> Result<Option<State>, DbError> {
    let prev = state_of(conn, user, quiz)?;
    conn.execute(
        "DELETE FROM access WHERE user_id = ?1 AND quiz = ?2",
        params![user, quiz],
    )?;
    Ok(prev)
}

// true when the grant is new
pub fn grant_username(
    conn: &Connection,
    name: &str,
    quiz: &str,
    now: i64,
) -> Result<bool, DbError> {
    Ok(conn.execute(
        "INSERT OR IGNORE INTO pending_grants(username, quiz, created_at) VALUES(?1, ?2, ?3)",
        params![name, quiz, now],
    )? > 0)
}

pub fn drop_username_grant(conn: &Connection, name: &str, quiz: &str) -> Result<bool, DbError> {
    Ok(conn.execute(
        "DELETE FROM pending_grants WHERE username = ?1 AND quiz = ?2",
        params![name, quiz],
    )? > 0)
}

pub fn username_grants(conn: &Connection) -> Result<Vec<(String, String)>, DbError> {
    let mut st = conn.prepare("SELECT username, quiz FROM pending_grants ORDER BY created_at")?;
    let rows = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn states(conn: &Connection, user: i64) -> Result<HashMap<String, State>, DbError> {
    let mut st = conn.prepare("SELECT quiz, state FROM access WHERE user_id = ?1")?;
    let rows = st.query_map([user], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = HashMap::new();
    for row in rows {
        let (q, s) = row?;
        if let Some(s) = State::parse(&s) {
            out.insert(q, s);
        }
    }
    Ok(out)
}

pub fn has_access(conn: &Connection, user: i64, quizzes: &[String]) -> Result<bool, DbError> {
    for q in quizzes {
        if state_of(conn, user, q)? == Some(State::Granted) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub fn list(
    conn: &Connection,
    state: State,
    limit: i64,
    offset: i64,
) -> Result<(Vec<AccessRow>, i64), DbError> {
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM access a JOIN tg_users u ON u.id = a.user_id WHERE a.state = ?1",
        [state.as_str()],
        |r| r.get(0),
    )?;
    let mut st = conn.prepare(&format!(
        "{ACCESS_SELECT} WHERE a.state = ?1 ORDER BY a.updated_at DESC, a.id DESC LIMIT ?2 OFFSET ?3"
    ))?;
    let rows = st
        .query_map(params![state.as_str(), limit, offset], access_row)?
        .collect::<Result<_, _>>()?;
    Ok((rows, total))
}

pub fn user_access(conn: &Connection, user: i64) -> Result<Vec<AccessRow>, DbError> {
    let mut st = conn.prepare(&format!(
        "{ACCESS_SELECT} WHERE a.user_id = ?1 ORDER BY a.id"
    ))?;
    let rows = st
        .query_map([user], access_row)?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn forget(conn: &mut Connection, user: i64) -> Result<(), DbError> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM access WHERE user_id = ?1", [user])?;
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user])?;
    tx.execute("DELETE FROM logins WHERE user_id = ?1", [user])?;
    tx.execute("DELETE FROM tg_users WHERE id = ?1", [user])?;
    tx.commit()?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub id: i64,
    pub device: String,
    pub quiz: Option<String>,
    pub created_at: i64,
}

pub fn create_login(
    conn: &Connection,
    code: &str,
    secret: &str,
    device: &str,
    quiz: Option<&str>,
    now: i64,
) -> Result<(), DbError> {
    conn.execute(
        "INSERT INTO logins(code_hash, secret_hash, device, quiz, created_at, state) VALUES(?1, ?2, ?3, ?4, ?5, 'new')",
        params![hash(code), hash(secret), device, quiz, now],
    )?;
    Ok(())
}

// The bot got the code: binds it to this Telegram account. None for unknown, used or expired codes.
pub fn open_login(
    conn: &Connection,
    code: &str,
    user: i64,
    now: i64,
) -> Result<Option<Login>, DbError> {
    let row: Option<(Login, Option<i64>)> = conn
        .query_row(
            "SELECT id, device, quiz, created_at, user_id FROM logins
             WHERE code_hash = ?1 AND state IN ('new', 'opened') AND created_at > ?2",
            params![hash(code), now - LOGIN_TTL],
            |r| {
                Ok((
                    Login {
                        id: r.get(0)?,
                        device: r.get(1)?,
                        quiz: r.get(2)?,
                        created_at: r.get(3)?,
                    },
                    r.get(4)?,
                ))
            },
        )
        .optional()?;
    let Some((login, owner)) = row else {
        return Ok(None);
    };
    if owner.is_some_and(|o| o != user) {
        return Ok(None);
    }
    conn.execute(
        "UPDATE logins SET state = 'opened', user_id = ?2 WHERE id = ?1",
        params![login.id, user],
    )?;
    Ok(Some(login))
}

// Confirms or cancels a login the bot showed to this account; None when it is no longer valid.
pub fn decide_login(
    conn: &Connection,
    id: i64,
    user: i64,
    confirm: bool,
    now: i64,
) -> Result<Option<Login>, DbError> {
    let login = conn
        .query_row(
            "SELECT id, device, quiz, created_at FROM logins
             WHERE id = ?1 AND user_id = ?2 AND state = 'opened' AND created_at > ?3",
            params![id, user, now - LOGIN_TTL],
            |r| {
                Ok(Login {
                    id: r.get(0)?,
                    device: r.get(1)?,
                    quiz: r.get(2)?,
                    created_at: r.get(3)?,
                })
            },
        )
        .optional()?;
    if login.is_some() {
        conn.execute(
            "UPDATE logins SET state = ?2 WHERE id = ?1",
            params![id, if confirm { "confirmed" } else { "cancelled" }],
        )?;
    }
    Ok(login)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Poll {
    Waiting,
    Cancelled,
    Expired,
    Confirmed { user: i64, session_id: i64 },
}

// The browser that started the login asks; a confirmed login turns into a session once.
pub fn poll_login(
    conn: &mut Connection,
    secret: &str,
    session: &str,
    now: i64,
) -> Result<Poll, DbError> {
    let tx = conn.transaction()?;
    let row: Option<(i64, String, i64, Option<i64>, String)> = tx
        .query_row(
            "SELECT id, state, created_at, user_id, device FROM logins WHERE secret_hash = ?1",
            [hash(secret)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((id, state, created, user, device)) = row else {
        return Ok(Poll::Expired);
    };
    let out = match (state.as_str(), user) {
        ("confirmed", Some(user)) if created > now - LOGIN_TTL * 2 => {
            tx.execute("UPDATE logins SET state = 'used' WHERE id = ?1", [id])?;
            let session_id = create_session(&tx, user, session, &device, now)?;
            event(&tx, "", "login", now)?;
            Poll::Confirmed { user, session_id }
        }
        ("cancelled", _) => Poll::Cancelled,
        ("new" | "opened", _) if created > now - LOGIN_TTL => Poll::Waiting,
        _ => Poll::Expired,
    };
    tx.commit()?;
    Ok(out)
}

fn create_session(
    conn: &Connection,
    user: i64,
    token: &str,
    device: &str,
    now: i64,
) -> Result<i64, DbError> {
    conn.execute(
        "INSERT INTO sessions(token_hash, user_id, device, created_at, seen_at) VALUES(?1, ?2, ?3, ?4, ?4)",
        params![hash(token), user, device, now],
    )?;
    let id = conn.last_insert_rowid();
    // the oldest devices go first
    conn.execute(
        "DELETE FROM sessions WHERE user_id = ?1 AND id NOT IN
         (SELECT id FROM sessions WHERE user_id = ?1 ORDER BY seen_at DESC, id DESC LIMIT ?2)",
        params![user, MAX_SESSIONS as i64],
    )?;
    Ok(id)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: i64,
    pub user: i64,
    pub device: String,
    pub created_at: i64,
    pub seen_at: i64,
}

// A live session for this cookie; refreshes its last visit at most once an hour.
pub fn session(conn: &Connection, token: &str, now: i64) -> Result<Option<Session>, DbError> {
    let s = conn
        .query_row(
            "SELECT id, user_id, device, created_at, seen_at FROM sessions WHERE token_hash = ?1 AND seen_at > ?2",
            params![hash(token), now - SESSION_TTL],
            |r| {
                Ok(Session {
                    id: r.get(0)?,
                    user: r.get(1)?,
                    device: r.get(2)?,
                    created_at: r.get(3)?,
                    seen_at: r.get(4)?,
                })
            },
        )
        .optional()?;
    if let Some(s) = &s
        && now - s.seen_at > SEEN_STEP
    {
        conn.execute(
            "UPDATE sessions SET seen_at = ?2 WHERE id = ?1",
            params![s.id, now],
        )?;
    }
    Ok(s)
}

pub fn sessions(conn: &Connection, user: i64, now: i64) -> Result<Vec<Session>, DbError> {
    let mut st = conn.prepare(
        "SELECT id, user_id, device, created_at, seen_at FROM sessions WHERE user_id = ?1 AND seen_at > ?2 ORDER BY seen_at DESC, id DESC",
    )?;
    let rows = st
        .query_map(params![user, now - SESSION_TTL], |r| {
            Ok(Session {
                id: r.get(0)?,
                user: r.get(1)?,
                device: r.get(2)?,
                created_at: r.get(3)?,
                seen_at: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

pub fn end_session(conn: &Connection, user: i64, id: i64) -> Result<bool, DbError> {
    Ok(conn.execute(
        "DELETE FROM sessions WHERE id = ?1 AND user_id = ?2",
        params![id, user],
    )? > 0)
}

pub fn end_sessions(conn: &Connection, user: i64) -> Result<usize, DbError> {
    Ok(conn.execute("DELETE FROM sessions WHERE user_id = ?1", [user])?)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub requests: i64,
    pub grants: i64,
    pub logins: i64,
}

pub fn counts(conn: &Connection, quiz: &str, from: i64, to: i64) -> Result<Counts, DbError> {
    let mut st = conn.prepare(
        "SELECT kind, COUNT(*) FROM access_events WHERE at >= ?1 AND at < ?2 AND quiz IN (?3, '') GROUP BY kind",
    )?;
    let mut c = Counts::default();
    for row in st.query_map(params![from, to, quiz], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })? {
        let (kind, n) = row?;
        match kind.as_str() {
            "request" => c.requests = n,
            "grant" => c.grants = n,
            "login" => c.logins = n,
            _ => {}
        }
    }
    Ok(c)
}

pub fn prune(conn: &Connection, now: i64) -> Result<(), DbError> {
    conn.execute("DELETE FROM logins WHERE created_at < ?1", [now - 86_400])?;
    conn.execute(
        "DELETE FROM sessions WHERE seen_at <= ?1",
        [now - SESSION_TTL],
    )?;
    conn.execute(
        "DELETE FROM access_events WHERE at < ?1",
        [now - EVENTS_KEPT],
    )?;
    Ok(())
}

pub fn device_label(user_agent: &str) -> String {
    let ua = user_agent;
    let has = |s: &str| ua.contains(s);
    let browser = if has("YaBrowser") {
        "Яндекс Браузер"
    } else if has("Edg/") || has("EdgA/") || has("EdgiOS/") {
        "Edge"
    } else if has("OPR/") || has("Opera") {
        "Opera"
    } else if has("SamsungBrowser") {
        "Samsung Internet"
    } else if has("Firefox/") || has("FxiOS/") {
        "Firefox"
    } else if has("CriOS/") || has("Chrome/") {
        "Chrome"
    } else if has("Safari/") {
        "Safari"
    } else {
        "Браузер"
    };
    let system = if has("iPhone") {
        "iPhone"
    } else if has("iPad") {
        "iPad"
    } else if has("Android") {
        "Android"
    } else if has("Windows") {
        "Windows"
    } else if has("Mac OS X") || has("Macintosh") {
        "Mac"
    } else if has("CrOS") {
        "ChromeOS"
    } else if has("Linux") {
        "Linux"
    } else {
        ""
    };
    if system.is_empty() {
        browser.to_owned()
    } else {
        format!("{browser}, {system}")
    }
}

const LEASE: Duration = Duration::from_secs(40);

struct Lease {
    session: i64,
    device: String,
    until: Instant,
}

// One Telegram account plays restricted music on one device at a time.
#[derive(Default)]
pub struct Playback(Mutex<HashMap<i64, Lease>>);

impl Playback {
    // Err carries the device that is playing now
    pub fn claim(&self, user: i64, session: i64, device: &str) -> Result<(), String> {
        let Ok(mut map) = self.0.lock() else {
            return Ok(());
        };
        let now = Instant::now();
        if let Some(l) = map.get(&user)
            && l.session != session
            && l.until > now
        {
            return Err(l.device.clone());
        }
        map.insert(
            user,
            Lease {
                session,
                device: device.to_owned(),
                until: now + LEASE,
            },
        );
        Ok(())
    }

    pub fn release(&self, user: i64, session: i64) {
        if let Ok(mut map) = self.0.lock()
            && map.get(&user).is_some_and(|l| l.session == session)
        {
            map.remove(&user);
        }
    }

    pub fn release_user(&self, user: i64) {
        if let Ok(mut map) = self.0.lock() {
            map.remove(&user);
        }
    }

    pub fn shrink(&self) {
        if let Ok(mut map) = self.0.lock() {
            let now = Instant::now();
            map.retain(|_, l| l.until > now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn with_conn<R>(f: impl FnOnce(&mut Connection) -> R) -> R {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("t.sqlite");
        drop(Db::open(&path).expect("open"));
        let mut c = Connection::open(&path).expect("conn");
        f(&mut c)
    }

    fn anna() -> TgUser {
        TgUser {
            id: 10,
            first_name: "Анна".into(),
            last_name: Some("Петрова".into()),
            username: Some("anna_p".into()),
        }
    }

    #[test]
    fn tokens_are_random_and_well_formed() {
        let a = random_token(32).expect("random");
        let b = random_token(32).expect("random");
        assert_ne!(a, b);
        assert!(is_token(&a, 43));
        assert!(!is_token("short", 43));
        assert!(!is_token(&"a/".repeat(21), 42));
        assert_eq!(quiz_tag("x").len(), 8);
        assert_eq!(hash("x"), hash("x"));
    }

    #[test]
    fn login_codes_can_be_typed() {
        let c = login_code().expect("random");
        assert_eq!(c.len(), LOGIN_CODE_LEN);
        assert_eq!(normalize_code(&c), Some(c.clone()));
        assert_eq!(
            normalize_code(&show_code(&c).to_lowercase()),
            Some(c.clone())
        );
        assert_eq!(normalize_code(" abcd 2345 "), Some("ABCD2345".into()));
        assert_eq!(normalize_code("ABCD–2345"), Some("ABCD2345".into()));
        assert_eq!(normalize_code("ABCD0345"), None);
        assert_eq!(normalize_code("ABCD234"), None);
        assert_eq!(normalize_code("привет"), None);
        assert_eq!(show_code("ABCD2345"), "ABCD-2345");
    }

    #[test]
    fn usernames_are_validated() {
        assert_eq!(clean_username("@Anna_P"), Some("Anna_P".into()));
        assert_eq!(clean_username("abc"), None);
        assert_eq!(clean_username("bad-name"), None);
        assert_eq!(clean_username(&"a".repeat(33)), None);
    }

    #[test]
    fn request_grant_and_revoke() {
        with_conn(|c| {
            upsert_user(c, &anna(), 1).expect("user");
            let Request::Created(id) = request(c, 10, "q", 2).expect("request") else {
                panic!("not created");
            };
            assert_eq!(
                access_by_id(c, id).expect("row").map(|r| r.quiz),
                Some("q".to_owned())
            );
            assert_eq!(request(c, 10, "q", 3).expect("again"), Request::Pending);
            let row = decide(c, id, true, 4).expect("decide").expect("pending");
            assert_eq!(row.state, State::Granted);
            assert_eq!(row.user.username.as_deref(), Some("anna_p"));
            assert_eq!(decide(c, id, false, 5).expect("decide"), None);
            assert!(has_access(c, 10, &["other".into(), "q".into()]).expect("check"));
            assert_eq!(revoke(c, 10, "q").expect("revoke"), Some(State::Granted));
            assert!(!has_access(c, 10, &["q".into()]).expect("check"));
            let Request::Created(id) = request(c, 10, "q", 6).expect("request") else {
                panic!("not created");
            };
            decide(c, id, false, 7).expect("deny");
            assert_eq!(request(c, 10, "q", 8).expect("denied"), Request::Denied);
            assert_eq!(grant(c, 10, "q", 9).expect("grant"), Some(State::Denied));
            let n = counts(c, "q", 0, 100).expect("counts");
            assert_eq!((n.requests, n.grants), (2, 2));
            assert_eq!(
                counts(c, "other", 0, 100).expect("counts"),
                Counts::default()
            );
        });
    }

    #[test]
    fn grants_by_username_wait_for_the_first_visit() {
        with_conn(|c| {
            assert!(grant_username(c, "Anna_P", "q", 1).expect("grant"));
            assert!(!grant_username(c, "anna_p", "q", 2).expect("again"));
            assert_eq!(
                upsert_user(c, &anna(), 3).expect("user"),
                vec!["q".to_owned()]
            );
            assert!(has_access(c, 10, &["q".into()]).expect("check"));
            assert!(username_grants(c).expect("list").is_empty());
            assert!(upsert_user(c, &anna(), 4).expect("user").is_empty());
            assert_eq!(
                user_by_username(c, "ANNA_P").expect("find").map(|u| u.id),
                Some(10)
            );
        });
    }

    #[test]
    fn login_flow_creates_one_session() {
        with_conn(|c| {
            upsert_user(c, &anna(), 1).expect("user");
            create_login(c, "code", "secret", "Chrome, Android", Some("q"), 100).expect("login");
            assert_eq!(
                poll_login(c, "secret", "s1", 101).expect("poll"),
                Poll::Waiting
            );
            assert_eq!(open_login(c, "wrong", 10, 101).expect("open"), None);
            let l = open_login(c, "code", 10, 102)
                .expect("open")
                .expect("found");
            assert_eq!(l.quiz.as_deref(), Some("q"));
            assert_eq!(open_login(c, "code", 11, 102).expect("other user"), None);
            assert_eq!(decide_login(c, l.id, 11, true, 103).expect("decide"), None);
            assert!(
                decide_login(c, l.id, 10, true, 103)
                    .expect("decide")
                    .is_some()
            );
            let Poll::Confirmed { user, session_id } =
                poll_login(c, "secret", "s1", 104).expect("poll")
            else {
                panic!("not confirmed");
            };
            assert_eq!(user, 10);
            assert_eq!(
                poll_login(c, "secret", "s2", 105).expect("poll"),
                Poll::Expired
            );
            let s = session(c, "s1", 106).expect("session").expect("live");
            assert_eq!((s.id, s.user), (session_id, 10));
            assert_eq!(session(c, "s2", 106).expect("session"), None);
            assert_eq!(counts(c, "q", 0, 200).expect("counts").logins, 1);
        });
    }

    #[test]
    fn logins_expire_and_can_be_cancelled() {
        with_conn(|c| {
            create_login(c, "c1", "x1", "d", None, 100).expect("login");
            assert_eq!(
                open_login(c, "c1", 10, 100 + LOGIN_TTL + 1).expect("open"),
                None
            );
            assert_eq!(
                poll_login(c, "x1", "s", 100 + LOGIN_TTL + 1).expect("poll"),
                Poll::Expired
            );
            create_login(c, "c2", "x2", "d", None, 100).expect("login");
            let l = open_login(c, "c2", 10, 101).expect("open").expect("found");
            decide_login(c, l.id, 10, false, 102).expect("cancel");
            assert_eq!(
                poll_login(c, "x2", "s", 103).expect("poll"),
                Poll::Cancelled
            );
            assert_eq!(decide_login(c, l.id, 10, true, 104).expect("late"), None);
            assert_eq!(
                poll_login(c, "unknown", "s", 103).expect("poll"),
                Poll::Expired
            );
        });
    }

    fn login(c: &mut Connection, n: i64, now: i64) -> i64 {
        let (code, secret, token) = (format!("c{n}"), format!("x{n}"), format!("s{n}"));
        create_login(c, &code, &secret, "d", None, now).expect("login");
        let l = open_login(c, &code, 10, now).expect("open").expect("found");
        decide_login(c, l.id, 10, true, now).expect("confirm");
        match poll_login(c, &secret, &token, now).expect("poll") {
            Poll::Confirmed { session_id, .. } => session_id,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn at_most_three_devices_and_logout() {
        with_conn(|c| {
            upsert_user(c, &anna(), 1).expect("user");
            for n in 1..=4 {
                login(c, n, 1000 + n * 10);
            }
            let list = sessions(c, 10, 2000).expect("list");
            assert_eq!(list.len(), MAX_SESSIONS);
            assert_eq!(session(c, "s1", 2000).expect("s1"), None);
            assert!(!end_session(c, 11, list[0].id).expect("foreign"));
            assert!(end_session(c, 10, list[0].id).expect("own"));
            assert_eq!(end_sessions(c, 10).expect("all"), 2);
            assert!(sessions(c, 10, 2000).expect("list").is_empty());
        });
    }

    #[test]
    fn sessions_expire_and_slide() {
        with_conn(|c| {
            upsert_user(c, &anna(), 1).expect("user");
            login(c, 1, 1000);
            assert!(
                session(c, "s1", 1000 + SESSION_TTL - 1)
                    .expect("s")
                    .is_some()
            );
            assert!(
                session(c, "s1", 1000 + 2 * SESSION_TTL - 10)
                    .expect("slid")
                    .is_some()
            );
            assert!(
                session(c, "s1", 1000 + 4 * SESSION_TTL)
                    .expect("old")
                    .is_none()
            );
            prune(c, 1000 + 4 * SESSION_TTL).expect("prune");
            assert!(sessions(c, 10, 0).expect("list").is_empty());
        });
    }

    #[test]
    fn forgetting_removes_everything() {
        with_conn(|c| {
            upsert_user(c, &anna(), 1).expect("user");
            grant(c, 10, "q", 2).expect("grant");
            login(c, 1, 3);
            forget(c, 10).expect("forget");
            assert_eq!(user(c, 10).expect("user"), None);
            assert!(states(c, 10).expect("states").is_empty());
            assert_eq!(session(c, "s1", 4).expect("session"), None);
        });
    }

    #[test]
    fn device_names() {
        assert_eq!(
            device_label(
                "Mozilla/5.0 (Linux; Android 14) AppleWebKit/537.36 Chrome/131.0 Mobile Safari/537.36"
            ),
            "Chrome, Android"
        );
        assert_eq!(
            device_label(
                "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 Version/18.1 Mobile/15E148 Safari/604.1"
            ),
            "Safari, iPhone"
        );
        assert_eq!(
            device_label(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0 YaBrowser/24.12 Safari/537.36"
            ),
            "Яндекс Браузер, Windows"
        );
        assert_eq!(device_label(""), "Браузер");
    }

    #[test]
    fn one_device_plays_at_a_time() {
        let p = Playback::default();
        assert!(p.claim(1, 100, "Телефон").is_ok());
        assert!(p.claim(1, 100, "Телефон").is_ok());
        assert_eq!(p.claim(1, 200, "ПК"), Err("Телефон".to_owned()));
        assert!(p.claim(2, 300, "Другой человек").is_ok());
        p.release(1, 200);
        assert!(p.claim(1, 200, "ПК").is_err());
        p.release(1, 100);
        assert!(p.claim(1, 200, "ПК").is_ok());
        p.release_user(1);
        assert!(p.claim(1, 100, "Телефон").is_ok());
    }
}
