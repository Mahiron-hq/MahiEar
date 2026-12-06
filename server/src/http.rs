use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arc_swap::ArcSwap;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use governor::{DefaultDirectRateLimiter, DefaultKeyedRateLimiter, Quota, RateLimiter};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tower::ServiceExt;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::services::{ServeDir, ServeFile};

use crate::access::Playback;
use crate::account;
use crate::bot::Bot;
use crate::catalog::{Manifest, is_audio_id};
use crate::content;
use crate::db::{self, Db, Event, EventKind};
use crate::library::unix_now;
use crate::pages;
use crate::pages::Page;
use crate::pdf;
use crate::quiz::{self, AudioGate, Site};

const MAX_EVENTS_PER_BATCH: usize = 200;
const MAX_BODY: usize = 32 * 1024;

pub struct Limits {
    any: DefaultKeyedRateLimiter<IpAddr>,
    requests: DefaultKeyedRateLimiter<IpAddr>,
    plays: DefaultKeyedRateLimiter<IpAddr>,
    completions: DefaultKeyedRateLimiter<IpAddr>,
    logs: DefaultKeyedRateLimiter<IpAddr>,
    plays_daily: DefaultKeyedRateLimiter<IpAddr>,
    completions_daily: DefaultKeyedRateLimiter<IpAddr>,
    plays_total: DefaultDirectRateLimiter,
    completions_total: DefaultDirectRateLimiter,
    plays_total_daily: DefaultDirectRateLimiter,
    completions_total_daily: DefaultDirectRateLimiter,
    logs_total: DefaultDirectRateLimiter,
    logs_dropped: AtomicU64,
    pub(crate) login_start: DefaultKeyedRateLimiter<IpAddr>,
    pub(crate) login_poll: DefaultKeyedRateLimiter<IpAddr>,
    pub(crate) playback: DefaultKeyedRateLimiter<IpAddr>,
}

const DAY: Duration = Duration::from_secs(86_400);

fn daily(count: u32) -> Quota {
    quota(DAY / count.max(1), count)
}

fn quota(per: Duration, burst: u32) -> Quota {
    let burst = NonZeroU32::new(burst).unwrap_or(NonZeroU32::MIN);
    Quota::with_period(per)
        .unwrap_or_else(|| Quota::per_second(NonZeroU32::MIN))
        .allow_burst(burst)
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            any: RateLimiter::keyed(quota(Duration::from_millis(10), 600)),
            requests: RateLimiter::keyed(quota(Duration::from_secs(2), 30)),
            plays: RateLimiter::keyed(quota(Duration::from_secs(4), 60)),
            completions: RateLimiter::keyed(quota(Duration::from_secs(120), 4)),
            logs: RateLimiter::keyed(quota(Duration::from_secs(10), 5)),
            plays_daily: RateLimiter::keyed(daily(600)),
            completions_daily: RateLimiter::keyed(daily(10)),
            plays_total: RateLimiter::direct(quota(Duration::from_millis(5), 2000)),
            completions_total: RateLimiter::direct(quota(Duration::from_secs(1), 50)),
            plays_total_daily: RateLimiter::direct(daily(20_000)),
            completions_total_daily: RateLimiter::direct(daily(300)),
            logs_total: RateLimiter::direct(quota(Duration::from_secs(2), 30)),
            logs_dropped: AtomicU64::new(0),
            login_start: RateLimiter::keyed(quota(Duration::from_secs(30), 10)),
            login_poll: RateLimiter::keyed(quota(Duration::from_millis(500), 30)),
            playback: RateLimiter::keyed(quota(Duration::from_secs(1), 30)),
        }
    }
}

impl Limits {
    pub fn shrink(&self) {
        self.any.retain_recent();
        self.requests.retain_recent();
        self.plays.retain_recent();
        self.completions.retain_recent();
        self.logs.retain_recent();
        self.plays_daily.retain_recent();
        self.completions_daily.retain_recent();
        self.login_start.retain_recent();
        self.login_poll.retain_recent();
        self.playback.retain_recent();
    }

