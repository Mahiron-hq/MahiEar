use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use arc_swap::ArcSwap;
use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::routing::post;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use mahiear_server::access::{self, Poll, State as AccessState};
use mahiear_server::bot::Bot;
use mahiear_server::catalog::{Manifest, Track};
use mahiear_server::config::AccessBot;
use mahiear_server::db::Db;
use mahiear_server::library::unix_now;
use mahiear_server::quiz::{Access, Cadence, Quiz, QuizInfo, Site, Visibility};

const ADMIN: i64 = 99;
const ANNA: i64 = 10;
const QUIZ: &str = "closed-quiz";

#[derive(Default)]
struct Telegram {
    calls: Mutex<Vec<(String, Value)>>,
    updates: Mutex<VecDeque<Value>>,
    next_update: Mutex<i64>,
}

async fn api(
    State(tg): State<Arc<Telegram>>,
    Path((_bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> Json<Value> {
    if let Ok(mut calls) = tg.calls.lock() {
        calls.push((method.clone(), body));
    }
    let result = match method.as_str() {
        "getMe" => {
            json!({ "id": 1, "is_bot": true, "first_name": "Test", "username": "test_access_bot" })
        }
        "getUpdates" => {
            let next = tg.updates.lock().ok().and_then(|mut q| q.pop_front());
            match next {
                Some(u) => json!([u]),
                None => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    json!([])
                }
            }
        }
        "sendMessage" => json!({ "message_id": 500 }),
        _ => json!(true),
    };
    Json(json!({ "ok": true, "result": result }))
}

struct Harness {
    tg: Arc<Telegram>,
    db: Arc<Db>,
    bot: Bot,
    cancel: CancellationToken,
}

impl Harness {
    async fn new() -> Self {
        let tg = Arc::new(Telegram::default());
        let app = Router::new()
            .route("/{bot}/{method}", post(api))
            .with_state(Arc::clone(&tg));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let db = Db::open_in_memory().expect("db");
        let site = Arc::new(ArcSwap::from_pointee(Site {
            quizzes: vec![Quiz {
                info: QuizInfo {
                    code: QUIZ.into(),
                    title: "Мендельсон, Шуман, Берлиоз".into(),
                    visibility: Visibility::Public,
                    finished: false,
                    report: Cadence::Daily,
                    access: Access::Telegram,
                },
                manifest: Arc::new(Manifest::new(vec![Track {
                    id: "a".repeat(24),
                    composer: "Шуман".into(),
                    work: "Карнавал".into(),
                    part: None,
                    section: None,
                    duration: 30.0,
                    gain: 0.0,
                }])),
            }],
        }));
        let cfg = AccessBot {
            token: "1:test".into(),
            admin_id: ADMIN,
            api_base: format!("http://{addr}"),
            proxy: None,
        };
        let bot = Bot::new(
            &cfg,
            Arc::clone(&db),
            site,
            jiff::tz::TimeZone::UTC,
            Some("https://ear.example".into()),
            Arc::new(access::Playback::default()),
        )
        .expect("bot");
        let cancel = CancellationToken::new();
        tokio::spawn(bot.clone().run(cancel.clone()));
        let h = Self {
            tg,
            db,
            bot,
            cancel,
        };
        for _ in 0..200 {
            if h.tg
                .calls
                .lock()
                .expect("lock")
                .iter()
                .any(|(m, _)| m == "getUpdates")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        h
    }

    fn push(&self, mut update: Value) {
        let id = {
            let mut n = self.tg.next_update.lock().expect("lock");
            *n += 1;
            *n
        };
        update["update_id"] = json!(id);
        self.tg.updates.lock().expect("lock").push_back(update);
    }

    fn message(&self, from: i64, username: &str, text: &str) {
        self.push(json!({
            "message": {
                "message_id": 1,
                "chat": { "id": from, "type": "private" },
                "from": { "id": from, "is_bot": false, "first_name": "Имя", "username": username },
                "text": text,
            }
        }));
    }

    fn press(&self, from: i64, username: &str, data: &str) {
        self.push(json!({
            "callback_query": {
                "id": "cb",
                "from": { "id": from, "is_bot": false, "first_name": "Имя", "username": username },
                "message": { "message_id": 7, "chat": { "id": from, "type": "private" } },
                "data": data,
            }
        }));
    }

    // waits for a matching call and takes it off the list
    async fn wait(&self, method: &str, pred: impl Fn(&Value) -> bool) -> Value {
        self.wait_for(method, "", pred).await
    }

    async fn wait_for(&self, method: &str, label: &str, pred: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            {
                let mut calls = self.tg.calls.lock().expect("lock");
                if let Some(i) = calls.iter().position(|(m, b)| m == method && pred(b)) {
                    return calls.remove(i).1;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let calls = self.tg.calls.lock().expect("lock");
        let seen: Vec<_> = calls.iter().filter(|(m, _)| m != "getUpdates").collect();
        panic!("no {method} call ({label}); calls: {seen:?}");
    }

    async fn sent_to(&self, chat: i64, text: &str) -> Value {
        self.wait_for("sendMessage", &format!("{chat}: {text}"), |b| {
            b["chat_id"] == chat && b["text"].as_str().is_some_and(|t| t.contains(text))
        })
        .await
    }

    async fn state(&self, user: i64) -> Option<AccessState> {
        self.db
            .call(move |c| Ok(access::states(c, user)?.get(QUIZ).copied()))
            .await
            .expect("db")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

fn button(body: &Value, prefix: &str) -> String {
    body["reply_markup"]["inline_keyboard"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|row| row.as_array().into_iter().flatten())
        .filter_map(|b| b["callback_data"].as_str())
        .find(|d| d.starts_with(prefix))
        .unwrap_or_else(|| panic!("no {prefix} button in {body}"))
        .to_owned()
}

#[tokio::test]
async fn sets_up_its_profile_and_admin_commands() {
    let h = Harness::new().await;
    assert_eq!(h.bot.username().as_deref(), Some("test_access_bot"));
    let calls = h.tg.calls.lock().expect("lock").clone();
    let admin_menu = calls
        .iter()
        .find(|(m, b)| m == "setMyCommands" && b["scope"]["chat_id"] == ADMIN)
        .expect("admin commands");
    assert!(admin_menu.1.to_string().contains("grant"));
    assert!(calls.iter().any(|(m, _)| m == "setMyDescription"));
    assert!(calls.iter().any(|(m, _)| m == "deleteWebhook"));
}

#[tokio::test]
async fn login_request_and_grant() {
    let h = Harness::new().await;
    let (code, secret) = ("ABCD2345".to_owned(), "s".repeat(43));
    let (c2, s2) = (code.clone(), secret.clone());
    h.db.call(move |c| {
        access::create_login(c, &c2, &s2, "Chrome, Android", Some(QUIZ), unix_now())
    })
    .await
    .expect("db");

    h.message(ANNA, "anna_p", &format!("/start login_{code}"));
    let confirm = h.sent_to(ANNA, "Вход на сайт MahiEar").await;
    assert!(
        confirm["text"]
            .as_str()
            .expect("text")
            .contains("Chrome, Android")
    );
    let yes = button(&confirm, "li:");

    // someone else pressing the same button gets nothing
    h.press(11, "other_user", &yes);
    h.wait("editMessageText", |b| {
        b["chat_id"] == 11 && b["text"].as_str().is_some_and(|t| t.contains("устарела"))
    })
    .await;

    h.press(ANNA, "anna_p", &yes);
    let done = h
        .wait("editMessageText", |b| {
            b["text"]
                .as_str()
                .is_some_and(|t| t.contains("Вход выполнен"))
        })
        .await;
    assert!(
        done["text"]
            .as_str()
            .expect("text")
            .contains("Доступа к «Мендельсон, Шуман, Берлиоз» пока нет")
    );
    let ask = button(&done, "rq:");
    let poll =
        h.db.call(move |c| access::poll_login(c, &secret, &"t".repeat(43), unix_now()))
            .await
            .expect("db");
    assert!(matches!(poll, Poll::Confirmed { user: ANNA, .. }));

    h.press(ANNA, "anna_p", &ask);
    let card = h.sent_to(ADMIN, "Новая заявка на доступ").await;
    assert!(card["text"].as_str().expect("text").contains("@anna_p"));
    h.sent_to(ANNA, "Заявка отправлена").await;
    assert_eq!(h.state(ANNA).await, Some(AccessState::Pending));

    // only the admin can decide
    let grant = button(&card, "ag:");
    h.press(ANNA, "anna_p", &grant);
    h.wait("answerCallbackQuery", |b| b["text"] == "Кнопка устарела")
        .await;
    assert_eq!(h.state(ANNA).await, Some(AccessState::Pending));

    h.press(ADMIN, "owner", &grant);
    let open = h.sent_to(ANNA, "открыт").await;
    assert_eq!(
        open["reply_markup"]["inline_keyboard"][0][0]["url"],
        format!("https://ear.example/{QUIZ}")
    );
    h.wait("editMessageText", |b| {
        b["chat_id"] == ADMIN && b["text"].as_str().is_some_and(|t| t.contains("Выдано"))
    })
    .await;
    assert_eq!(h.state(ANNA).await, Some(AccessState::Granted));

    h.press(ADMIN, "owner", &grant);
    h.wait("answerCallbackQuery", |b| {
        b["text"] == "Заявка уже рассмотрена"
    })
    .await;
}

// Telegram on a computer does not send /start again to a chat that is already open
#[tokio::test]
async fn the_code_from_the_site_can_be_typed_into_the_chat() {
    let h = Harness::new().await;
    let secret = "s".repeat(43);
    let s2 = secret.clone();
    h.db.call(move |c| access::create_login(c, "KQ7XM4PD", &s2, "Edge, Windows", None, unix_now()))
        .await
        .expect("db");
    h.message(ANNA, "anna_p", "kq7x-m4pd");
    let confirm = h.sent_to(ANNA, "Вход на сайт MahiEar").await;
    assert!(
        confirm["text"]
            .as_str()
            .expect("text")
            .contains("Edge, Windows")
    );
    h.press(ANNA, "anna_p", &button(&confirm, "li:"));
    h.wait("editMessageText", |b| {
        b["text"]
            .as_str()
            .is_some_and(|t| t.contains("Вход выполнен"))
    })
    .await;
    let poll =
        h.db.call(move |c| access::poll_login(c, &secret, &"t".repeat(43), unix_now()))
            .await
            .expect("db");
    assert!(matches!(poll, Poll::Confirmed { user: ANNA, .. }));

    h.message(ANNA, "anna_p", "KQ7X-M4PD");
    h.sent_to(ANNA, "Код не подошёл").await;
    h.message(ANNA, "anna_p", "/start login_ZZZZ2222");
    h.sent_to(ANNA, "Ссылка для входа устарела").await;
    h.message(ANNA, "anna_p", "привет");
    h.sent_to(ANNA, "Я понимаю команды и код входа").await;
}

#[tokio::test]
async fn admin_commands_grant_and_revoke_by_username() {
    let h = Harness::new().await;
    h.message(ANNA, "anna_p", "/help");
    let help = h.sent_to(ANNA, "Что умеет бот").await;
    assert!(!help["text"].as_str().expect("text").contains("Админка"));
    h.message(ANNA, "anna_p", "/grant @anna_p");
    h.sent_to(ANNA, "Такой команды нет").await;
    assert_eq!(h.state(ANNA).await, None);

    h.message(ADMIN, "owner", "/grant @anna_p @newbie_1");
    let reply = h.sent_to(ADMIN, "выдан").await;
    let text = reply["text"].as_str().expect("text");
    assert!(text.contains("@anna_p"), "{text}");
    assert!(text.contains("@newbie_1: бот ещё не знает"), "{text}");
    h.sent_to(ANNA, "открыт").await;
    assert_eq!(h.state(ANNA).await, Some(AccessState::Granted));

    h.message(12, "NewBie_1", "/start");
    h.sent_to(12, "открыт").await;
    h.sent_to(ADMIN, "выдан заранее").await;
    assert_eq!(h.state(12).await, Some(AccessState::Granted));

    h.message(ADMIN, "owner", "/revoke @anna_p");
    h.sent_to(ADMIN, "доступ к «Мендельсон, Шуман, Берлиоз» закрыт")
        .await;
    h.sent_to(ANNA, "закрыт").await;
    assert_eq!(h.state(ANNA).await, None);

    h.message(ADMIN, "owner", "/grant @x");
    h.sent_to(ADMIN, "Не понял").await;
    h.message(ADMIN, "owner", "/users");
    let list = h.sent_to(ADMIN, "Доступ открыт: 1").await;
    assert!(list["text"].as_str().expect("text").contains("NewBie_1"));
    h.message(ADMIN, "owner", "/user @newbie_1");
    let card = h.sent_to(ADMIN, "Telegram id").await;
    let close = button(&card, "rv:");
    h.press(ADMIN, "owner", &close);
    h.sent_to(12, "закрыт").await;
    assert_eq!(h.state(12).await, None);
}

#[tokio::test]
async fn groups_are_left_and_users_can_forget_themselves() {
    let h = Harness::new().await;
    h.push(json!({
        "message": {
            "message_id": 1,
            "chat": { "id": -100, "type": "supergroup" },
            "from": { "id": ANNA, "is_bot": false, "first_name": "Имя" },
            "text": "/start",
        }
    }));
    h.wait("leaveChat", |b| b["chat_id"] == -100).await;

    h.message(ANNA, "anna_p", "/status");
    let status = h.sent_to(ANNA, "Ваш доступ").await;
    assert!(
        status["text"]
            .as_str()
            .expect("text")
            .contains("доступа нет")
    );
    let ask = button(&status, "rq:");
    h.press(ANNA, "anna_p", &ask);
    h.sent_to(ANNA, "Заявка отправлена").await;

    h.message(ANNA, "anna_p", "/forget");
    let confirm = h.sent_to(ANNA, "Удалить все ваши данные").await;
    h.press(ANNA, "anna_p", &button(&confirm, "fg"));
    h.wait("editMessageText", |b| {
        b["text"]
            .as_str()
            .is_some_and(|t| t.contains("данные удалены"))
    })
    .await;
    assert_eq!(h.state(ANNA).await, None);
    let gone = h.db.call(|c| access::user(c, ANNA)).await.expect("db");
    assert_eq!(gone, None);
}

#[tokio::test]
async fn the_admin_gets_an_admin_greeting_and_every_closed_quiz() {
    let h = Harness::new().await;
    h.message(ANNA, "anna_p", "/status");
    h.sent_to(ANNA, "Ваш доступ").await;
    h.press(ANNA, "anna_p", &format!("rq:{}", access::quiz_tag(QUIZ)));
    h.sent_to(ADMIN, "Новая заявка").await;

    h.message(ADMIN, "owner", "/start");
    let hello = h.sent_to(ADMIN, "Вы администратор MahiEar").await;
    let text = hello["text"].as_str().expect("text");
    assert!(text.contains("Заявок ждут: 1"), "{text}");
    assert!(text.contains(QUIZ), "{text}");
    assert!(!text.contains("Это бот входа"), "{text}");
    h.press(ADMIN, "owner", &button(&hello, "rl"));
    h.sent_to(ADMIN, "Заявок: 1").await;

    h.message(ANNA, "anna_p", "/start");
    let plain = h.sent_to(ANNA, "Это бот входа").await;
    assert!(
        !plain["text"]
            .as_str()
            .expect("text")
            .contains("администратор")
    );

    h.message(ADMIN, "owner", "/status");
    let status = h.sent_to(ADMIN, "Вы администратор").await;
    assert!(
        status["reply_markup"].is_null(),
        "no request buttons: {status}"
    );
    assert_eq!(h.state(ADMIN).await, None);
    h.press(ADMIN, "owner", &format!("rq:{}", access::quiz_tag(QUIZ)));
    h.sent_to(ADMIN, "уже открыт").await;
    assert_eq!(h.state(ADMIN).await, None);
}
