use std::collections::HashMap;

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::access::{self, LOGIN_COOKIE, Poll, SESSION_COOKIE, Session, State as AccessState};
use crate::bot::BotError;
use crate::db::DbError;
use crate::http::{AppState, ClientIp};
use crate::library::unix_now;

const SESSION_LEN: usize = 43;

pub fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.trim())
}

fn set_cookie(name: &str, value: &str, max_age: i64) -> Option<HeaderValue> {
    HeaderValue::from_str(&format!(
        "{name}={value}; Path=/; Max-Age={max_age}; HttpOnly; Secure; SameSite=Lax"
    ))
    .ok()
}

fn clear_cookie(name: &str) -> Option<HeaderValue> {
    set_cookie(name, "", 0)
}

fn with_cookies(
    mut res: Response,
    cookies: impl IntoIterator<Item = Option<HeaderValue>>,
) -> Response {
    for c in cookies.into_iter().flatten() {
        res.headers_mut().append(header::SET_COOKIE, c);
    }
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

fn no_store(res: impl IntoResponse) -> Response {
    with_cookies(res.into_response(), [])
}

// requests from another site are refused; old browsers send neither header
pub fn same_origin(headers: &HeaderMap) -> bool {
    if let Some(site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        return site.eq_ignore_ascii_case("same-origin");
    }
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    origin
        .split_once("://")
        .is_some_and(|(_, rest)| !host.is_empty() && rest.eq_ignore_ascii_case(host))
}

fn db_failed(e: &DbError) -> Response {
    tracing::error!(error = %e, "account database call failed");
    no_store(StatusCode::SERVICE_UNAVAILABLE)
}

pub fn is_admin(st: &AppState, user: i64) -> bool {
    st.admin == Some(user)
}

// the admin opens every closed quiz without a grant
pub async fn allowed(st: &AppState, user: i64, quizzes: Vec<String>) -> Result<bool, DbError> {
    if is_admin(st, user) {
        return Ok(true);
    }
    st.db
        .call(move |c| access::has_access(c, user, &quizzes))
        .await
}

// the live session behind the cookie, if any
pub async fn session(st: &AppState, headers: &HeaderMap) -> Result<Option<Session>, DbError> {
    let Some(token) = cookie(headers, SESSION_COOKIE)
        .filter(|t| access::is_token(t, SESSION_LEN))
        .map(str::to_owned)
    else {
        return Ok(None);
    };
    st.db
        .call(move |c| access::session(c, &token, unix_now()))
        .await
}

#[derive(Serialize)]
struct MeUser {
    name: String,
    username: Option<String>,
}

#[derive(Serialize)]
struct MeSession {
    id: i64,
    device: String,
    seen: i64,
    current: bool,
}

#[derive(Serialize)]
struct Me {
    login: bool,
    user: Option<MeUser>,
    access: HashMap<String, &'static str>,
    sessions: Vec<MeSession>,
}

pub async fn me(State(st): State<AppState>, headers: HeaderMap) -> Response {
    let login = st.bot.as_ref().is_some_and(|b| b.username().is_some());
    let had_cookie = cookie(&headers, SESSION_COOKIE).is_some();
    let s = match session(&st, &headers).await {
        Ok(s) => s,
        Err(e) => return db_failed(&e),
    };
    let Some(s) = s else {
        let me = Me {
            login,
            user: None,
            access: HashMap::new(),
            sessions: Vec::new(),
        };
        let clear = had_cookie.then(|| clear_cookie(SESSION_COOKIE)).flatten();
        return with_cookies(Json(me).into_response(), [clear]);
    };
    let (uid, sid) = (s.user, s.id);
    let data = st
        .db
        .call(move |c| {
            Ok((
                access::user(c, uid)?,
                access::states(c, uid)?,
                access::sessions(c, uid, unix_now())?,
            ))
        })
        .await;
    let (user, states, sessions) = match data {
        Ok(d) => d,
        Err(e) => return db_failed(&e),
    };
    let site = st.site.load_full();
    let access: HashMap<String, &'static str> = if is_admin(&st, uid) {
        site.restricted()
            .map(|q| (q.info.code.clone(), AccessState::Granted.as_str()))
            .collect()
    } else {
        states
            .into_iter()
            .filter(|(code, _)| site.reachable(code).is_some_and(|q| q.info.restricted()))
            .map(|(code, state)| (code, state.as_str()))
            .collect()
    };
    let me = Me {
        login,
        user: user.map(|u| MeUser {
            name: u.name(),
            username: u.username,
        }),
        access,
        sessions: sessions
            .into_iter()
            .map(|x| MeSession {
                current: x.id == sid,
                id: x.id,
                device: x.device,
                seen: x.seen_at,
            })
            .collect(),
    };
    // a visit keeps the cookie as fresh as the session itself
    let token = cookie(&headers, SESSION_COOKIE).unwrap_or("");
    with_cookies(
        Json(me).into_response(),
        [set_cookie(SESSION_COOKIE, token, access::SESSION_TTL)],
    )
}