    pub fn take_dropped_logs(&self) -> u64 {
        self.logs_dropped.swap(0, Ordering::Relaxed)
    }
}

type CachedPdf = (String, Arc<Vec<u8>>);

#[derive(Default)]
pub struct PdfCache(Mutex<HashMap<String, CachedPdf>>);

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Db>,
    pub site: Arc<ArcSwap<Site>>,
    pub audio_dir: PathBuf,
    pub web_dir: PathBuf,
    pub public_url: Option<Arc<str>>,
    pub limits: Arc<Limits>,
    pub pdfs: Arc<PdfCache>,
    pub bot: Option<Bot>,
    // the Telegram account that runs the access bot; it can open every closed quiz
    pub admin: Option<i64>,
    pub playback: Arc<Playback>,
}

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/api/manifest", get(legacy_manifest))
        .route("/api/quizzes", get(quiz_list))
        .route("/api/quizzes/{code}/manifest", get(quiz_manifest))
        .route("/api/events", post(events))
        .route("/api/log", post(client_log))
        .route("/api/me", get(account::me))
        .route("/api/auth/start", post(account::start))
        .route("/api/auth/poll", post(account::poll))
        .route("/api/auth/logout", post(account::logout))
        .route("/api/access/request", post(account::request))
        .route("/api/play", post(account::play))
        .route("/api/health", get(|| async { "ok" }))
        .layer(DefaultBodyLimit::max(MAX_BODY));

    let shell_state = state.clone();
    let app_shell = tower::service_fn(move |req: Request| {
        let st = shell_state.clone();
        async move {
            let path = req.uri().path().to_owned();
            if !is_app_route(&path) && looks_like_file(&path) {
                return Ok::<_, std::convert::Infallible>(
                    error_page(&st.web_dir, StatusCode::NOT_FOUND).await,
                );
            }
            Ok(app_page(&st, &path, req.headers()).await)
        }
    });
    let web = ServeDir::new(&state.web_dir)
        .precompressed_br()
        .precompressed_gzip()
        .append_index_html_on_directories(false)
        .fallback(app_shell);

    Router::new()
        .merge(api)
        .route("/", get(index_page))
        .route("/index.html", get(index_page))
        .route("/a/{file}", get(audio))
        .route("/{code}/list.pdf", get(pdf_list))
        .route("/sitemap.xml", get(sitemap))
        .route("/llms.txt", get(llms))
        .fallback_service(web)
        .layer(middleware::from_fn_with_state(state.clone(), throttle))
        .layer(middleware::from_fn(resolve_client))
        .layer(CatchPanicLayer::custom(
            |_: Box<dyn std::any::Any + Send>| {
                tracing::error!("request handler panicked");
                StatusCode::INTERNAL_SERVER_ERROR.into_response()
            },
        ))
        .layer(middleware::from_fn_with_state(state.clone(), html_errors))
        .layer(
            CompressionLayer::new().compress_when(
                DefaultPredicate::new()
                    .and(NotForContentType::const_new("audio/"))
                    .and(NotForContentType::const_new("font/")),
            ),
        )
        .layer(middleware::from_fn(headers))
        .with_state(state)
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'{STYLES}; img-src 'self' data:; \
     font-src 'self'; media-src 'self' blob:; worker-src 'self'; manifest-src 'self'; connect-src 'self'; \
     frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'";

async fn index_page(State(st): State<AppState>, req: Request) -> Response {
    let path = req.uri().path().to_owned();
    app_page(&st, &path, req.headers()).await
}

fn public_base(st: &AppState, headers: &HeaderMap) -> String {
    if let Some(u) = &st.public_url {
        return u.to_string();
    }
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .filter(|h| {
            h.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':'))
        })
        .unwrap_or("localhost");
    format!("https://{host}")
}

