use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use tokio_util::sync::CancellationToken;
use tower::ServiceExt;

use mahiear_server::catalog::Manifest;
use mahiear_server::db::{self, Db};
use mahiear_server::http::{AppState, Limits, PdfCache, router};
use mahiear_server::library::Library;
use mahiear_server::media::Tools;
use mahiear_server::notify::Notifier;
use mahiear_server::quiz::{LEGACY_CODE, Site};
use mahiear_server::report::{self, Schedule};

fn tone(path: &Path, freq: u32, volume: f32, title: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg(format!("sine=frequency={freq}:duration=3"))
        .args([
            "-af",
            &format!("volume={volume}"),
            "-c:a",
            "libmp3lame",
            "-b:a",
            "128k",
            "-metadata",
        ])
        .arg(format!("title={title}"))
        .arg(path)
        .status()
        .expect("ffmpeg must be installed to run these tests");
    assert!(status.success());
}

struct Fixture {
    _dir: tempfile::TempDir,
    root: PathBuf,
    library: Arc<Library>,
    state: AppState,
}

const NEW: &str = "new-quiz";

const REGISTRY: &str = r#"{"quizzes":[
    {"code":"new-quiz","title":"Мендельсон, Шуман, Берлиоз"},
    {"code":"weber-schubert","title":"Вебер и Шуберт","finished":true,"report":"weekly"},
    {"code":"link","title":"По ссылке","visibility":"unlisted"},
    {"code":"secret","title":"Скрытая","visibility":"hidden"}
]}"#;

fn legacy_files(dir: &Path) {
    tone(
        &dir.join("01. Вебер - Вольный стрелок - Увертюра.mp3"),
        440,
        0.05,
        "Вебер секрет",
    );
    tone(
        &dir.join("02. Вебер - Вольный стрелок - Хор.mp3"),
        660,
        0.8,
        "Вебер секрет 2",
    );
    tone(
        &dir.join("03. Шуберт - Липа.mp3"),
        330,
        0.3,
        "Шуберт секрет",
    );
}

fn build(root: PathBuf, dir: tempfile::TempDir) -> Fixture {
    let src = root.join("library");
    let data = root.join("data");
    std::fs::create_dir_all(&src).expect("mkdir");
    std::fs::create_dir_all(&data).expect("mkdir");
    let db = Db::open(&data.join("stats.sqlite")).expect("db");
    let site = Arc::new(ArcSwap::from_pointee(Site::default()));
    let library = Arc::new(Library {
        tools: Tools {
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
        },
        source_dir: src,
        data_dir: data,
        db: Arc::clone(&db),
        site: Arc::clone(&site),
        notifier: Notifier::new(Arc::clone(&db)),
    });
    let state = AppState {
        db,
        site,
        audio_dir: library.audio_dir(),
        web_dir: root.join("web"),
        public_url: Some(Arc::from("https://ear.example")),
        limits: Arc::new(Limits::default()),
        pdfs: Arc::new(PdfCache::default()),
        bot: None,
        admin: None,
        playback: Arc::new(mahiear_server::access::Playback::default()),
    };
    Fixture {
        _dir: dir,
        root,
        library,
        state,
    }
}

// the layout of the live server before several quizzes: files in the library root, no list
async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let src = root.join("library");
    legacy_files(&src);
    std::fs::write(
        src.join("04. Шуберт - Битый файл.mp3"),
        b"definitely not audio",
    )
    .expect("write");
    tone(&src.join("без номера - x.mp3"), 500, 0.3, "x");
    let f = build(root, dir);
    assert!(f.library.load_published().await);
    f
}

async fn fixture_multi() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let src = root.join("library");
    legacy_files(&src.join(LEGACY_CODE));
    tone(
        &src.join(NEW)
            .join("01. Мендельсон - Сон в летнюю ночь - Увертюра.mp3"),
        520,
        0.3,
        "m",
    );
    tone(
        &src.join(NEW).join("02. Шуман - Карнавал.mp3"),
        600,
        0.3,
        "s",
    );
    tone(
        &src.join("secret")
            .join("01. Берлиоз - Фантастическая симфония.mp3"),
        700,
        0.3,
        "b",
    );
    std::fs::write(src.join("quizzes.json"), REGISTRY).expect("write");
    let f = build(root, dir);
    assert!(f.library.load_published().await);
    for code in [NEW, LEGACY_CODE, "link", "secret"] {
        f.library.publish_now(code).await.expect("publish");
    }
    f
}

fn manifest_of(f: &Fixture, code: &str) -> Arc<Manifest> {
    Arc::clone(&f.state.site.load().get(code).expect("quiz").manifest)
}

async fn send(
    state: &AppState,
    req: Request<Body>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut req = req;
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([203, 0, 113, 9], 4000))));
    let res = router(state.clone())
        .oneshot(req)
        .await
        .expect("infallible");
    let status = res.status();
    let headers = res.headers().clone();
    let body = res
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes()
        .to_vec();
    (status, headers, body)
}

fn get(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).expect("request")
}

fn post_json(uri: &str, json: serde_json::Value) -> Request<Body> {
    Request::post(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json.to_string()))
        .expect("request")
}

fn event_id(n: u32) -> String {
    format!("{n:08x}-8b86-4011-b42d-00cf4fc964ff")
}