#[derive(Deserialize)]
pub struct StartBody {
    #[serde(default)]
    quiz: Option<String>,
}

pub async fn start(
    State(st): State<AppState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
    body: Result<Json<StartBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !same_origin(&headers) {
        return no_store(StatusCode::FORBIDDEN);
    }
    if st.limits.login_start.check_key(&ip).is_err() {
        return no_store((StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "60")]));
    }
    let Ok(Json(body)) = body else {
        return no_store(StatusCode::BAD_REQUEST);
    };
    let Some(bot) = st.bot.as_ref().and_then(|b| b.username()) else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let site = st.site.load_full();
    let quiz = body
        .quiz
        .filter(|q| site.reachable(q).is_some_and(|q| q.info.restricted()));
    let Ok(secret) = access::random_token(32) else {
        tracing::error!("random generator failed");
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let device = access::device_label(
        headers
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .unwrap_or(""),
    );
    let s2 = secret.clone();
    let made = st
        .db
        .call(move |c| {
            // a short code may repeat one from the last day; then take another
            let mut last = None;
            for _ in 0..3 {
                let Ok(code) = access::login_code() else {
                    break;
                };
                match access::create_login(c, &code, &s2, &device, quiz.as_deref(), unix_now()) {
                    Ok(()) => return Ok(Some(code)),
                    Err(e) => last = Some(e),
                }
            }
            match last {
                Some(e) => Err(e),
                None => Ok(None),
            }
        })
        .await;
    let code = match made {
        Ok(Some(code)) => code,
        Ok(None) => {
            tracing::error!("random generator failed");
            return no_store(StatusCode::SERVICE_UNAVAILABLE);
        }
        Err(e) => return db_failed(&e),
    };
    let res = Json(serde_json::json!({
        "url": format!("https://t.me/{bot}?start=login_{code}"),
        "code": access::show_code(&code),
        "bot": bot,
        "expires": access::LOGIN_TTL,
    }))
    .into_response();
    with_cookies(
        res,
        [set_cookie(LOGIN_COOKIE, &secret, access::LOGIN_TTL * 2)],
    )
}