async fn app_page(st: &AppState, path: &str, headers: &HeaderMap) -> Response {
    let site = st.site.load_full();
    let page = pages::resolve(path, &site);
    if let Page::Redirect(to) = &page {
        return (
            StatusCode::MOVED_PERMANENTLY,
            [
                (header::LOCATION, to.clone()),
                (header::CACHE_CONTROL, "no-cache".to_owned()),
            ],
        )
            .into_response();
    }
    let shell = match tokio::fs::read_to_string(st.web_dir.join("index.html")).await {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(error = %e, "app shell missing");
            return error_page(&st.web_dir, StatusCode::SERVICE_UNAVAILABLE).await;
        }
    };
    let meta = pages::meta_for(&page);
    let base = public_base(st, headers);
    let about = content::about(&page, &site);
    let ld = if meta.found {
        content::structured(&page, &site, &base, &meta.description)
    } else {
        Vec::new()
    };
    let html = pages::render(&shell, &meta, &base, &ld, Some(&about));
    let styles: String = pages::inline_style_hashes(&html)
        .into_iter()
        .map(|h| format!(" {h}"))
        .collect();
    let status = if meta.found {
        StatusCode::OK
    } else {
        StatusCode::NOT_FOUND
    };
    let mut res = (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            (header::CACHE_CONTROL, "no-cache".to_owned()),
            (
                header::CONTENT_SECURITY_POLICY,
                CSP.replace("{STYLES}", &styles),
            ),
        ],
        html,
    )
        .into_response();
    if !meta.indexable {
        res.headers_mut()
            .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    }
    res
}

// any address the app itself can show; unknown quiz codes are decided later
pub fn is_app_route(path: &str) -> bool {
    let p = pages::normalize(path);
    if matches!(p, "/" | "/settings" | "/data" | "/order") {
        return true;
    }
    let Some(rest) = p.strip_prefix('/') else {
        return false;
    };
    let (first, sub) = rest.split_once('/').unwrap_or((rest, ""));
    if quiz::is_code(first) && pages::is_quiz_view(sub) {
        return true;
    }
    pages::is_quiz_view(rest) && !rest.is_empty()
}

fn looks_like_file(path: &str) -> bool {
    path.rsplit('/')
        .next()
        .is_some_and(|last| last.contains('.'))
        || ["/assets/", "/a/", "/api/", "/errors/"]
            .iter()
            .any(|p| path.starts_with(p))
}

fn error_file(status: StatusCode) -> u16 {
    match status.as_u16() {
        403 => 403,
        404 | 410 => 404,
        429 => 429,
        502..=504 => 503,
        500..=599 => 500,
        _ => 400,
    }
}

async fn error_page(web_dir: &std::path::Path, status: StatusCode) -> Response {
    let file = web_dir
        .join("errors")
        .join(format!("{}.html", error_file(status)));
    match tokio::fs::read(&file).await {
        Ok(html) => (
            status,
            [
                (header::CONTENT_TYPE, "text/html; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
                (header::HeaderName::from_static("x-robots-tag"), "noindex"),
            ],
            html,
        )
            .into_response(),
        Err(_) => (status, status.canonical_reason().unwrap_or("Error")).into_response(),
    }
}

async fn html_errors(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let wants_html = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"));
    let path = req.uri().path().to_owned();
    let res = next.run(req).await;
    let status = res.status();
    let empty = axum::body::HttpBody::size_hint(res.body()).exact() == Some(0);
    if !wants_html
        || !empty
        || status.as_u16() < 400
        || path.starts_with("/api/")
        || path.starts_with("/a/")
    {
        return res;
    }
    let mut page = error_page(&st.web_dir, status).await;
    if let Some(v) = res.headers().get(header::RETRY_AFTER) {
        page.headers_mut().insert(header::RETRY_AFTER, v.clone());
    }
    page
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

async fn resolve_client(mut req: Request, next: Next) -> Response {
    let ip = match req.extensions().get::<ConnectInfo<SocketAddr>>() {
        Some(ConnectInfo(peer)) => client_ip(*peer, req.headers()),
        // unix socket: only the reverse proxy can connect
        None => proxied_ip(req.headers()).map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), group),
    };
    req.extensions_mut().insert(ClientIp(ip));
    next.run(req).await
}