async fn outbox(f: &Fixture) -> Vec<String> {
    f.state
        .db
        .call(|c| {
            let mut st = c.prepare("SELECT text FROM outbox ORDER BY id")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
        .expect("db")
}

async fn totals(f: &Fixture, code: &str) -> (i64, i64) {
    let code = code.to_owned();
    let r = f
        .state
        .db
        .call(move |c| {
            db::init_report_clock(c, &code, 0)?;
            db::close_report_period(c, &code, 1, false, |_| Vec::new())
        })
        .await
        .expect("db");
    (r.total_plays, r.total_completions)
}

#[tokio::test]
async fn publishes_valid_files_and_reports_bad_ones() {
    let f = fixture().await;
    f.library.publish_now(LEGACY_CODE).await.expect("publish");
    let m = manifest_of(&f, LEGACY_CODE);
    assert_eq!(m.tracks.len(), 3);
    assert_eq!(m.blocks.len(), 2);
    assert_eq!(m.tracks[0].part.as_deref(), Some("Увертюра"));
    assert!(
        m.tracks[0].gain > m.tracks[1].gain,
        "quiet track should get more gain"
    );
    assert!(
        f.root
            .join("data/quizzes")
            .join(LEGACY_CODE)
            .join("manifest.json")
            .is_file()
    );

    let msgs = outbox(&f).await;
    assert_eq!(msgs.len(), 1);
    assert!(msgs[0].contains("Вебер и Шуберт · файлы не опубликованы: 2"));
    assert!(msgs[0].contains("Битый файл"));
    assert!(msgs[0].contains("без номера"));

    f.library.publish_now(LEGACY_CODE).await.expect("republish");
    assert_eq!(outbox(&f).await.len(), 1, "same problems are not resent");
}

#[tokio::test]
async fn a_server_restart_serves_the_stored_sets_at_once() {
    let f = fixture_multi().await;
    let before = manifest_of(&f, NEW);
    f.state.site.store(Arc::new(Site::default()));
    assert!(f.library.load_published().await);
    assert_eq!(manifest_of(&f, NEW).version, before.version);
    assert_eq!(manifest_of(&f, LEGACY_CODE).tracks.len(), 3);
    assert!(manifest_of(&f, "link").tracks.is_empty());
}

#[tokio::test]
async fn the_old_single_quiz_state_moves_into_the_old_quiz() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    let data = root.join("data");
    std::fs::create_dir_all(&data).expect("mkdir");
    let old = Manifest::new(vec![mahiear_server::catalog::Track {
        id: "0123456789abcdef01234567".into(),
        composer: "Вебер".into(),
        work: "Стрелок".into(),
        part: None,
        section: None,
        duration: 3.0,
        gain: 0.0,
    }]);
    std::fs::write(
        data.join("manifest.json"),
        serde_json::to_vec(&old).expect("json"),
    )
    .expect("write");
    std::fs::write(data.join("manifest.previous.json"), b"{}").expect("write");
    let f = build(root, dir);
    assert!(f.library.load_published().await);
    assert_eq!(manifest_of(&f, LEGACY_CODE).version, old.version);
    assert!(!data.join("manifest.json").exists());
    assert!(!data.join("manifest.previous.json").exists());
    assert!(
        data.join("quizzes")
            .join(LEGACY_CODE)
            .join("manifest.previous.json")
            .is_file()
    );
    // a second start finds nothing left to move
    assert!(f.library.load_published().await);
    assert_eq!(manifest_of(&f, LEGACY_CODE).version, old.version);
}

#[tokio::test]
async fn a_leftover_old_state_file_never_overwrites_the_new_one() {
    let f = fixture_multi().await;
    let data = f.root.join("data");
    std::fs::write(data.join("manifest.json"), b"stale").expect("write");
    assert!(f.library.load_published().await);
    assert!(!data.join("manifest.json").exists());
    assert_eq!(manifest_of(&f, LEGACY_CODE).tracks.len(), 3);
}

#[tokio::test]
async fn audio_is_served_without_tags_and_with_ranges() {
    let f = fixture_multi().await;
    web_fixture(&f);
    let id = manifest_of(&f, LEGACY_CODE).tracks[0].id.clone();

    let (status, _, body) = send(&f.state, get(&format!("/a/{id}.mp3"))).await;
    assert_eq!(status, StatusCode::OK);
    let text = String::from_utf8_lossy(&body);
    assert!(!text.contains("секрет") && !text.contains("TIT2") && !text.contains("Вебер"));

    let req = Request::get(format!("/a/{id}.mp3"))
        .header(header::RANGE, "bytes=0-9")
        .body(Body::empty())
        .expect("req");
    let (status, headers, body) = send(&f.state, req).await;
    assert_eq!(status, StatusCode::PARTIAL_CONTENT);
    assert_eq!(body.len(), 10);
    assert!(
        headers[header::CACHE_CONTROL]
            .to_str()
            .expect("ascii")
            .contains("immutable")
    );
    assert_eq!(headers[header::VARY], "Sec-Fetch-Mode, Sec-Fetch-Dest");

    for (name, value) in [
        ("sec-fetch-mode", "navigate"),
        ("sec-fetch-mode", "NAVIGATE"),
        ("sec-fetch-dest", "document"),
        ("sec-fetch-dest", "iframe"),
        ("sec-fetch-dest", "embed"),
        ("sec-fetch-dest", "object"),
    ] {
        let req = Request::get(format!("/a/{id}.mp3"))
            .header(name, value)
            .header(header::ACCEPT, "text/html")
            .body(Body::empty())
            .expect("req");
        let (status, headers, body) = send(&f.state, req).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{name}: {value}");
        assert_ne!(headers[header::CONTENT_TYPE], "audio/mpeg");
        assert!(
            String::from_utf8_lossy(&body).contains("page 403"),
            "styled page"
        );
    }
    for (mode, dest) in [
        ("no-cors", "audio"),
        ("cors", "empty"),
        ("same-origin", "empty"),
    ] {
        let req = Request::get(format!("/a/{id}.mp3"))
            .header("sec-fetch-mode", mode)
            .header("sec-fetch-dest", dest)
            .header(header::RANGE, "bytes=0-9")
            .body(Body::empty())
            .expect("req");
        let (status, _, _) = send(&f.state, req).await;
        assert_eq!(
            status,
            StatusCode::PARTIAL_CONTENT,
            "player fetch {mode} {dest}"
        );
    }

    for bad in [
        "/a/..%2F..%2Fstats.sqlite",
        "/a/0123456789abcdef01234567.mp3",
        "/a/manifest.json",
        "/a/.mp3",
        &format!("/a/{}.mp3", id.to_uppercase()),
        &format!("/a/{id}.MP3"),
        &format!("/a/{id}"),
    ] {
        let (status, _, _) = send(&f.state, get(bad)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{bad}");
    }
}

#[tokio::test]
async fn hidden_quiz_audio_and_pages_stay_hidden_until_opened() {
    let f = fixture_multi().await;
    let id = manifest_of(&f, "secret").tracks[0].id.clone();
    assert!(f.library.audio_dir().join(format!("{id}.mp3")).is_file());
    for uri in [
        format!("/a/{id}.mp3"),
        "/api/quizzes/secret/manifest".to_owned(),
        "/secret/list.pdf".to_owned(),
    ] {
        let (status, _, _) = send(&f.state, get(&uri)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
    }
    let (_, _, list) = send(&f.state, get("/api/quizzes")).await;
    assert!(!String::from_utf8_lossy(&list).contains("secret"));

    let opened = REGISTRY.replace(r#""visibility":"hidden""#, r#""visibility":"public""#);
    std::fs::write(f.library.source_dir.join("quizzes.json"), opened).expect("write");
    f.library.publish_now("secret").await.expect("refresh");
    let (status, _, _) = send(&f.state, get(&format!("/a/{id}.mp3"))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(&f.state, get("/api/quizzes/secret/manifest")).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn old_clients_keep_working_through_the_old_endpoints() {
    let f = fixture_multi().await;
    let (status, headers, body) = send(&f.state, get("/api/manifest")).await;
    assert_eq!(status, StatusCode::OK);
    let m: Manifest = serde_json::from_slice(&body).expect("json");
    assert_eq!(m.version, manifest_of(&f, LEGACY_CODE).version);
    assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
    let etag = headers[header::ETAG].clone();
    let req = Request::get("/api/manifest")
        .header(header::IF_NONE_MATCH, etag)
        .body(Body::empty())
        .expect("req");
    let (status, _, _) = send(&f.state, req).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);

    // events without a quiz code are counted in the old quiz
    let track = m.tracks[0].id.clone();
    let batch = serde_json::json!({ "events": [
        { "type": "play", "id": event_id(1), "track": track },
        { "type": "complete", "id": event_id(2) },
    ]});
    let (status, _, _) = send(&f.state, post_json("/api/events", batch)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(totals(&f, LEGACY_CODE).await, (1, 1));
    assert_eq!(totals(&f, NEW).await, (0, 0));
}

#[tokio::test]
async fn old_endpoint_is_gone_when_the_old_quiz_is_removed() {
    let f = fixture_multi().await;
    web_fixture(&f);
    std::fs::write(
        f.library.source_dir.join("quizzes.json"),
        r#"{"quizzes":[{"code":"new-quiz","title":"Новая"}]}"#,
    )
    .expect("write");
    f.library.publish_now(NEW).await.expect("refresh");
    let (status, _, _) = send(&f.state, get("/api/manifest")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(&f.state, html("/prep")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = send(&f.state, html(&format!("/{LEGACY_CODE}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn quiz_list_and_manifests() {
    let f = fixture_multi().await;
    let (status, _, body) = send(&f.state, get("/api/quizzes")).await;
    assert_eq!(status, StatusCode::OK);
    let list: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let codes: Vec<&str> = list["quizzes"]
        .as_array()
        .expect("array")
        .iter()
        .map(|q| q["code"].as_str().expect("code"))
        .collect();
    assert_eq!(codes, [NEW, LEGACY_CODE]);
    assert_eq!(list["quizzes"][1]["finished"], true);
    assert_eq!(list["quizzes"][0]["tracks"], 2);
    assert_eq!(list["quizzes"][1]["works"], 2);

    let (status, headers, body) = send(&f.state, get("/api/quizzes/link/manifest")).await;
    assert_eq!(status, StatusCode::OK, "unlisted quizzes open by link");
    let v: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(v["quiz"]["title"], "По ссылке");
    assert_eq!(v["tracks"].as_array().expect("tracks").len(), 0);
    assert!(headers.contains_key(header::ETAG));

    let (status, headers, body) =
        send(&f.state, get(&format!("/api/quizzes/{NEW}/manifest"))).await;
    assert_eq!(status, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(v["quiz"]["code"], NEW);
    assert_eq!(v["quiz"]["finished"], false);
    assert_eq!(v["version"], manifest_of(&f, NEW).version.as_str());
    assert_eq!(v["blocks"].as_array().expect("blocks").len(), 2);
    let etag = headers[header::ETAG].to_str().expect("ascii").to_owned();

    let req = Request::get(format!("/api/quizzes/{NEW}/manifest"))
        .header(header::IF_NONE_MATCH, format!("\"x\", {etag}"))
        .body(Body::empty())
        .expect("req");
    let (status, _, _) = send(&f.state, req).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);

    // a new title alone must reach clients
    std::fs::write(
        f.library.source_dir.join("quizzes.json"),
        REGISTRY.replace("Мендельсон, Шуман, Берлиоз", "Новое название"),
    )
    .expect("write");
    f.library.publish_now(NEW).await.expect("refresh");
    let req = Request::get(format!("/api/quizzes/{NEW}/manifest"))
        .header(header::IF_NONE_MATCH, etag.clone())
        .body(Body::empty())
        .expect("req");
    let (status, headers, body) = send(&f.state, req).await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(headers[header::ETAG].to_str().expect("ascii"), etag);
    assert!(String::from_utf8_lossy(&body).contains("Новое название"));

    for missing in [
        "/api/quizzes/nope/manifest",
        "/api/quizzes/secret/manifest",
        "/api/quizzes/../manifest",
        "/api/quizzes/NEW-QUIZ/manifest",
        "/api/quizzes//manifest",
    ] {
        let (status, _, _) = send(&f.state, get(missing)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }
}

#[tokio::test]
async fn events_are_deduplicated_and_validated_per_quiz() {
    let f = fixture_multi().await;
    let new_track = manifest_of(&f, NEW).tracks[1].id.clone();
    let old_track = manifest_of(&f, LEGACY_CODE).tracks[0].id.clone();
    let secret_track = manifest_of(&f, "secret").tracks[0].id.clone();
    let batch = serde_json::json!({ "events": [
        { "type": "play", "id": event_id(1), "track": new_track, "quiz": NEW },
        { "type": "play", "id": event_id(2), "track": "000000000000000000000000", "quiz": NEW },
        { "type": "play", "id": event_id(3), "track": old_track, "quiz": NEW },
        { "type": "play", "id": event_id(4), "track": secret_track, "quiz": "secret" },
        { "type": "play", "id": event_id(5), "track": new_track, "quiz": "nope" },
        { "type": "complete", "id": event_id(6), "quiz": NEW },
        { "type": "complete", "id": event_id(7), "quiz": "link" },
        { "type": "complete", "id": event_id(8), "quiz": "" },
    ]});
    for _ in 0..2 {
        let (status, _, body) = send(&f.state, post_json("/api/events", batch.clone())).await;
        assert_eq!(status, StatusCode::OK);
        let ack: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(
            ack["ack"].as_array().expect("array").len(),
            8,
            "every id is acknowledged"
        );
    }
    assert_eq!(totals(&f, NEW).await, (1, 1));
    assert_eq!(totals(&f, LEGACY_CODE).await, (0, 0));
    assert_eq!(totals(&f, "secret").await, (0, 0));
    assert_eq!(
        totals(&f, "link").await,
        (0, 0),
        "a quiz without excerpts has no runs"
    );

    for bad in [
        serde_json::json!({ "events": [{ "type": "play", "id": "nope", "track": new_track }] }),
        serde_json::json!({ "x": 1 }),
        serde_json::json!({ "events": [{ "type": "skip", "id": event_id(9) }] }),
        serde_json::json!({ "events": [{ "type": "play", "id": event_id(9), "track": 5 }] }),
        serde_json::json!({ "events": [{ "type": "play", "id": event_id(9), "track": new_track, "quiz": 7 }] }),
        serde_json::json!({ "events": "all" }),
    ] {
        let (status, _, _) = send(&f.state, post_json("/api/events", bad.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    }
    let (status, _, body) = send(
        &f.state,
        post_json("/api/events", serde_json::json!({ "events": [] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(String::from_utf8_lossy(&body), r#"{"ack":[]}"#);
    let many: Vec<_> = (0..201)
        .map(|i| serde_json::json!({ "type": "complete", "id": event_id(1000 + i) }))
        .collect();
    let (status, _, _) = send(
        &f.state,
        post_json("/api/events", serde_json::json!({ "events": many })),
    )
    .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    let req = Request::post("/api/events")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(vec![b' '; 40 * 1024]))
        .expect("req");
    let (status, _, _) = send(&f.state, req).await;
    assert!(
        status == StatusCode::PAYLOAD_TOO_LARGE || status == StatusCode::BAD_REQUEST,
        "{status}"
    );
}

#[tokio::test]
async fn the_same_event_id_from_two_quizzes_counts_once() {
    let f = fixture_multi().await;
    let new_track = manifest_of(&f, NEW).tracks[0].id.clone();
    let old_track = manifest_of(&f, LEGACY_CODE).tracks[0].id.clone();
    let batch = serde_json::json!({ "events": [
        { "type": "play", "id": event_id(1), "track": new_track, "quiz": NEW },
        { "type": "play", "id": event_id(1).to_uppercase(), "track": old_track, "quiz": LEGACY_CODE },
    ]});
    send(&f.state, post_json("/api/events", batch)).await;
    assert_eq!(totals(&f, NEW).await.0 + totals(&f, LEGACY_CODE).await.0, 1);
}

#[tokio::test]
async fn replacing_the_set_archives_removed_tracks() {
    let f = fixture().await;
    f.library.publish_now(LEGACY_CODE).await.expect("publish");
    let old = manifest_of(&f, LEGACY_CODE);
    let removed = old.tracks[2].id.clone();
    let batch = serde_json::json!({ "events": [
        { "type": "play", "id": event_id(1), "track": removed },
    ]});
    send(&f.state, post_json("/api/events", batch)).await;

    std::fs::remove_file(f.library.source_dir.join("03. Шуберт - Липа.mp3")).expect("remove");
    tone(
        &f.library.source_dir.join("03. Шуберт - Шарманщик.mp3"),
        880,
        0.3,
        "new",
    );
    f.library.publish_now(LEGACY_CODE).await.expect("republish");
    let new = manifest_of(&f, LEGACY_CODE);
    assert_ne!(new.version, old.version);
    assert_eq!(new.tracks.len(), 3);
    assert!(!new.contains(&removed));
    let archived: i64 = f
        .state
        .db
        .call(move |c| {
            Ok(c.query_row(
                "SELECT count FROM archived_plays WHERE quiz = ?1 AND track_id = ?2",
                [LEGACY_CODE, removed.as_str()],
                |r| r.get(0),
            )?)
        })
        .await
        .expect("archived row");
    assert_eq!(archived, 1);
}

#[tokio::test]
async fn audio_shared_by_two_quizzes_survives_a_change_in_one() {
    let f = fixture_multi().await;
    let shared = f
        .library
        .source_dir
        .join("link")
        .join("01. Шуман - Карнавал.mp3");
    std::fs::create_dir_all(f.library.source_dir.join("link")).expect("mkdir");
    std::fs::copy(
        f.library
            .source_dir
            .join(NEW)
            .join("02. Шуман - Карнавал.mp3"),
        &shared,
    )
    .expect("copy");
    f.library.publish_now("link").await.expect("publish");
    let id = manifest_of(&f, "link").tracks[0].id.clone();
    assert!(manifest_of(&f, NEW).contains(&id));

    // the new quiz drops the file twice, so even the kept previous set no longer has it
    std::fs::remove_file(
        f.library
            .source_dir
            .join(NEW)
            .join("02. Шуман - Карнавал.mp3"),
    )
    .expect("rm");
    f.library.publish_now(NEW).await.expect("publish");
    tone(
        &f.library
            .source_dir
            .join(NEW)
            .join("03. Берлиоз - Гарольд.mp3"),
        810,
        0.3,
        "h",
    );
    f.library.publish_now(NEW).await.expect("publish");
    assert!(!manifest_of(&f, NEW).contains(&id));
    assert!(f.library.audio_dir().join(format!("{id}.mp3")).is_file());
    let (status, _, _) = send(&f.state, get(&format!("/a/{id}.mp3"))).await;
    assert_eq!(status, StatusCode::OK);

    std::fs::remove_file(&shared).expect("rm");
    tone(
        &f.library.source_dir.join("link").join("01. X - Y.mp3"),
        900,
        0.3,
        "y",
    );
    f.library.publish_now("link").await.expect("publish");
    tone(
        &f.library.source_dir.join("link").join("02. X - Z.mp3"),
        950,
        0.3,
        "z",
    );
    f.library.publish_now("link").await.expect("publish");
    assert!(!f.library.audio_dir().join(format!("{id}.mp3")).exists());
}

#[tokio::test]
async fn emptying_a_folder_keeps_the_last_set() {
    let f = fixture_multi().await;
    let before = manifest_of(&f, NEW);
    std::fs::remove_dir_all(f.library.source_dir.join(NEW)).expect("rm");
    f.library.publish_now(NEW).await.expect("publish");
    assert_eq!(manifest_of(&f, NEW).version, before.version);
}

#[tokio::test]
async fn a_broken_quiz_list_keeps_the_previous_one_and_is_reported_once() {
    let f = fixture_multi().await;
    let list = f.library.source_dir.join("quizzes.json");
    for broken in [
        "{ not json",
        r#"{"quizzes":[{"code":"prep","title":"x"}]}"#,
        r#"{"quizzes":[{"code":"a","title":"x"},{"code":"a","title":"y"}]}"#,
    ] {
        std::fs::write(&list, broken).expect("write");
        f.library.publish_now(NEW).await.expect("publish");
        f.library.publish_now(NEW).await.expect("publish");
        assert_eq!(f.state.site.load().quizzes.len(), 4, "{broken}");
    }
    let msgs = outbox(&f).await;
    let reports: Vec<&String> = msgs
        .iter()
        .filter(|m| m.contains("список викторин не принят"))
        .collect();
    assert_eq!(reports.len(), 3, "one message per distinct error");
    assert!(reports[1].contains("занят адресом"));

    std::fs::write(&list, REGISTRY).expect("write");
    f.library.publish_now(NEW).await.expect("publish");
    std::fs::write(&list, "{ not json").expect("write");
    f.library.publish_now(NEW).await.expect("publish");
    let again = outbox(&f)
        .await
        .iter()
        .filter(|m| m.contains("не принят"))
        .count();
    assert_eq!(again, 4, "the same error after a fix is reported again");

    // a missing list falls back to the old quiz alone
    std::fs::remove_file(&list).expect("rm");
    f.library.publish_now(LEGACY_CODE).await.expect("publish");
    let site = f.state.site.load();
    assert_eq!(site.quizzes.len(), 1);
    assert_eq!(site.quizzes[0].info.code, LEGACY_CODE);
    assert_eq!(
        site.quizzes[0].manifest.tracks.len(),
        3,
        "folder of the old quiz still used"
    );
}

#[tokio::test]
async fn a_broken_quiz_list_at_start_serves_the_old_quiz() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("library")).expect("mkdir");
    std::fs::write(root.join("library/quizzes.json"), "]").expect("write");
    let f = build(root, dir);
    assert!(!f.library.load_published().await);
    assert!(f.state.site.load().get(LEGACY_CODE).is_some());
}

#[tokio::test]
async fn the_scan_loop_picks_up_new_quizzes_and_files() {
    let f = fixture_multi().await;
    let cancel = CancellationToken::new();
    let task = tokio::spawn(Arc::clone(&f.library).run(Duration::from_millis(50), cancel.clone()));
    tone(
        &f.library
            .source_dir
            .join("later")
            .join("01. Бах - Ария.mp3"),
        300,
        0.3,
        "a",
    );
    let with_later = REGISTRY.replace(
        r#"{"code":"link""#,
        r#"{"code":"later","title":"Позже"},{"code":"link""#,
    );
    std::fs::write(f.library.source_dir.join("quizzes.json"), with_later).expect("write");
    let mut found = false;
    for _ in 0..200 {
        if f.state
            .site
            .load()
            .get("later")
            .is_some_and(|q| q.manifest.tracks.len() == 1)
        {
            found = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    cancel.cancel();
    task.await.expect("loop ends");
    assert!(found, "new quiz published by the loop");
    let codes: Vec<String> = f
        .state
        .site
        .load()
        .quizzes
        .iter()
        .map(|q| q.info.code.clone())
        .collect();
    assert_eq!(codes, [NEW, LEGACY_CODE, "later", "link", "secret"]);
}

#[tokio::test]
async fn requests_through_a_unix_socket_proxy_are_accepted() {
    let f = fixture_multi().await;
    let track = manifest_of(&f, LEGACY_CODE).tracks[0].id.clone();
    let req = Request::post("/api/events")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-forwarded-for", "198.51.100.7")
        .body(Body::from(
            serde_json::json!({ "events": [
                { "type": "play", "id": event_id(1), "track": track },
            ]})
            .to_string(),
        ))
        .expect("request");
    let res = router(f.state.clone())
        .oneshot(req)
        .await
        .expect("infallible");
    assert_eq!(res.status(), StatusCode::OK);
    let res = router(f.state.clone())
        .oneshot(get("/api/health"))
        .await
        .expect("infallible");
    assert_eq!(res.status(), StatusCode::OK);
}

fn web_fixture(f: &Fixture) {
    let errors = f.state.web_dir.join("errors");
    std::fs::create_dir_all(&errors).expect("mkdir");
    std::fs::write(
        f.state.web_dir.join("index.html"),
        "<!doctype html><html><head><title>MahiEar</title><style>.x{}</style></head><body>shell<!--about-->static<!--/about--></body></html>",
    )
    .expect("write");
    for code in [400, 403, 404, 429, 500, 503] {
        std::fs::write(
            errors.join(format!("{code}.html")),
            format!("<p>page {code}</p>"),
        )
        .expect("write");
    }
}

fn html(uri: &str) -> Request<Body> {
    Request::get(uri)
        .header(header::ACCEPT, "text/html")
        .body(Body::empty())
        .expect("request")
}

#[tokio::test]
async fn app_routes_get_200_and_unknown_addresses_get_404() {
    let f = fixture_multi().await;
    web_fixture(&f);
    let track = manifest_of(&f, NEW).tracks[0].id.clone();
    for ok in [
        "/".to_owned(),
        "/settings".into(),
        "/data".into(),
        "/order".into(),
        format!("/{NEW}"),
        format!("/{NEW}/"),
        format!("/{NEW}/prep"),
        format!("/{NEW}/prep/selective/"),
        format!("/{NEW}/prep/random/result"),
        format!("/{NEW}/select"),
        format!("/{NEW}/playlist"),
        format!("/{NEW}/playlist/{track}"),
        format!("/{NEW}/stats"),
        "/link".into(),
        "/link/playlist".into(),
    ] {
        let (status, headers, body) = send(&f.state, html(&ok)).await;
        assert_eq!(status, StatusCode::OK, "{ok}");
        assert!(String::from_utf8_lossy(&body).contains("shell"), "{ok}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
    }
    for unknown in [
        "/wdsf".to_owned(),
        "/secret".into(),
        "/secret/playlist".into(),
        format!("/{NEW}/prep/123"),
        format!("/{NEW}/playlist/abc"),
        format!("/{NEW}/playlist/0123456789abcdef01234567"),
        format!("/{LEGACY_CODE}/playlist/{track}"),
        "/some/deep/link".into(),
        format!("/{NEW}/settings"),
        "/order/extra".into(),
    ] {
        let (status, _, body) = send(&f.state, html(&unknown)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{unknown}");
        let page = String::from_utf8_lossy(&body);
        assert!(page.contains("shell"), "{unknown} renders the app page");
        assert!(page.contains("Страница не найдена"), "{unknown}");
    }
    for missing in ["/assets/gone-123.js", "/nope.png", "/errors/999.html"] {
        let (status, _, body) = send(&f.state, get(missing)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
        assert!(
            String::from_utf8_lossy(&body).contains("page 404"),
            "{missing} is not the main page"
        );
    }
    let (status, _, body) = send(&f.state, get("/api/unknown")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(!String::from_utf8_lossy(&body).contains("shell"));
}

#[tokio::test]
async fn old_addresses_move_permanently_into_the_old_quiz() {
    let f = fixture_multi().await;
    web_fixture(&f);
    let track = manifest_of(&f, LEGACY_CODE).tracks[0].id.clone();
    for (from, to) in [
        ("/prep".to_owned(), format!("/{LEGACY_CODE}/prep")),
        ("/prep/".to_owned(), format!("/{LEGACY_CODE}/prep")),
        (
            "/prep/random/result".to_owned(),
            format!("/{LEGACY_CODE}/prep/random/result"),
        ),
        ("/select".to_owned(), format!("/{LEGACY_CODE}/select")),
        ("/playlist".to_owned(), format!("/{LEGACY_CODE}/playlist")),
        (
            format!("/playlist/{track}"),
            format!("/{LEGACY_CODE}/playlist/{track}"),
        ),
        ("/stats".to_owned(), format!("/{LEGACY_CODE}/stats")),
    ] {
        let (status, headers, _) = send(&f.state, html(&from)).await;
        assert_eq!(status, StatusCode::MOVED_PERMANENTLY, "{from}");
        assert_eq!(headers[header::LOCATION], to.as_str(), "{from}");
        let (status, _, _) = send(&f.state, html(&to)).await;
        assert_eq!(status, StatusCode::OK, "{to}");
    }
    // the global pages did not move
    for p in ["/settings", "/data", "/order", "/"] {
        let (status, _, _) = send(&f.state, html(p)).await;
        assert_eq!(status, StatusCode::OK, "{p}");
    }
}

#[tokio::test]
async fn browser_errors_get_styled_pages_with_real_codes() {
    let f = fixture_multi().await;
    web_fixture(&f);
    let req = Request::post("/settings")
        .header(header::ACCEPT, "text/html")
        .body(Body::empty())
        .expect("req");
    let (status, headers, body) = send(&f.state, req).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert!(String::from_utf8_lossy(&body).contains("page 400"));
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .expect("ascii")
            .starts_with("text/html")
    );
}

#[tokio::test]
async fn pages_carry_their_own_text_and_previews_never_name_excerpts_in_prep() {
    let f = fixture_multi().await;
    web_fixture(&f);
    let (status, headers, body) = send(&f.state, html(&format!("/{NEW}/playlist"))).await;
    assert_eq!(status, StatusCode::OK);
    let page = String::from_utf8_lossy(&body);
    for needle in [
        r#"property="og:title" content="Плейлист · MahiEar · Мендельсон, Шуман, Берлиоз""#,
        r#"property="og:url" content="https://ear.example/new-quiz/playlist""#,
        r#"property="og:image" content="https://ear.example/og-image.png""#,
        r#"name="twitter:card" content="summary_large_image""#,
        r#"rel="canonical" href="https://ear.example/new-quiz/playlist""#,
        "Сон в летнюю ночь",
        "/new-quiz/list.pdf",
    ] {
        assert!(page.contains(needle), "{needle}");
    }
    assert!(!page.contains("static"), "the static text is replaced");
    let csp = headers[header::CONTENT_SECURITY_POLICY]
        .to_str()
        .expect("ascii");
    assert!(
        csp.contains("'sha256-"),
        "inline style allowed by hash: {csp}"
    );
    assert!(!csp.contains("unsafe-inline"));

    let (_, _, body) = send(&f.state, html("/")).await;
    let page = String::from_utf8_lossy(&body);
    assert!(page.contains(r#"href="/new-quiz""#) && page.contains("Вебер и Шуберт"));
    assert!(!page.contains("По ссылке") && !page.contains("Скрытая"));

    for code in [NEW, LEGACY_CODE] {
        for p in ["prep", "prep/selective", "prep/result", "stats"] {
            let uri = format!("/{code}/{p}");
            let (_, headers, body) = send(&f.state, html(&uri)).await;
            let page = String::from_utf8_lossy(&body);
            for t in manifest_of(&f, code).tracks.iter() {
                assert!(!page.contains(&t.work), "{uri} leaks a title");
                assert!(!page.contains(&t.id), "{uri} leaks an id");
            }
            assert!(page.contains("noindex"));
            assert_eq!(headers["x-robots-tag"], "noindex");
        }
    }

    let (_, headers, _) = send(&f.state, html("/link")).await;
    assert_eq!(
        headers["x-robots-tag"], "noindex",
        "unlisted quizzes are not indexed"
    );

    let (status, headers, body) = send(&f.state, html("/wdsf")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(headers["x-robots-tag"], "noindex");
    assert!(String::from_utf8_lossy(&body).contains("Страница не найдена"));
}

#[tokio::test]
async fn sitemap_and_llms_follow_the_quiz_list() {
    let f = fixture_multi().await;
    let (status, headers, body) = send(&f.state, get("/sitemap.xml")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers[header::CONTENT_TYPE]
            .to_str()
            .expect("ascii")
            .contains("xml")
    );
    let s = String::from_utf8_lossy(&body);
    assert!(s.contains("https://ear.example/new-quiz/playlist"));
    assert!(s.contains("https://ear.example/weber-schubert/select"));
    assert!(!s.contains("/link") && !s.contains("/secret"));
    let (_, _, body) = send(&f.state, get("/llms.txt")).await;
    let l = String::from_utf8_lossy(&body);
    assert!(l.contains("## Мендельсон, Шуман, Берлиоз"));
    assert!(l.contains("Шуман – «Карнавал»"));
    assert!(!l.contains("Скрытая"));
}

#[tokio::test]
async fn excerpt_lists_download_as_pdf() {
    let f = fixture_multi().await;
    let (status, headers, body) = send(&f.state, get(&format!("/{LEGACY_CODE}/list.pdf"))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.starts_with(b"%PDF-"));
    assert_eq!(headers[header::CONTENT_TYPE], "application/pdf");
    let disposition = headers[header::CONTENT_DISPOSITION]
        .to_str()
        .expect("ascii");
    assert!(
        disposition.starts_with("attachment;"),
        "download, not inline: {disposition}"
    );
    assert!(disposition.contains("filename=\"mahiear-weber-schubert.pdf\""));
    assert!(disposition.contains("filename*=UTF-8''MahiEar%20%E2%80%93%20"));
    assert!(!headers.contains_key("x-robots-tag"));
    let etag = headers[header::ETAG].clone();

    let req = Request::get(format!("/{LEGACY_CODE}/list.pdf"))
        .header(header::IF_NONE_MATCH, etag.clone())
        .body(Body::empty())
        .expect("req");
    let (status, _, _) = send(&f.state, req).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    let (_, _, again) = send(&f.state, get(&format!("/{LEGACY_CODE}/list.pdf"))).await;
    assert_eq!(again, body, "served from the cache");

    let (status, headers, body) = send(&f.state, get("/link/list.pdf")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "an empty unlisted quiz still has a list"
    );
    assert!(body.starts_with(b"%PDF-"));
    assert_eq!(headers["x-robots-tag"], "noindex");

    for missing in [
        "/secret/list.pdf",
        "/nope/list.pdf",
        "/prep/list.pdf",
        "/assets/list.pdf",
    ] {
        let (status, _, _) = send(&f.state, get(missing)).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    }

    // a new set gives a new file
    tone(
        &f.library
            .source_dir
            .join(LEGACY_CODE)
            .join("04. Шуберт - Форель.mp3"),
        990,
        0.3,
        "f",
    );
    f.library.publish_now(LEGACY_CODE).await.expect("publish");
    let (_, headers, _) = send(&f.state, get(&format!("/{LEGACY_CODE}/list.pdf"))).await;
    assert_ne!(headers[header::ETAG], etag);
}

#[tokio::test]
async fn reports_run_per_quiz_and_skip_hidden_ones() {
    let f = fixture_multi().await;
    let cancel = CancellationToken::new();
    let task = tokio::spawn(report::run_reports(
        Arc::clone(&f.state.db),
        Arc::clone(&f.state.site),
        Notifier::new(Arc::clone(&f.state.db)),
        Schedule {
            at: jiff::civil::Time::constant(21, 0, 0, 0),
            tz: jiff::tz::TimeZone::get("Europe/Moscow").expect("tzdb"),
        },
        cancel.clone(),
    ));
    let clock = |code: &'static str| {
        let db = Arc::clone(&f.state.db);
        async move {
            db.call(move |c| db::last_report_at(c, code))
                .await
                .expect("db")
        }
    };
    for _ in 0..100 {
        if clock(NEW).await.is_some() && clock("link").await.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    cancel.cancel();
    task.await.expect("report loop ends");
    assert!(clock(NEW).await.is_some());
    assert!(clock(LEGACY_CODE).await.is_some());
    assert!(clock("link").await.is_some());
    assert!(
        clock("secret").await.is_none(),
        "hidden quizzes get no reports"
    );

    let track = manifest_of(&f, NEW).tracks[0].id.clone();
    let batch = serde_json::json!({ "events": [
        { "type": "play", "id": event_id(1), "track": track, "quiz": NEW },
    ]});
    send(&f.state, post_json("/api/events", batch)).await;
    for code in [NEW, LEGACY_CODE] {
        f.state
            .db
            .call(move |c| {
                let now = db::last_report_at(c, code)?.unwrap_or(0) + 86_400;
                db::close_report_period(c, code, now, false, |d| {
                    vec![format!("{code}: {}", d.changes.len())]
                })
            })
            .await
            .expect("db");
    }
    let msgs = outbox(&f).await;
    assert!(msgs.contains(&format!("{NEW}: 1")), "{msgs:?}");
    assert!(msgs.contains(&format!("{LEGACY_CODE}: 0")), "{msgs:?}");
}

fn restrict_new(f: &Fixture) {
    let mut site = (*f.state.site.load_full()).clone();
    for q in &mut site.quizzes {
        if q.info.code == NEW {
            q.info.access = mahiear_server::quiz::Access::Telegram;
        }
    }
    f.state.site.store(Arc::new(site));
}

// a signed-in browser for Telegram user `user`, made the way the bot and the poll make it
async fn sign_in(f: &Fixture, user: i64, n: u32, grant: bool) -> String {
    use mahiear_server::access;
    let (code, secret, token) = (
        format!("{n:0>22}"),
        format!("{n:0>43}"),
        format!("t{n:0>42}"),
    );
    let t = token.clone();
    f.state
        .db
        .call(move |c| {
            let u = access::TgUser {
                id: user,
                first_name: "Анна".into(),
                last_name: None,
                username: Some(format!("user{user}")),
            };
            access::upsert_user(c, &u, 1)?;
            if grant {
                access::grant(c, user, NEW, 1)?;
            }
            let now = mahiear_server::library::unix_now();
            access::create_login(c, &code, &secret, "Chrome, Android", Some(NEW), now)?;
            let l = access::open_login(c, &code, user, now)?.expect("login");
            access::decide_login(c, l.id, user, true, now)?;
            access::poll_login(c, &secret, &t, now)
        })
        .await
        .expect("db");
    format!("{}={token}", access::SESSION_COOKIE)
}

fn with_cookie(mut req: Request<Body>, cookie: &str) -> Request<Body> {
    req.headers_mut()
        .insert(header::COOKIE, cookie.parse().expect("header"));
    req
}

#[tokio::test]
async fn restricted_quizzes_play_only_for_people_with_access() {
    let f = fixture_multi().await;
    web_fixture(&f);
    restrict_new(&f);
    let id = manifest_of(&f, NEW).tracks[0].id.clone();
    let legacy_id = manifest_of(&f, LEGACY_CODE).tracks[0].id.clone();

    let (_, _, body) = send(&f.state, get("/api/quizzes")).await;
    let list: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let new = list["quizzes"]
        .as_array()
        .expect("list")
        .iter()
        .find(|q| q["code"] == NEW)
        .expect("listed");
    assert_eq!(new["restricted"], true);
    assert_eq!(new["tracks"], 2);
    let (status, _, body) = send(&f.state, get(&format!("/api/quizzes/{NEW}/manifest"))).await;
    assert_eq!(status, StatusCode::OK);
    let m: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(m["quiz"]["restricted"], true);
    assert_eq!(m["tracks"].as_array().expect("tracks").len(), 2);
    let (status, _, _) = send(&f.state, get(&format!("/{NEW}/list.pdf"))).await;
    assert_eq!(status, StatusCode::OK);

    let (status, headers, _) = send(&f.state, get(&format!("/a/{id}.mp3"))).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let (status, _, _) = send(&f.state, get(&format!("/a/{legacy_id}.mp3"))).await;
    assert_eq!(status, StatusCode::OK);

    let stranger = sign_in(&f, 7, 1, false).await;
    let (status, _, _) = send(
        &f.state,
        with_cookie(get(&format!("/a/{id}.mp3")), &stranger),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let member = sign_in(&f, 8, 2, true).await;
    let (status, headers, _) =
        send(&f.state, with_cookie(get(&format!("/a/{id}.mp3")), &member)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-cache");
    let forged = format!(
        "{}={}",
        mahiear_server::access::SESSION_COOKIE,
        "x".repeat(43)
    );
    let (status, _, _) = send(&f.state, with_cookie(get(&format!("/a/{id}.mp3")), &forged)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // listens of a restricted quiz count only with access
    let play = |n: u32| serde_json::json!({ "events": [{ "type": "play", "id": event_id(n), "track": id, "quiz": NEW }] });
    send(&f.state, post_json("/api/events", play(1))).await;
    send(
        &f.state,
        with_cookie(post_json("/api/events", play(2)), &stranger),
    )
    .await;
    send(
        &f.state,
        with_cookie(post_json("/api/events", play(3)), &member),
    )
    .await;
    assert_eq!(totals(&f, NEW).await.0, 1);
}

#[tokio::test]
async fn accounts_sessions_and_one_player_at_a_time() {
    let f = fixture_multi().await;
    restrict_new(&f);

    let (status, headers, body) = send(&f.state, get("/api/me")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(me["user"], serde_json::Value::Null);
    assert_eq!(me["login"], false);

    // no bot configured: login cannot start
    let (status, _, _) = send(
        &f.state,
        post_json("/api/auth/start", serde_json::json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let mut cross = post_json("/api/auth/start", serde_json::json!({}));
    cross
        .headers_mut()
        .insert("sec-fetch-site", "cross-site".parse().expect("header"));
    let (status, _, _) = send(&f.state, cross).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, _, body) = send(&f.state, post_json("/api/auth/poll", serde_json::json!({}))).await;
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).expect("json")["state"],
        "expired"
    );

    let phone = sign_in(&f, 8, 1, true).await;
    let pc = sign_in(&f, 8, 2, false).await;
    let (_, headers, body) = send(&f.state, with_cookie(get("/api/me"), &phone)).await;
    let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(me["user"]["name"], "Анна");
    assert_eq!(me["access"][NEW], "granted");
    assert_eq!(me["sessions"].as_array().expect("list").len(), 2);
    let cookie = headers[header::SET_COOKIE].to_str().expect("ascii");
    assert!(cookie.contains("HttpOnly") && cookie.contains("Secure"));

    let claim = || {
        post_json(
            "/api/play",
            serde_json::json!({ "action": "claim", "quiz": NEW }),
        )
    };
    let release = || {
        post_json(
            "/api/play",
            serde_json::json!({ "action": "release", "quiz": NEW }),
        )
    };
    let ok = |b: &[u8]| serde_json::from_slice::<serde_json::Value>(b).expect("json")["ok"].clone();
    let (status, _, _) = send(&f.state, claim()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (_, _, body) = send(&f.state, with_cookie(claim(), &phone)).await;
    assert_eq!(ok(&body), true);
    let (_, _, body) = send(&f.state, with_cookie(claim(), &pc)).await;
    let v: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(v["ok"], false);
    assert_eq!(v["device"], "Chrome, Android");
    send(&f.state, with_cookie(release(), &phone)).await;
    let (_, _, body) = send(&f.state, with_cookie(claim(), &pc)).await;
    assert_eq!(ok(&body), true);

    // a third and fourth device push out the oldest one
    let third = sign_in(&f, 8, 3, false).await;
    let fourth = sign_in(&f, 8, 4, false).await;
    let (_, _, body) = send(&f.state, with_cookie(get("/api/me"), &phone)).await;
    let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(me["user"], serde_json::Value::Null);
    let (_, _, body) = send(&f.state, with_cookie(get("/api/me"), &fourth)).await;
    let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
    let sessions = me["sessions"].as_array().expect("list").clone();
    assert_eq!(sessions.len(), 3);
    let other = sessions
        .iter()
        .find(|s| s["current"] == false)
        .expect("other device")["id"]
        .as_i64()
        .expect("id");

    let logout = |target: serde_json::Value| {
        post_json("/api/auth/logout", serde_json::json!({ "target": target }))
    };
    let (status, _, _) = send(
        &f.state,
        with_cookie(logout(serde_json::json!(other)), &fourth),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, headers, _) = send(
        &f.state,
        with_cookie(logout(serde_json::json!("current")), &fourth),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(
        headers[header::SET_COOKIE]
            .to_str()
            .expect("ascii")
            .contains("Max-Age=0")
    );
    let (_, _, body) = send(&f.state, with_cookie(get("/api/me"), &fourth)).await;
    let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(me["user"], serde_json::Value::Null);
    let mut alive = None;
    for c in [&pc, &third] {
        let (_, _, body) = send(&f.state, with_cookie(get("/api/me"), c)).await;
        let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
        if me["user"] != serde_json::Value::Null {
            assert!(alive.is_none(), "only one device is left");
            alive = Some(c.clone());
        }
    }
    let alive = alive.expect("one device is left");
    let (status, _, _) = send(
        &f.state,
        with_cookie(logout(serde_json::json!("all")), &alive),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    for c in [&pc, &third] {
        let (_, _, body) = send(&f.state, with_cookie(get("/api/me"), c)).await;
        let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(me["user"], serde_json::Value::Null);
    }
}

#[tokio::test]
async fn the_admin_opens_every_closed_quiz_without_a_grant() {
    let mut f = fixture_multi().await;
    web_fixture(&f);
    restrict_new(&f);
    f.state.admin = Some(77);
    let id = manifest_of(&f, NEW).tracks[0].id.clone();
    let admin = sign_in(&f, 77, 1, false).await;
    let (status, _, _) = send(&f.state, with_cookie(get(&format!("/a/{id}.mp3")), &admin)).await;
    assert_eq!(status, StatusCode::OK);
    let (_, _, body) = send(&f.state, with_cookie(get("/api/me"), &admin)).await;
    let me: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(me["access"][NEW], "granted");
    let (_, _, body) = send(
        &f.state,
        with_cookie(
            post_json("/api/access/request", serde_json::json!({ "quiz": NEW })),
            &admin,
        ),
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(v["state"], "granted");
    let (_, _, body) = send(
        &f.state,
        with_cookie(
            post_json(
                "/api/play",
                serde_json::json!({ "action": "claim", "quiz": NEW }),
            ),
            &admin,
        ),
    )
    .await;
    let v: serde_json::Value = serde_json::from_slice(&body).expect("json");
    assert_eq!(v["ok"], true);
    let other = sign_in(&f, 78, 2, false).await;
    let (status, _, _) = send(&f.state, with_cookie(get(&format!("/a/{id}.mp3")), &other)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