pub async fn poll(
    State(st): State<AppState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
) -> Response {
    if !same_origin(&headers) {
        return no_store(StatusCode::FORBIDDEN);
    }
    if st.limits.login_poll.check_key(&ip).is_err() {
        return no_store((StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "5")]));
    }
    let Some(secret) = cookie(&headers, LOGIN_COOKIE)
        .filter(|t| access::is_token(t, 43))
        .map(str::to_owned)
    else {
        return no_store(Json(serde_json::json!({ "state": "expired" })));
    };
    let Ok(token) = access::random_token(32) else {
        tracing::error!("random generator failed");
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let t2 = token.clone();
    let state = match st
        .db
        .call(move |c| access::poll_login(c, &secret, &t2, unix_now()))
        .await
    {
        Ok(s) => s,
        Err(e) => return db_failed(&e),
    };
    let json = |s: &str| Json(serde_json::json!({ "state": s })).into_response();
    match state {
        Poll::Waiting => no_store(json("waiting")),
        Poll::Cancelled => with_cookies(json("cancelled"), [clear_cookie(LOGIN_COOKIE)]),
        Poll::Expired => with_cookies(json("expired"), [clear_cookie(LOGIN_COOKIE)]),
        Poll::Confirmed { .. } => with_cookies(
            json("ok"),
            [
                clear_cookie(LOGIN_COOKIE),
                set_cookie(SESSION_COOKIE, &token, access::SESSION_TTL),
            ],
        ),
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum LogoutTarget {
    Id(i64),
    Word(String),
}

#[derive(Deserialize)]
pub struct LogoutBody {
    target: LogoutTarget,
}

pub async fn logout(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<LogoutBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !same_origin(&headers) {
        return no_store(StatusCode::FORBIDDEN);
    }
    let Ok(Json(body)) = body else {
        return no_store(StatusCode::BAD_REQUEST);
    };
    let s = match session(&st, &headers).await {
        Ok(Some(s)) => s,
        Ok(None) => {
            return with_cookies(
                StatusCode::UNAUTHORIZED.into_response(),
                [clear_cookie(SESSION_COOKIE)],
            );
        }
        Err(e) => return db_failed(&e),
    };
    let (uid, sid) = (s.user, s.id);
    let (target, ends_here) = match body.target {
        LogoutTarget::Id(id) => (Some(id), id == sid),
        LogoutTarget::Word(w) if w == "current" => (Some(sid), true),
        LogoutTarget::Word(w) if w == "all" => (None, true),
        LogoutTarget::Word(_) => return no_store(StatusCode::BAD_REQUEST),
    };
    let res = st
        .db
        .call(move |c| match target {
            Some(id) => access::end_session(c, uid, id).map(usize::from),
            None => access::end_sessions(c, uid),
        })
        .await;
    if let Err(e) = res {
        return db_failed(&e);
    }
    match target {
        Some(id) => st.playback.release(uid, id),
        None => st.playback.release_user(uid),
    }
    let res = StatusCode::NO_CONTENT.into_response();
    if ends_here {
        with_cookies(res, [clear_cookie(SESSION_COOKIE)])
    } else {
        no_store(res)
    }
}

#[derive(Deserialize)]
pub struct QuizBody {
    quiz: String,
}

pub async fn request(
    State(st): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<QuizBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !same_origin(&headers) {
        return no_store(StatusCode::FORBIDDEN);
    }
    let Ok(Json(body)) = body else {
        return no_store(StatusCode::BAD_REQUEST);
    };
    let site = st.site.load_full();
    if !site
        .reachable(&body.quiz)
        .is_some_and(|q| q.info.restricted())
    {
        return no_store(StatusCode::NOT_FOUND);
    }
    let s = match session(&st, &headers).await {
        Ok(Some(s)) => s,
        Ok(None) => return no_store(StatusCode::UNAUTHORIZED),
        Err(e) => return db_failed(&e),
    };
    if is_admin(&st, s.user) {
        return no_store(Json(
            serde_json::json!({ "state": AccessState::Granted.as_str() }),
        ));
    }
    let Some(bot) = st.bot.clone() else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let uid = s.user;
    let user = match st.db.call(move |c| access::user(c, uid)).await {
        Ok(Some(u)) => u,
        Ok(None) => return no_store(StatusCode::UNAUTHORIZED),
        Err(e) => return db_failed(&e),
    };
    let state = match bot.request(&user, &body.quiz).await {
        Ok(access::Request::Created(_) | access::Request::Pending) => AccessState::Pending,
        Ok(access::Request::Granted) => AccessState::Granted,
        Ok(access::Request::Denied) => AccessState::Denied,
        Err(BotError::Db(e)) => return db_failed(&e),
        Err(e) => {
            tracing::error!(error = %e, "access request failed");
            return no_store(StatusCode::SERVICE_UNAVAILABLE);
        }
    };
    no_store(Json(serde_json::json!({ "state": state.as_str() })))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayAction {
    Claim,
    Release,
}

#[derive(Deserialize)]
pub struct PlayBody {
    action: PlayAction,
    quiz: String,
}

pub async fn play(
    State(st): State<AppState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
    body: Result<Json<PlayBody>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if !same_origin(&headers) {
        return no_store(StatusCode::FORBIDDEN);
    }
    if st.limits.playback.check_key(&ip).is_err() {
        return no_store((StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "5")]));
    }
    let Ok(Json(body)) = body else {
        return no_store(StatusCode::BAD_REQUEST);
    };
    let s = match session(&st, &headers).await {
        Ok(Some(s)) => s,
        Ok(None) => return no_store(StatusCode::UNAUTHORIZED),
        Err(e) => return db_failed(&e),
    };
    if let PlayAction::Release = body.action {
        st.playback.release(s.user, s.id);
        return no_store(Json(serde_json::json!({ "ok": true })));
    }
    match allowed(&st, s.user, vec![body.quiz]).await {
        Ok(true) => {}
        Ok(false) => return no_store(StatusCode::FORBIDDEN),
        Err(e) => return db_failed(&e),
    }
    match st.playback.claim(s.user, s.id, &s.device) {
        Ok(()) => no_store(Json(serde_json::json!({ "ok": true }))),
        Err(device) => no_store(Json(serde_json::json!({ "ok": false, "device": device }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookies_are_read_by_exact_name() {
        let mut h = HeaderMap::new();
        h.append(
            header::COOKIE,
            HeaderValue::from_static("a=1; __Host-mahiear_session=abc"),
        );
        h.append(
            header::COOKIE,
            HeaderValue::from_static("x__Host-mahiear_login=bad; b=2"),
        );
        assert_eq!(cookie(&h, SESSION_COOKIE), Some("abc"));
        assert_eq!(cookie(&h, "b"), Some("2"));
        assert_eq!(cookie(&h, LOGIN_COOKIE), None);
        let c = set_cookie(SESSION_COOKIE, "t", 5).expect("header");
        let c = c.to_str().expect("ascii");
        assert!(c.contains("HttpOnly") && c.contains("Secure") && c.contains("SameSite=Lax"));
        assert!(c.starts_with("__Host-") && c.contains("Path=/") && !c.contains("Domain"));
    }

    #[test]
    fn cross_site_posts_are_refused() {
        let h = |pairs: &[(&'static str, &'static str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(*k, HeaderValue::from_static(v));
            }
            h
        };
        assert!(same_origin(&h(&[("sec-fetch-site", "same-origin")])));
        assert!(!same_origin(&h(&[("sec-fetch-site", "cross-site")])));
        assert!(!same_origin(&h(&[("sec-fetch-site", "same-site")])));
        assert!(same_origin(&h(&[
            ("origin", "https://ear.example"),
            ("host", "ear.example")
        ])));
        assert!(!same_origin(&h(&[
            ("origin", "https://evil.example"),
            ("host", "ear.example")
        ])));
        assert!(same_origin(&h(&[])));
    }
}