async fn throttle(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let ip = req.extensions().get::<ClientIp>().map(|c| c.0);
    if let Some(ip) = ip
        && st.limits.any.check_key(&ip).is_err()
    {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "5")]).into_response();
    }
    next.run(req).await
}

async fn headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_owned();
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    if h.get(header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes() == b"text/plain")
    {
        h.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/plain; charset=utf-8"),
        );
    }
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        let csp = CSP.replace("{STYLES}", "");
        if let Ok(v) = HeaderValue::from_str(&csp) {
            h.insert(header::CONTENT_SECURITY_POLICY, v);
        }
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "permissions-policy",
        HeaderValue::from_static(
            "camera=(), microphone=(), geolocation=(), payment=(), usb=(), interest-cohort=()",
        ),
    );
    if !h.contains_key(header::CACHE_CONTROL) {
        let cache = if path.starts_with("/assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    }
    res
}

async fn sitemap(State(st): State<AppState>, headers: HeaderMap) -> Response {
    (
        [(header::CONTENT_TYPE, "application/xml; charset=utf-8")],
        content::sitemap(&st.site.load(), &public_base(&st, &headers)),
    )
        .into_response()
}

async fn llms(State(st): State<AppState>, headers: HeaderMap) -> Response {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        content::llms(&st.site.load(), &public_base(&st, &headers)),
    )
        .into_response()
}

fn not_modified(req_headers: &HeaderMap, etag: &str) -> bool {
    req_headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag))
}

async fn legacy_manifest(State(st): State<AppState>, req_headers: HeaderMap) -> Response {
    let site = st.site.load_full();
    let Some(q) = site.legacy() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let etag = format!("\"{}\"", q.manifest.version);
    if not_modified(&req_headers, &etag) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    (
        [
            (header::ETAG, etag),
            (header::CACHE_CONTROL, "no-cache".to_owned()),
        ],
        Json(&*q.manifest),
    )
        .into_response()
}

#[derive(Serialize)]
struct QuizSummary<'a> {
    code: &'a str,
    title: &'a str,
    finished: bool,
    restricted: bool,
    tracks: usize,
    works: usize,
}

async fn quiz_list(State(st): State<AppState>) -> Response {
    let site = st.site.load_full();
    let quizzes: Vec<QuizSummary<'_>> = site
        .listed()
        .map(|q| QuizSummary {
            code: &q.info.code,
            title: &q.info.title,
            finished: q.info.finished,
            restricted: q.info.restricted(),
            tracks: q.manifest.tracks.len(),
            works: q.manifest.blocks.len(),
        })
        .collect();
    (
        [(header::CACHE_CONTROL, "no-cache")],
        Json(serde_json::json!({ "quizzes": quizzes })),
    )
        .into_response()
}

#[derive(Serialize)]
struct QuizManifest<'a> {
    #[serde(flatten)]
    manifest: &'a Manifest,
    quiz: QuizHeader<'a>,
}

#[derive(Serialize)]
struct QuizHeader<'a> {
    code: &'a str,
    title: &'a str,
    finished: bool,
    restricted: bool,
}

async fn quiz_manifest(
    State(st): State<AppState>,
    Path(code): Path<String>,
    req_headers: HeaderMap,
) -> Response {
    let site = st.site.load_full();
    let Some(q) = site.reachable(&code) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let header_hash = hex::encode(
        &sha2::Sha256::digest(
            format!(
                "{}\n{}\n{}",
                q.info.title,
                q.info.finished,
                q.info.restricted()
            )
            .as_bytes(),
        )[..4],
    );
    let etag = format!("\"{}-{header_hash}\"", q.manifest.version);
    if not_modified(&req_headers, &etag) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    (
        [
            (header::ETAG, etag),
            (header::CACHE_CONTROL, "no-cache".to_owned()),
        ],
        Json(QuizManifest {
            manifest: &q.manifest,
            quiz: QuizHeader {
                code: &q.info.code,
                title: &q.info.title,
                finished: q.info.finished,
                restricted: q.info.restricted(),
            },
        }),
    )
        .into_response()
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

async fn pdf_list(
    State(st): State<AppState>,
    Path(code): Path<String>,
    req_headers: HeaderMap,
) -> Response {
    let site = st.site.load_full();
    let Some(q) = site.reachable(&code) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let base = public_base(&st, &req_headers);
    let stamp = hex::encode(
        &sha2::Sha256::digest(
            format!("{}\n{}\n{}", q.manifest.version, q.info.title, base).as_bytes(),
        )[..8],
    );
    let etag = format!("\"{stamp}\"");
    if not_modified(&req_headers, &etag) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    let cached = st.pdfs.0.lock().ok().and_then(|c| {
        c.get(&code)
            .filter(|(s, _)| *s == stamp)
            .map(|(_, b)| Arc::clone(b))
    });
    let bytes = match cached {
        Some(b) => b,
        None => {
            let (info, manifest) = (q.info.clone(), Arc::clone(&q.manifest));
            let rendered =
                tokio::task::spawn_blocking(move || pdf::render(&info, &manifest, &base)).await;
            match rendered {
                Ok(Ok(b)) => {
                    let b = Arc::new(b);
                    if let Ok(mut c) = st.pdfs.0.lock() {
                        c.insert(code.clone(), (stamp, Arc::clone(&b)));
                    }
                    b
                }
                Ok(Err(e)) => {
                    tracing::error!(error = %e, "pdf rendering failed");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
                Err(e) => {
                    tracing::error!(error = %e, "pdf task failed");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            }
        }
    };
    let name = format!("MahiEar – {} – список отрывков.pdf", q.info.title);
    let disposition = format!(
        "attachment; filename=\"mahiear-{code}.pdf\"; filename*=UTF-8''{}",
        percent_encode(&name)
    );
    let mut res = (
        [
            (header::CONTENT_TYPE, "application/pdf".to_owned()),
            (header::CACHE_CONTROL, "no-cache".to_owned()),
            (header::ETAG, etag),
        ],
        bytes.as_ref().clone(),
    )
        .into_response();
    if let Ok(v) = HeaderValue::from_str(&disposition) {
        res.headers_mut().insert(header::CONTENT_DISPOSITION, v);
    }
    if !q.info.listed() {
        res.headers_mut()
            .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    }
    res
}

async fn audio(State(st): State<AppState>, Path(file): Path<String>, req: Request) -> Response {
    let Some(id) = file.strip_suffix(".mp3").filter(|id| is_audio_id(id)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let gate = st.site.load().audio_gate(id);
    if gate == AudioGate::Hidden {
        return StatusCode::NOT_FOUND.into_response();
    }
    if opened_directly(req.headers()) {
        return error_page(&st.web_dir, StatusCode::FORBIDDEN).await;
    }
    let restricted = if let AudioGate::Restricted(quizzes) = gate {
        let allowed = match account::session(&st, req.headers()).await {
            Ok(Some(s)) => account::allowed(&st, s.user, quizzes)
                .await
                .unwrap_or(false),
            Ok(None) => false,
            Err(e) => {
                tracing::error!(error = %e, "session check failed");
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
        };
        if !allowed {
            return (
                StatusCode::UNAUTHORIZED,
                [(header::CACHE_CONTROL, "no-store")],
            )
                .into_response();
        }
        true
    } else {
        false
    };
    let path = st.audio_dir.join(format!("{id}.mp3"));
    match ServeFile::new(&path).oneshot(req).await {
        Ok(mut res) => {
            if res.status().is_success() || res.status() == StatusCode::NOT_MODIFIED {
                // closed excerpts are checked again on every use, so a revoked access takes effect
                res.headers_mut().insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static(if restricted {
                        "private, no-cache"
                    } else {
                        "public, max-age=31536000, immutable"
                    }),
                );
                // otherwise the browser cache answers a directly opened link without asking
                res.headers_mut().insert(
                    header::VARY,
                    HeaderValue::from_static("Sec-Fetch-Mode, Sec-Fetch-Dest"),
                );
            } else {
                res.headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            }
            res.map(Body::new)
        }
        Err(never) => match never {},
    }
}

// a link opened in the address bar, a frame or "save link as"; the player itself fetches with dest audio or empty
fn opened_directly(headers: &HeaderMap) -> bool {
    let get = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    };
    get("sec-fetch-mode").eq_ignore_ascii_case("navigate")
        || matches!(
            get("sec-fetch-dest").to_ascii_lowercase().as_str(),
            "document" | "iframe" | "frame" | "embed" | "object"
        )
}

pub fn client_ip(peer: SocketAddr, headers: &HeaderMap) -> IpAddr {
    let forwarded = peer
        .ip()
        .to_canonical()
        .is_loopback()
        .then(|| proxied_ip(headers))
        .flatten();
    group(forwarded.unwrap_or(peer.ip()))
}

fn proxied_ip(headers: &HeaderMap) -> Option<IpAddr> {
    headers
        .get("x-forwarded-for")?
        .to_str()
        .ok()?
        .rsplit(',')
        .next()?
        .trim()
        .parse::<IpAddr>()
        .ok()
}

fn group(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => {
            let s = v6.segments();
            IpAddr::V6(Ipv6Addr::new(s[0], s[1], s[2], s[3] & 0xff00, 0, 0, 0, 0))
        }
        v4 => v4,
    }
}

#[derive(Deserialize)]
struct EventBatch {
    events: Vec<IncomingEvent>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum IncomingEvent {
    Play {
        id: String,
        track: String,
        #[serde(default)]
        quiz: Option<String>,
    },
    Complete {
        id: String,
        #[serde(default)]
        quiz: Option<String>,
    },
}

#[derive(Serialize)]
struct Ack {
    ack: Vec<String>,
}

async fn events(
    State(st): State<AppState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    headers: HeaderMap,
    body: Result<Json<EventBatch>, axum::extract::rejection::JsonRejection>,
) -> Response {
    if st.limits.requests.check_key(&ip).is_err() {
        return (StatusCode::TOO_MANY_REQUESTS, [(header::RETRY_AFTER, "30")]).into_response();
    }
    let Ok(Json(batch)) = body else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if batch.events.len() > MAX_EVENTS_PER_BATCH {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }

    let site = st.site.load_full();
    // restricted quizzes count only listeners who have access
    let open_to: HashMap<String, bool> = {
        let codes: Vec<String> = site.restricted().map(|q| q.info.code.clone()).collect();
        let session = if codes.is_empty() {
            None
        } else {
            account::session(&st, &headers).await.ok().flatten()
        };
        let mut map = HashMap::new();
        for code in codes {
            let ok = match &session {
                Some(s) => account::allowed(&st, s.user, vec![code.clone()])
                    .await
                    .unwrap_or(false),
                None => false,
            };
            map.insert(code, ok);
        }
        map
    };
    let mut ack = Vec::with_capacity(batch.events.len());
    let mut accepted = Vec::new();
    let mut dropped = 0usize;
    for e in batch.events {
        let (id, quiz, track) = match e {
            IncomingEvent::Play { id, track, quiz } => (id, quiz, Some(track)),
            IncomingEvent::Complete { id, quiz } => (id, quiz, None),
        };
        let Ok(uuid) = uuid::Uuid::try_parse(&id) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let id = uuid.hyphenated().to_string();
        // clients from before several quizzes send no code
        let code = quiz.unwrap_or_else(|| quiz::LEGACY_CODE.to_owned());
        let target = site
            .reachable(&code)
            .filter(|q| !q.info.restricted() || open_to.get(&q.info.code) == Some(&true));
        let (kind, plausible) = match track {
            Some(track) => {
                let ok = target.is_some_and(|q| q.manifest.contains(&track))
                    && st.limits.plays.check_key(&ip).is_ok()
                    && st.limits.plays_daily.check_key(&ip).is_ok()
                    && st.limits.plays_total.check().is_ok()
                    && st.limits.plays_total_daily.check().is_ok();
                (EventKind::Play { quiz: code, track }, ok)
            }
            None => {
                let ok = target.is_some_and(|q| !q.manifest.tracks.is_empty())
                    && st.limits.completions.check_key(&ip).is_ok()
                    && st.limits.completions_daily.check_key(&ip).is_ok()
                    && st.limits.completions_total.check().is_ok()
                    && st.limits.completions_total_daily.check().is_ok();
                (EventKind::Complete { quiz: code }, ok)
            }
        };
        ack.push(id.clone());
        if plausible {
            accepted.push(Event { id, kind });
        } else {
            dropped += 1;
        }
    }
    if dropped > 0 {
        tracing::info!(dropped, "implausible or rate-limited events discarded");
    }
    if !accepted.is_empty() {
        let now = unix_now();
        if let Err(e) = st
            .db
            .call(move |c| db::record_events(c, &accepted, now))
            .await
        {
            tracing::error!(error = %e, "cannot store events");
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
    }
    Json(Ack { ack }).into_response()
}

#[derive(Deserialize)]
struct ClientLog {
    message: String,
    #[serde(default)]
    stack: String,
    #[serde(default)]
    context: String,
}

async fn client_log(
    State(st): State<AppState>,
    Extension(ClientIp(ip)): Extension<ClientIp>,
    body: Result<Json<ClientLog>, axum::extract::rejection::JsonRejection>,
) -> StatusCode {
    if st.limits.logs.check_key(&ip).is_err() {
        return StatusCode::TOO_MANY_REQUESTS;
    }
    if st.limits.logs_total.check().is_err() {
        st.limits.logs_dropped.fetch_add(1, Ordering::Relaxed);
        return StatusCode::TOO_MANY_REQUESTS;
    }
    let Ok(Json(log)) = body else {
        return StatusCode::BAD_REQUEST;
    };
    tracing::warn!(
        target: "client",
        message = ?sanitize(&log.message, 500),
        context = ?sanitize(&log.context, 100),
        stack = ?sanitize(&log.stack, 2000),
        "client error"
    );
    StatusCode::NO_CONTENT
}

pub fn sanitize(s: &str, max: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .map(|w| match w.find('?') {
            Some(i) if w.contains("://") => &w[..i],
            _ => w,
        })
        .collect::<Vec<_>>()
        .join(" ");
    cleaned.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forwarded_ip_only_from_loopback() {
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            HeaderValue::from_static("1.1.1.1, 203.0.113.7"),
        );
        let local: SocketAddr = "127.0.0.1:5000".parse().expect("addr");
        let remote: SocketAddr = "198.51.100.2:5000".parse().expect("addr");
        assert_eq!(
            client_ip(local, &h),
            "203.0.113.7".parse::<IpAddr>().expect("ip")
        );
        assert_eq!(
            client_ip(remote, &h),
            "198.51.100.2".parse::<IpAddr>().expect("ip")
        );
    }

    #[test]
    fn ipv6_grouped_by_prefix() {
        let mut h = HeaderMap::new();
        h.insert(
            "x-forwarded-for",
            HeaderValue::from_static("2001:db8:1:2:aaaa:bbbb:cccc:dddd"),
        );
        let local: SocketAddr = "[::1]:5000".parse().expect("addr");
        assert_eq!(
            client_ip(local, &h),
            "2001:db8:1::".parse::<IpAddr>().expect("ip")
        );
        let mapped: SocketAddr = "[::ffff:127.0.0.1]:5000".parse().expect("addr");
        assert_eq!(
            client_ip(mapped, &h),
            "2001:db8:1::".parse::<IpAddr>().expect("ip")
        );
    }

    #[test]
    fn sanitize_strips_controls_and_queries() {
        let s = sanitize(
            "boom\n\u{1b}[31mfake line https://x.test/a?secret=1 end",
            500,
        );
        assert_eq!(s, "boom [31mfake line https://x.test/a end");
        assert_eq!(sanitize(&"я".repeat(900), 500).chars().count(), 500);
    }
}
