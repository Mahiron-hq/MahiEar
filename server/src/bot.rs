use std::num::NonZeroU32;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use arc_swap::ArcSwap;
use governor::{DefaultKeyedRateLimiter, Quota, RateLimiter};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::access::{self, AccessRow, Request, State, TgUser};
use crate::config::AccessBot;
use crate::db::{self, Db, DbError};
use crate::library::unix_now;
use crate::quiz::Site;

const CONTACT: &str = "t.me/mahiron_hq";
const PAGE: i64 = 10;
const PROFILE_KEY: &str = "access_bot_profile";

#[derive(Debug, thiserror::Error)]
pub enum BotError {
    #[error("network: {0}")]
    Network(reqwest::Error),
    #[error("telegram answered {status}: {description}")]
    Rejected { status: u16, description: String },
    #[error("database: {0}")]
    Db(#[from] DbError),
}

#[derive(Clone)]
pub struct Bot {
    inner: Arc<Inner>,
}

struct Inner {
    client: reqwest::Client,
    base: String,
    admin: i64,
    username: RwLock<Option<String>>,
    db: Arc<Db>,
    site: Arc<ArcSwap<Site>>,
    tz: TimeZone,
    public_url: Option<String>,
    playback: Arc<access::Playback>,
    flood: DefaultKeyedRateLimiter<i64>,
}

#[derive(Deserialize)]
struct Chat {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct From {
    id: i64,
    #[serde(default)]
    is_bot: bool,
    #[serde(default)]
    first_name: String,
    last_name: Option<String>,
    username: Option<String>,
}

impl From {
    fn user(&self) -> TgUser {
        TgUser {
            id: self.id,
            first_name: self.first_name.clone(),
            last_name: self.last_name.clone(),
            username: self.username.clone(),
        }
    }
}

#[derive(Deserialize)]
struct Message {
    message_id: i64,
    chat: Chat,
    from: Option<From>,
    text: Option<String>,
}

#[derive(Deserialize)]
struct Callback {
    id: String,
    from: From,
    message: Option<Message>,
    data: Option<String>,
}

#[derive(Deserialize)]
struct MemberUpdate {
    chat: Chat,
}

#[derive(Deserialize)]
struct Update {
    message: Option<Message>,
    callback_query: Option<Callback>,
    my_chat_member: Option<MemberUpdate>,
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn who(u: &TgUser) -> String {
    let mut s = escape(&u.name());
    if let Some(name) = &u.username {
        s.push_str(&format!(" (@{})", escape(name)));
    }
    s
}

fn button(text: &str, data: &str) -> Value {
    json!({ "text": text, "callback_data": data })
}

fn keyboard(rows: Vec<Vec<Value>>) -> Option<Value> {
    (!rows.is_empty()).then(|| json!({ "inline_keyboard": rows }))
}

enum Target {
    Name(String),
    Id(i64),
}

impl Target {
    fn label(&self) -> String {
        match self {
            Self::Name(n) => format!("@{}", escape(n)),
            Self::Id(id) => format!("id {id}"),
        }
    }
}

struct Command<'a> {
    name: String,
    args: Vec<&'a str>,
}

fn parse_command<'a>(text: &'a str, bot: Option<&str>) -> Option<Command<'a>> {
    let mut words = text.split_whitespace();
    let first = words.next()?.strip_prefix('/')?;
    let (name, mention) = first.split_once('@').unwrap_or((first, ""));
    if !mention.is_empty() && !bot.is_some_and(|b| b.eq_ignore_ascii_case(mention)) {
        return None;
    }
    Some(Command {
        name: name.to_ascii_lowercase(),
        args: words.collect(),
    })
}

impl Bot {
    pub fn new(
        cfg: &AccessBot,
        db: Arc<Db>,
        site: Arc<ArcSwap<Site>>,
        tz: TimeZone,
        public_url: Option<String>,
        playback: Arc<access::Playback>,
    ) -> Result<Self, reqwest::Error> {
        let mut b = reqwest::Client::builder()
            .timeout(Duration::from_secs(75))
            .connect_timeout(Duration::from_secs(10));
        if let Some(p) = &cfg.proxy {
            b = b.proxy(reqwest::Proxy::all(p)?);
        }
        let burst = NonZeroU32::new(15).unwrap_or(NonZeroU32::MIN);
        let quota = Quota::with_period(Duration::from_secs(1))
            .unwrap_or_else(|| Quota::per_second(NonZeroU32::MIN))
            .allow_burst(burst);
        Ok(Self {
            inner: Arc::new(Inner {
                client: b.build()?,
                base: format!("{}/bot{}", cfg.api_base.trim_end_matches('/'), cfg.token),
                admin: cfg.admin_id,
                username: RwLock::new(None),
                db,
                site,
                tz,
                public_url,
                playback,
                flood: RateLimiter::keyed(quota),
            }),
        })
    }

    pub fn username(&self) -> Option<String> {
        self.inner.username.read().ok().and_then(|u| u.clone())
    }

    fn site(&self) -> Arc<Site> {
        self.inner.site.load_full()
    }

    fn title(&self, code: &str) -> String {
        self.site()
            .get(code)
            .map_or_else(|| code.to_owned(), |q| q.info.title.clone())
    }

    fn time(&self, unix: i64) -> String {
        Timestamp::from_second(unix)
            .map(|t| {
                t.to_zoned(self.inner.tz.clone())
                    .strftime("%d.%m.%Y %H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    }

    fn date(&self, unix: i64) -> String {
        Timestamp::from_second(unix)
            .map(|t| {
                t.to_zoned(self.inner.tz.clone())
                    .strftime("%d.%m.%Y")
                    .to_string()
            })
            .unwrap_or_default()
    }

    async fn db<R, F>(&self, f: F) -> Result<R, BotError>
    where
        R: Send + 'static,
        F: FnOnce(&mut rusqlite::Connection) -> Result<R, DbError> + Send + 'static,
    {
        Ok(self.inner.db.call(f).await?)
    }

    async fn api(&self, method: &str, body: &Value) -> Result<Value, BotError> {
        let resp = self
            .inner
            .client
            .post(format!("{}/{method}", self.inner.base))
            .json(body)
            .send()
            .await
            .map_err(|e| BotError::Network(e.without_url()))?;
        let status = resp.status().as_u16();
        let v: Value = resp
            .json()
            .await
            .map_err(|e| BotError::Network(e.without_url()))?;
        if v["ok"].as_bool() == Some(true) {
            return Ok(v["result"].clone());
        }
        Err(BotError::Rejected {
            status,
            description: v["description"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(300)
                .collect(),
        })
    }

    async fn send(&self, chat: i64, text: &str, markup: Option<Value>) -> Option<i64> {
        let mut body = json!({
            "chat_id": chat,
            "text": text,
            "parse_mode": "HTML",
            "link_preview_options": { "is_disabled": true },
        });
        if let Some(m) = markup {
            body["reply_markup"] = m;
        }
        match self.api("sendMessage", &body).await {
            Ok(v) => v["message_id"].as_i64(),
            Err(e) => {
                tracing::warn!(error = %e, "access bot message not delivered");
                None
            }
        }
    }

    async fn edit(&self, chat: i64, message: i64, text: &str, markup: Option<Value>) {
        let body = json!({
            "chat_id": chat,
            "message_id": message,
            "text": text,
            "parse_mode": "HTML",
            "link_preview_options": { "is_disabled": true },
            "reply_markup": markup.unwrap_or_else(|| json!({ "inline_keyboard": [] })),
        });
        if let Err(e) = self.api("editMessageText", &body).await {
            tracing::debug!(error = %e, "access bot message not edited");
        }
    }

    async fn drop_buttons(&self, chat: i64, message: i64) {
        let body = json!({
            "chat_id": chat,
            "message_id": message,
            "reply_markup": { "inline_keyboard": [] },
        });
        if let Err(e) = self.api("editMessageReplyMarkup", &body).await {
            tracing::debug!(error = %e, "buttons not removed");
        }
    }

    async fn answer(&self, id: &str, text: Option<&str>) {
        let mut body = json!({ "callback_query_id": id });
        if let Some(t) = text {
            body["text"] = json!(t);
        }
        if let Err(e) = self.api("answerCallbackQuery", &body).await {
            tracing::debug!(error = %e, "callback not answered");
        }
    }

    fn quiz_url(&self, code: &str) -> Option<String> {
        self.inner
            .public_url
            .as_ref()
            .map(|u| format!("{u}/{code}"))
    }

    pub async fn run(self, cancel: CancellationToken) {
        let mut failures: u32 = 0;
        loop {
            match self.api("getMe", &json!({})).await {
                Ok(me) => {
                    if let Some(name) = me["username"].as_str()
                        && let Ok(mut u) = self.inner.username.write()
                    {
                        *u = Some(name.to_owned());
                    }
                    break;
                }
                Err(e) => {
                    failures = failures.saturating_add(1);
                    tracing::warn!(error = %e, "access bot cannot reach telegram");
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = tokio::time::sleep(backoff(failures)) => {}
                    }
                }
            }
        }
        tracing::info!(bot = ?self.username(), "access bot started");
        if let Err(e) = self.api("deleteWebhook", &json!({})).await {
            tracing::warn!(error = %e, "webhook not removed");
        }
        self.setup_profile().await;

        let mut offset: i64 = 0;
        failures = 0;
        loop {
            let body = json!({
                "offset": offset,
                "timeout": 50,
                "allowed_updates": ["message", "callback_query", "my_chat_member"],
            });
            let batch = tokio::select! {
                () = cancel.cancelled() => return,
                r = self.api("getUpdates", &body) => r,
            };
            let updates = match batch {
                Ok(Value::Array(list)) => {
                    failures = 0;
                    list
                }
                Ok(_) => Vec::new(),
                Err(e) => {
                    failures = failures.saturating_add(1);
                    tracing::warn!(error = %e, "access bot update failed");
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = tokio::time::sleep(backoff(failures)) => {}
                    }
                    continue;
                }
            };
            for raw in updates {
                if let Some(id) = raw["update_id"].as_i64() {
                    offset = offset.max(id + 1);
                }
                match serde_json::from_value::<Update>(raw) {
                    Ok(u) => {
                        if let Err(e) = self.handle(u).await {
                            tracing::error!(error = %e, "access bot update not handled");
                        }
                    }
                    Err(e) => tracing::debug!(error = %e, "unknown telegram update"),
                }
            }
        }
    }

    async fn setup_profile(&self) {
        let user_commands = json!([
            { "command": "start", "description": "Начать" },
            { "command": "status", "description": "Мой доступ" },
            { "command": "logout", "description": "Выйти на всех устройствах" },
            { "command": "forget", "description": "Удалить мои данные" },
            { "command": "help", "description": "Помощь" },
        ]);
        let mut admin_commands = user_commands.as_array().cloned().unwrap_or_default();
        admin_commands.extend([
            json!({ "command": "grant", "description": "Выдать доступ: /grant @имя" }),
            json!({ "command": "revoke", "description": "Закрыть доступ: /revoke @имя" }),
            json!({ "command": "requests", "description": "Заявки" }),
            json!({ "command": "users", "description": "У кого есть доступ" }),
            json!({ "command": "user", "description": "Карточка: /user @имя" }),
        ]);
        let calls = [
            ("setMyCommands", json!({ "commands": user_commands })),
            (
                "setMyCommands",
                json!({
                    "commands": admin_commands,
                    "scope": { "type": "chat", "chat_id": self.inner.admin },
                }),
            ),
            ("setMyDescription", json!({ "description": DESCRIPTION })),
            (
                "setMyShortDescription",
                json!({ "short_description": SHORT_DESCRIPTION }),
            ),
        ];
        let fingerprint = hex::encode(
            &<sha2::Sha256 as sha2::Digest>::digest(
                format!(
                    "{}{:?}",
                    self.inner.admin,
                    calls.iter().map(|c| c.1.to_string()).collect::<Vec<_>>()
                )
                .as_bytes(),
            )[..8],
        );
        let stored = self
            .db(|c| db::meta_get(c, PROFILE_KEY))
            .await
            .ok()
            .flatten();
        if stored.as_deref() == Some(fingerprint.as_str()) {
            return;
        }
        let mut ok = true;
        for (method, body) in &calls {
            if let Err(e) = self.api(method, body).await {
                ok = false;
                tracing::warn!(error = %e, method, "bot profile not updated");
            }
        }
        if ok {
            let _ = self
                .db(move |c| db::meta_set(c, PROFILE_KEY, &fingerprint))
                .await;
        }
    }

    async fn handle(&self, u: Update) -> Result<(), BotError> {
        if let Some(m) = u.my_chat_member {
            if m.chat.kind != "private" {
                self.leave(m.chat.id).await;
            }
            return Ok(());
        }
        if let Some(m) = u.message {
            if m.chat.kind != "private" {
                self.leave(m.chat.id).await;
                return Ok(());
            }
            let Some(from) = m.from.as_ref().filter(|f| !f.is_bot) else {
                return Ok(());
            };
            if self.inner.flood.check_key(&from.id).is_err() {
                return Ok(());
            }
            let user = from.user();
            self.remember(&user).await?;
            return self
                .on_message(&user, m.chat.id, m.text.as_deref().unwrap_or(""))
                .await;
        }
        if let Some(cb) = u.callback_query {
            if cb.from.is_bot {
                return Ok(());
            }
            if self.inner.flood.check_key(&cb.from.id).is_err() {
                self.answer(&cb.id, Some("Слишком часто, подождите немного"))
                    .await;
                return Ok(());
            }
            let user = cb.from.user();
            self.remember(&user).await?;
            return self.on_callback(&user, &cb).await;
        }
        Ok(())
    }

    async fn leave(&self, chat: i64) {
        if let Err(e) = self.api("leaveChat", &json!({ "chat_id": chat })).await {
            tracing::debug!(error = %e, "cannot leave chat");
        }
    }

    // keeps names fresh and applies access granted in advance by username
    async fn remember(&self, user: &TgUser) -> Result<(), BotError> {
        let u = user.clone();
        let granted = self
            .db(move |c| access::upsert_user(c, &u, unix_now()))
            .await?;
        for code in granted {
            self.tell_granted(user.id, &code).await;
            let text = format!(
                "Доступ к «{}» открыт для {} (выдан заранее по @имени)",
                escape(&self.title(&code)),
                who(user)
            );
            self.send(self.inner.admin, &text, None).await;
        }
        Ok(())
    }

    fn is_admin(&self, user: &TgUser, chat: i64) -> bool {
        user.id == self.inner.admin && chat == self.inner.admin
    }

    async fn on_message(&self, user: &TgUser, chat: i64, text: &str) -> Result<(), BotError> {
        let me = self.username();
        let typed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if typed.len() <= 20
            && let Some(code) = access::normalize_code(&typed)
        {
            return self.login_prompt(user, chat, Some(code), WRONG_CODE).await;
        }
        let Some(cmd) = parse_command(text, me.as_deref()) else {
            self.send(
                chat,
                "Я понимаю команды и код входа с сайта, список команд: /help",
                None,
            )
            .await;
            return Ok(());
        };
        let admin = self.is_admin(user, chat);
        match (cmd.name.as_str(), admin) {
            ("start", _) => self.start(user, chat, cmd.args.first().copied()).await,
            ("status", _) => self.status(user, chat).await,
            ("logout", _) => {
                let markup = keyboard(vec![vec![button("Да, выйти везде", "lo")]]);
                self.send(chat, "Завершить все сеансы на сайте?", markup)
                    .await;
                Ok(())
            }
            ("forget", _) => {
                let markup = keyboard(vec![vec![button("Удалить", "fg"), button("Отмена", "fx")]]);
                self.send(
                    chat,
                    "Удалить все ваши данные? Доступ к викторинам закроется, входы на сайт завершатся. Отменить это нельзя.",
                    markup,
                )
                .await;
                Ok(())
            }
            ("help", _) => {
                self.send(chat, &self.help(admin), None).await;
                Ok(())
            }
            ("grant", true) => self.grant_cmd(chat, &cmd.args, true).await,
            ("revoke", true) => self.grant_cmd(chat, &cmd.args, false).await,
            ("requests", true) => self.requests(chat).await,
            ("users", true) => {
                let page = cmd
                    .args
                    .first()
                    .and_then(|p| p.parse::<i64>().ok())
                    .unwrap_or(1);
                self.users(chat, None, page.max(1) - 1).await
            }
            ("user", true) => self.card(chat, cmd.args.first().copied()).await,
            _ => {
                self.send(chat, "Такой команды нет, список: /help", None)
                    .await;
                Ok(())
            }
        }
    }

    fn help(&self, admin: bool) -> String {
        let mut text = String::from(
            "<b>Что умеет бот</b>\n\
             /status – мой доступ\n\
             /logout – выйти на всех устройствах\n\
             /forget – удалить мои данные\n\
             /help – помощь\n\n\
             Чтобы войти на сайт, откройте викторину и нажмите «Войти через Telegram». \
             Если чат с ботом уже был открыт и ничего не пришло, отправьте сюда код входа с сайта.",
        );
        if admin {
            let codes: Vec<String> = self
                .site()
                .restricted()
                .map(|q| {
                    format!(
                        "<code>{}</code> – {}",
                        escape(&q.info.code),
                        escape(&q.info.title)
                    )
                })
                .collect();
            text.push_str(
                "\n\n<b>Админка</b>\n\
                 /grant @имя [@имя2 …] [код] – выдать доступ\n\
                 /revoke @имя [код] – закрыть доступ\n\
                 /requests – заявки\n\
                 /users – у кого есть доступ\n\
                 /user @имя – карточка человека\n\n\
                 Вместо @имени можно указать Telegram id. Код викторины нужен, только если закрытых викторин несколько.",
            );
            if codes.is_empty() {
                text.push_str("\n\nЗакрытых викторин сейчас нет.");
            } else {
                text.push_str("\n\nЗакрытые викторины:\n");
                text.push_str(&codes.join("\n"));
            }
        }
        text
    }

    async fn start(&self, user: &TgUser, chat: i64, payload: Option<&str>) -> Result<(), BotError> {
        if let Some(code) = payload.and_then(|p| p.strip_prefix("login_")) {
            return self
                .login_prompt(user, chat, access::normalize_code(code), EXPIRED)
                .await;
        }
        if user.id == self.inner.admin && chat == self.inner.admin {
            return self.admin_start(chat).await;
        }
        let markup = self
            .inner
            .public_url
            .as_ref()
            .map(|u| json!({ "inline_keyboard": [[{ "text": "Открыть сайт", "url": u }]] }));
        self.send(
            chat,
            "Здравствуйте! Это бот входа на сайт MahiEar.\n\n\
             Чтобы войти, откройте сайт, выберите викторину и нажмите «Войти через Telegram».\n\n\
             Ваш доступ: /status",
            markup,
        )
        .await;
        Ok(())
    }

    async fn login_prompt(
        &self,
        user: &TgUser,
        chat: i64,
        code: Option<String>,
        unknown: &str,
    ) -> Result<(), BotError> {
        let Some(code) = code else {
            self.send(chat, unknown, None).await;
            return Ok(());
        };
        let id = user.id;
        let login = self
            .db(move |c| access::open_login(c, &code, id, unix_now()))
            .await?;
        let Some(login) = login else {
            self.send(chat, unknown, None).await;
            return Ok(());
        };
        let text = format!(
            "<b>Вход на сайт MahiEar</b>\n\nУстройство: {}\nВремя: {}\n\nЕсли вход начали вы, нажмите «Войти». Если не вы, нажмите «Это не я».",
            escape(&login.device),
            self.time(login.created_at)
        );
        let markup = keyboard(vec![vec![
            button("Войти", &format!("li:{}", login.id)),
            button("Это не я", &format!("ln:{}", login.id)),
        ]]);
        self.send(chat, &text, markup).await;
        Ok(())
    }

    async fn admin_start(&self, chat: i64) -> Result<(), BotError> {
        let (pending, granted) = self
            .db(|c| {
                Ok((
                    access::list(c, State::Pending, 1, 0)?.1,
                    access::list(c, State::Granted, 1, 0)?.1,
                ))
            })
            .await?;
        let quizzes: Vec<String> = self
            .site()
            .restricted()
            .map(|q| {
                format!(
                    "<code>{}</code> – {}",
                    escape(&q.info.code),
                    escape(&q.info.title)
                )
            })
            .collect();
        let mut lines = vec![
            "<b>Здравствуйте! Вы администратор MahiEar.</b>".to_owned(),
            String::new(),
            "Все закрытые викторины открыты вам без выдачи доступа.".to_owned(),
            String::new(),
            format!("Заявок ждут: {pending}"),
            format!("Доступ открыт: {granted}"),
            String::new(),
        ];
        if quizzes.is_empty() {
            lines.push("Закрытых викторин сейчас нет.".to_owned());
        } else {
            lines.push("<b>Закрытые викторины</b>".to_owned());
            lines.extend(quizzes);
        }
        lines.push(String::new());
        lines.push("Выдать доступ: <code>/grant @имя</code>".to_owned());
        lines.push("Закрыть доступ: <code>/revoke @имя</code>".to_owned());
        lines.push("Все команды: /help".to_owned());
        let mut rows = vec![vec![
            button(&format!("Заявки ({pending})"), "rl"),
            button("У кого доступ", "us:0"),
        ]];
        if let Some(u) = &self.inner.public_url {
            rows.push(vec![json!({ "text": "Открыть сайт", "url": u })]);
        }
        self.send(
            chat,
            &lines.join(
                "
",
            ),
            keyboard(rows),
        )
        .await;
        Ok(())
    }

    async fn status(&self, user: &TgUser, chat: i64) -> Result<(), BotError> {
        let id = user.id;
        if id == self.inner.admin {
            let sessions = self
                .db(move |c| Ok(access::sessions(c, id, unix_now())?.len()))
                .await?;
            let mut lines = vec![
                "<b>Ваш доступ</b>".to_owned(),
                format!("Telegram id: <code>{id}</code>"),
                String::new(),
                "Вы администратор: все закрытые викторины открыты вам без выдачи доступа."
                    .to_owned(),
            ];
            for q in self.site().restricted() {
                lines.push(format!("🔓 «{}» – открыт", escape(&q.info.title)));
            }
            lines.push(String::new());
            lines.push(format!(
                "Активных входов на сайте: {sessions} из {}",
                access::MAX_SESSIONS
            ));
            self.send(
                chat,
                &lines.join(
                    "
",
                ),
                None,
            )
            .await;
            return Ok(());
        }
        let (states, sessions) = self
            .db(move |c| {
                Ok((
                    access::states(c, id)?,
                    access::sessions(c, id, unix_now())?.len(),
                ))
            })
            .await?;
        let site = self.site();
        let mut lines = vec![
            "<b>Ваш доступ</b>".to_owned(),
            format!("Telegram id: <code>{id}</code>"),
            String::new(),
        ];
        let mut rows = Vec::new();
        let mut any = false;
        for q in site.restricted() {
            any = true;
            let title = escape(&q.info.title);
            let state = states.get(&q.info.code).copied();
            lines.push(match state {
                Some(State::Granted) => format!("🔓 «{title}» – открыт"),
                Some(State::Pending) => format!("«{title}» – заявка на рассмотрении"),
                Some(State::Denied) => format!("🔒 «{title}» – в доступе отказано"),
                None => format!("🔒 «{title}» – доступа нет"),
            });
            if state.is_none() {
                rows.push(vec![button(
                    &format!("Запросить доступ к «{}»", q.info.title),
                    &format!("rq:{}", access::quiz_tag(&q.info.code)),
                )]);
            }
        }
        if !any {
            lines.push("Закрытых викторин сейчас нет.".to_owned());
        }
        lines.push(String::new());
        lines.push(format!(
            "Активных входов на сайте: {sessions} из {}",
            access::MAX_SESSIONS
        ));
        self.send(chat, &lines.join("\n"), keyboard(rows)).await;
        Ok(())
    }

    async fn on_callback(&self, user: &TgUser, cb: &Callback) -> Result<(), BotError> {
        let data = cb.data.as_deref().unwrap_or("");
        let Some(msg) = cb.message.as_ref() else {
            self.answer(&cb.id, None).await;
            return Ok(());
        };
        let (chat, message) = (msg.chat.id, msg.message_id);
        if msg.chat.kind != "private" {
            self.answer(&cb.id, None).await;
            return Ok(());
        }
        let (kind, arg) = data.split_once(':').unwrap_or((data, ""));
        let num = arg.parse::<i64>().ok();
        let admin = self.is_admin(user, chat);
        match (kind, num, admin) {
            ("li" | "ln", Some(id), _) => {
                self.login_answer(user, &cb.id, chat, message, id, kind == "li")
                    .await
            }
            ("rq", _, _) => {
                self.request_from_bot(user, &cb.id, chat, message, arg)
                    .await
            }
            ("lo", _, _) => {
                let uid = user.id;
                let n = self.db(move |c| access::end_sessions(c, uid)).await?;
                self.inner.playback.release_user(uid);
                let text = if n == 0 {
                    "Активных входов не было.".to_owned()
                } else {
                    format!("Готово: вы вышли на всех устройствах ({n}).")
                };
                self.answer(&cb.id, None).await;
                self.edit(chat, message, &text, None).await;
                Ok(())
            }
            ("fg", _, _) => {
                let uid = user.id;
                self.db(move |c| access::forget(c, uid)).await?;
                self.inner.playback.release_user(uid);
                self.answer(&cb.id, None).await;
                self.edit(
                    chat,
                    message,
                    "Все ваши данные удалены. Чтобы снова пользоваться закрытыми викторинами, войдите заново и запросите доступ.",
                    None,
                )
                .await;
                Ok(())
            }
            ("fx", _, _) => {
                self.answer(&cb.id, None).await;
                self.edit(chat, message, "Ничего не удалено.", None).await;
                Ok(())
            }
            ("ag" | "ad", Some(id), true) => {
                self.decide(&cb.id, chat, message, id, kind == "ag").await
            }
            ("rl", _, true) => {
                self.answer(&cb.id, None).await;
                self.requests(chat).await
            }
            ("rv", Some(id), true) => self.revoke_button(&cb.id, chat, message, id).await,
            ("us", Some(page), true) => {
                self.answer(&cb.id, None).await;
                self.users(chat, Some(message), page.max(0)).await
            }
            _ => {
                self.answer(&cb.id, Some("Кнопка устарела")).await;
                self.drop_buttons(chat, message).await;
                Ok(())
            }
        }
    }

    async fn login_answer(
        &self,
        user: &TgUser,
        cb: &str,
        chat: i64,
        message: i64,
        id: i64,
        confirm: bool,
    ) -> Result<(), BotError> {
        let uid = user.id;
        let login = self
            .db(move |c| access::decide_login(c, id, uid, confirm, unix_now()))
            .await?;
        self.answer(cb, None).await;
        let Some(login) = login else {
            self.edit(chat, message, EXPIRED, None).await;
            return Ok(());
        };
        if !confirm {
            self.edit(
                chat,
                message,
                "Вход отменён. Без вашего подтверждения войти нельзя, больше ничего делать не нужно.",
                None,
            )
            .await;
            return Ok(());
        }
        let mut text = "✅ Вход выполнен. Вернитесь на сайт.".to_owned();
        let mut rows = Vec::new();
        let site = self.site();
        if uid != self.inner.admin
            && let Some(q) = login
                .quiz
                .as_deref()
                .and_then(|code| site.reachable(code))
                .filter(|q| q.info.restricted())
        {
            let code = q.info.code.clone();
            let state = self
                .db(move |c| Ok(access::states(c, uid)?.get(&code).copied()))
                .await?;
            let title = escape(&q.info.title);
            match state {
                Some(State::Granted) => {}
                Some(State::Pending) => {
                    text.push_str(&format!("\n\nЗаявка на доступ к «{title}» уже отправлена, я напишу, когда её рассмотрят."));
                }
                Some(State::Denied) => {
                    text.push_str(&format!(
                        "\n\nВ доступе к «{title}» отказано. Если это ошибка, напишите {CONTACT}."
                    ));
                }
                None => {
                    text.push_str(&format!("\n\nДоступа к «{title}» пока нет."));
                    rows.push(vec![button(
                        "Запросить доступ",
                        &format!("rq:{}", access::quiz_tag(&q.info.code)),
                    )]);
                }
            }
        }
        self.edit(chat, message, &text, keyboard(rows)).await;
        Ok(())
    }

    async fn request_from_bot(
        &self,
        user: &TgUser,
        cb: &str,
        chat: i64,
        message: i64,
        tag: &str,
    ) -> Result<(), BotError> {
        let site = self.site();
        let Some(code) = site
            .restricted()
            .find(|q| access::quiz_tag(&q.info.code) == tag)
            .map(|q| q.info.code.clone())
        else {
            self.answer(cb, Some("Эта викторина больше не закрыта или удалена"))
                .await;
            self.drop_buttons(chat, message).await;
            return Ok(());
        };
        self.answer(cb, None).await;
        self.drop_buttons(chat, message).await;
        let outcome = self.request(user, &code).await?;
        let title = escape(&self.title(&code));
        let text = match outcome {
            Request::Created(_) => "Заявка отправлена. Я напишу, когда её рассмотрят.".to_owned(),
            Request::Pending => "Заявка уже отправлена, я напишу, когда её рассмотрят.".to_owned(),
            Request::Granted => format!("Доступ к «{title}» уже открыт."),
            Request::Denied => {
                format!("В доступе к «{title}» отказано. Если это ошибка, напишите {CONTACT}.")
            }
        };
        self.send(chat, &text, None).await;
        Ok(())
    }

    // A user asks for access to a restricted quiz, from the bot or from the site.
    pub async fn request(&self, user: &TgUser, code: &str) -> Result<Request, BotError> {
        if user.id == self.inner.admin {
            return Ok(Request::Granted);
        }
        let (uid, quiz) = (user.id, code.to_owned());
        let outcome = self
            .db(move |c| access::request(c, uid, &quiz, unix_now()))
            .await?;
        if let Request::Created(id) = outcome {
            let row = self.db(move |c| access::access_by_id(c, id)).await?;
            if let Some(row) = row {
                let (text, markup) = self.request_card(&row);
                self.send(self.inner.admin, &text, markup).await;
            }
        }
        Ok(outcome)
    }

    fn request_card(&self, row: &AccessRow) -> (String, Option<Value>) {
        let text = format!(
            "<b>Новая заявка на доступ</b>\n{}, id <code>{}</code>\nВикторина: {}\n{}",
            who(&row.user),
            row.user.id,
            escape(&self.title(&row.quiz)),
            self.time(row.updated_at)
        );
        let markup = keyboard(vec![vec![
            button("Выдать", &format!("ag:{}", row.id)),
            button("Отклонить", &format!("ad:{}", row.id)),
        ]]);
        (text, markup)
    }

    async fn decide(
        &self,
        cb: &str,
        chat: i64,
        message: i64,
        id: i64,
        grant: bool,
    ) -> Result<(), BotError> {
        let row = self
            .db(move |c| access::decide(c, id, grant, unix_now()))
            .await?;
        let Some(row) = row else {
            self.answer(cb, Some("Заявка уже рассмотрена")).await;
            self.drop_buttons(chat, message).await;
            return Ok(());
        };
        self.answer(
            cb,
            Some(if grant {
                "Доступ выдан"
            } else {
                "Заявка отклонена"
            }),
        )
        .await;
        let (mut text, _) = self.request_card(&AccessRow {
            state: State::Pending,
            ..row.clone()
        });
        text.push_str(&format!(
            "\n\n{} {}",
            if grant {
                "✅ Выдано"
            } else {
                "❌ Отклонено"
            },
            self.time(row.updated_at)
        ));
        self.edit(chat, message, &text, None).await;
        if grant {
            self.tell_granted(row.user.id, &row.quiz).await;
        } else {
            let text = format!(
                "В доступе к «{}» отказано. Если это ошибка, напишите {CONTACT}.",
                escape(&self.title(&row.quiz))
            );
            self.send(row.user.id, &text, None).await;
        }
        Ok(())
    }

    async fn tell_granted(&self, user: i64, code: &str) {
        let text = format!(
            "🔓 Доступ к «{}» открыт. Хорошей подготовки!",
            escape(&self.title(code))
        );
        let markup = self
            .quiz_url(code)
            .map(|u| json!({ "inline_keyboard": [[{ "text": "Открыть викторину", "url": u }]] }));
        self.send(user, &text, markup).await;
    }

    async fn tell_revoked(&self, user: i64, code: &str) {
        let text = format!("🔒 Доступ к «{}» закрыт.", escape(&self.title(code)));
        self.send(user, &text, None).await;
    }

    async fn revoke_button(
        &self,
        cb: &str,
        chat: i64,
        message: i64,
        id: i64,
    ) -> Result<(), BotError> {
        let row = self.db(move |c| access::access_by_id(c, id)).await?;
        let Some(row) = row else {
            self.answer(cb, Some("Доступа уже нет")).await;
            return Ok(());
        };
        let (uid, quiz) = (row.user.id, row.quiz.clone());
        let prev = self.db(move |c| access::revoke(c, uid, &quiz)).await?;
        self.inner.playback.release_user(uid);
        self.answer(cb, Some("Доступ закрыт")).await;
        if prev == Some(State::Granted) {
            self.tell_revoked(uid, &row.quiz).await;
        }
        let target = row.user.id.to_string();
        self.card_update(chat, message, &target).await
    }

    async fn grant_cmd(&self, chat: i64, args: &[&str], grant: bool) -> Result<(), BotError> {
        let site = self.site();
        let restricted: Vec<(String, String)> = site
            .restricted()
            .map(|q| (q.info.code.clone(), q.info.title.clone()))
            .collect();
        let usage = if grant {
            "Как выдать доступ: <code>/grant @имя</code>, можно несколько человек сразу: <code>/grant @anna @boris</code>"
        } else {
            "Как закрыть доступ: <code>/revoke @имя</code>"
        };
        let mut targets = Vec::new();
        let mut quizzes = Vec::new();
        let mut bad = Vec::new();
        for a in args {
            if let Some(name) = a.strip_prefix('@') {
                match access::clean_username(name) {
                    Some(n) => targets.push(Target::Name(n)),
                    None => bad.push(escape(a)),
                }
            } else if let Ok(id) = a.parse::<i64>() {
                if id > 0 {
                    targets.push(Target::Id(id));
                } else {
                    bad.push(escape(a));
                }
            } else if let Some((code, _)) = restricted.iter().find(|(c, _)| c == a) {
                quizzes.push(code.clone());
            } else {
                bad.push(escape(a));
            }
        }
        if !bad.is_empty() {
            let mut text = format!("Не понял: {}\n\n{usage}", bad.join(", "));
            if !restricted.is_empty() {
                text.push_str("\n\nКоды закрытых викторин:\n");
                text.push_str(
                    &restricted
                        .iter()
                        .map(|(c, t)| format!("<code>{}</code> – {}", escape(c), escape(t)))
                        .collect::<Vec<_>>()
                        .join("\n"),
                );
            }
            self.send(chat, &text, None).await;
            return Ok(());
        }
        if targets.is_empty() {
            self.send(chat, usage, None).await;
            return Ok(());
        }
        if quizzes.is_empty() {
            match restricted.as_slice() {
                [] => {
                    self.send(chat, "Закрытых викторин сейчас нет: в quizzes.json ни у одной не указано \"access\": \"telegram\".", None)
                        .await;
                    return Ok(());
                }
                [(code, _)] => quizzes.push(code.clone()),
                many => {
                    let list = many
                        .iter()
                        .map(|(c, t)| format!("<code>{}</code> – {}", escape(c), escape(t)))
                        .collect::<Vec<_>>()
                        .join("\n");
                    self.send(
                        chat,
                        &format!(
                            "Закрытых викторин несколько, укажите код в конце команды:\n{list}"
                        ),
                        None,
                    )
                    .await;
                    return Ok(());
                }
            }
        }
        let mut lines = Vec::new();
        for target in &targets {
            for code in &quizzes {
                let title = escape(&self.title(code));
                let line = if grant {
                    self.grant_one(target, code, &title).await?
                } else {
                    self.revoke_one(target, code, &title).await?
                };
                lines.push(line);
            }
        }
        self.send(chat, &lines.join("\n"), None).await;
        Ok(())
    }

    async fn find(&self, target: &Target) -> Result<Option<TgUser>, BotError> {
        match target {
            Target::Name(n) => {
                let n = n.clone();
                self.db(move |c| access::user_by_username(c, &n)).await
            }
            Target::Id(id) => {
                let id = *id;
                self.db(move |c| access::user(c, id)).await
            }
        }
    }

    async fn grant_one(
        &self,
        target: &Target,
        code: &str,
        title: &str,
    ) -> Result<String, BotError> {
        let Some(user) = self.find(target).await? else {
            return Ok(match target {
                Target::Name(n) => {
                    let (n2, q) = (n.clone(), code.to_owned());
                    self.db(move |c| access::grant_username(c, &n2, &q, unix_now()))
                        .await?;
                    format!(
                        "⏳ {}: бот ещё не знает этого человека. Доступ к «{title}» откроется, как только этот человек нажмёт «Старт» у бота.",
                        target.label()
                    )
                }
                Target::Id(_) => format!(
                    "❌ {}: бот не знает этого человека. Пусть сначала нажмёт «Старт» у бота, или выдайте доступ по @имени.",
                    target.label()
                ),
            });
        };
        let (uid, q) = (user.id, code.to_owned());
        let prev = self
            .db(move |c| access::grant(c, uid, &q, unix_now()))
            .await?;
        if prev == Some(State::Granted) {
            return Ok(format!("{}: доступ к «{title}» уже был", who(&user)));
        }
        self.tell_granted(user.id, code).await;
        Ok(format!("✅ {}: доступ к «{title}» выдан", who(&user)))
    }

    async fn revoke_one(
        &self,
        target: &Target,
        code: &str,
        title: &str,
    ) -> Result<String, BotError> {
        let user = self.find(target).await?;
        let mut dropped = false;
        if let Target::Name(n) = target {
            let (n, q) = (n.clone(), code.to_owned());
            dropped = self
                .db(move |c| access::drop_username_grant(c, &n, &q))
                .await?;
        }
        let Some(user) = user else {
            return Ok(if dropped {
                format!("{}: выдача доступа к «{title}» отменена", target.label())
            } else {
                format!("{}: бот не знает этого человека", target.label())
            });
        };
        let (uid, q) = (user.id, code.to_owned());
        let prev = self.db(move |c| access::revoke(c, uid, &q)).await?;
        self.inner.playback.release_user(uid);
        Ok(match prev {
            Some(State::Granted) => {
                self.tell_revoked(user.id, code).await;
                format!("🔒 {}: доступ к «{title}» закрыт", who(&user))
            }
            Some(_) => format!("{}: заявка на «{title}» удалена", who(&user)),
            None => format!("{}: доступа к «{title}» и так не было", who(&user)),
        })
    }

    async fn requests(&self, chat: i64) -> Result<(), BotError> {
        let (rows, total) = self
            .db(|c| access::list(c, State::Pending, PAGE, 0))
            .await?;
        if total == 0 {
            self.send(chat, "Новых заявок нет.", None).await;
            return Ok(());
        }
        let head = if total > PAGE {
            format!("Заявок: {total}, показаны последние {PAGE}.")
        } else {
            format!("Заявок: {total}.")
        };
        self.send(chat, &head, None).await;
        for row in rows {
            let (text, markup) = self.request_card(&row);
            self.send(chat, &text, markup).await;
        }
        Ok(())
    }

    async fn users(&self, chat: i64, edit: Option<i64>, page: i64) -> Result<(), BotError> {
        let (rows, total, waiting) = self
            .db(move |c| {
                let (rows, total) = access::list(c, State::Granted, PAGE, page * PAGE)?;
                Ok((rows, total, access::username_grants(c)?))
            })
            .await?;
        let pages = ((total + PAGE - 1) / PAGE).max(1);
        let mut lines = vec![format!("<b>Доступ открыт: {total}</b>")];
        if total > PAGE {
            lines[0].push_str(&format!(" · страница {} из {pages}", page + 1));
        }
        for (i, r) in rows.iter().enumerate() {
            lines.push(format!(
                "{}. {} · <code>{}</code> · {} · с {}",
                page * PAGE + i as i64 + 1,
                who(&r.user),
                r.user.id,
                escape(&self.title(&r.quiz)),
                self.date(r.updated_at)
            ));
        }
        if !waiting.is_empty() {
            lines.push(String::new());
            lines.push("<b>Ждут первого входа в бота</b>".to_owned());
            for (name, quiz) in &waiting {
                lines.push(format!("@{} · {}", escape(name), escape(&self.title(quiz))));
            }
        }
        lines.push(String::new());
        lines.push("Подробнее и закрыть доступ: /user @имя".to_owned());
        let mut nav = Vec::new();
        if page > 0 {
            nav.push(button("← Назад", &format!("us:{}", page - 1)));
        }
        if page + 1 < pages {
            nav.push(button("Дальше →", &format!("us:{}", page + 1)));
        }
        let markup = keyboard(if nav.is_empty() { vec![] } else { vec![nav] });
        match edit {
            Some(m) => self.edit(chat, m, &lines.join("\n"), markup).await,
            None => {
                self.send(chat, &lines.join("\n"), markup).await;
            }
        }
        Ok(())
    }

    async fn card(&self, chat: i64, arg: Option<&str>) -> Result<(), BotError> {
        let Some(arg) = arg else {
            self.send(
                chat,
                "Укажите человека: <code>/user @имя</code> или <code>/user id</code>",
                None,
            )
            .await;
            return Ok(());
        };
        match self.card_text(arg).await? {
            Some((text, markup)) => {
                self.send(chat, &text, markup).await;
            }
            None => {
                self.send(
                    chat,
                    &format!("{}: бот не знает этого человека.", escape(arg)),
                    None,
                )
                .await;
            }
        }
        Ok(())
    }

    async fn card_update(&self, chat: i64, message: i64, arg: &str) -> Result<(), BotError> {
        if let Some((text, markup)) = self.card_text(arg).await? {
            self.edit(chat, message, &text, markup).await;
        }
        Ok(())
    }

    async fn card_text(&self, arg: &str) -> Result<Option<(String, Option<Value>)>, BotError> {
        let target = match arg.strip_prefix('@') {
            Some(n) => match access::clean_username(n) {
                Some(n) => Target::Name(n),
                None => return Ok(None),
            },
            None => match arg.parse::<i64>() {
                Ok(id) => Target::Id(id),
                Err(_) => return Ok(None),
            },
        };
        let Some(user) = self.find(&target).await? else {
            return Ok(None);
        };
        let uid = user.id;
        let (rows, sessions) = self
            .db(move |c| {
                Ok((
                    access::user_access(c, uid)?,
                    access::sessions(c, uid, unix_now())?,
                ))
            })
            .await?;
        let mut lines = vec![
            format!("<b>{}</b>", who(&user)),
            format!("Telegram id: <code>{}</code>", user.id),
            String::new(),
        ];
        let mut buttons = Vec::new();
        if rows.is_empty() {
            lines.push("Доступов и заявок нет.".to_owned());
        }
        for r in &rows {
            let title = escape(&self.title(&r.quiz));
            match r.state {
                State::Granted => {
                    lines.push(format!(
                        "🔓 «{title}» – открыт с {}",
                        self.date(r.updated_at)
                    ));
                    buttons.push(vec![button(
                        &format!("Закрыть «{}»", self.title(&r.quiz)),
                        &format!("rv:{}", r.id),
                    )]);
                }
                State::Pending => {
                    lines.push(format!("«{title}» – заявка от {}", self.date(r.updated_at)));
                    buttons.push(vec![
                        button("Выдать", &format!("ag:{}", r.id)),
                        button("Отклонить", &format!("ad:{}", r.id)),
                    ]);
                }
                State::Denied => {
                    lines.push(format!(
                        "❌ «{title}» – отказано {}",
                        self.date(r.updated_at)
                    ));
                }
            }
        }
        lines.push(String::new());
        lines.push(format!(
            "Входы на сайте: {} из {}",
            sessions.len(),
            access::MAX_SESSIONS
        ));
        for s in &sessions {
            lines.push(format!(
                "· {} – {}",
                escape(&s.device),
                self.time(s.seen_at)
            ));
        }
        Ok(Some((lines.join("\n"), keyboard(buttons))))
    }
}

const WRONG_CODE: &str = "Код не подошёл: он неверный или устарел (код действует 5 минут). Начните вход на сайте ещё раз.";

const EXPIRED: &str =
    "Ссылка для входа устарела (она действует 5 минут). Начните вход на сайте ещё раз.";

const DESCRIPTION: &str = "Вход на сайт MahiEar – тренажёр для подготовки к музыкальной викторине. \
     Бот подтверждает вход и открывает доступ к закрытым викторинам. ear.mahiron.online";

const SHORT_DESCRIPTION: &str = "Вход и доступ к викторинам MahiEar · ear.mahiron.online";

fn backoff(failures: u32) -> Duration {
    let secs = 3u64.saturating_mul(1u64 << failures.min(7).saturating_sub(1));
    Duration::from_secs(secs.min(300))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_parsed() {
        let c = parse_command("/grant @anna  @boris x", Some("MahiEar_access_bot")).expect("cmd");
        assert_eq!(c.name, "grant");
        assert_eq!(c.args, ["@anna", "@boris", "x"]);
        let c = parse_command(
            "/Start@mahiear_access_bot login_x",
            Some("MahiEar_access_bot"),
        )
        .expect("cmd");
        assert_eq!(c.name, "start");
        assert!(parse_command("/start@other_bot", Some("MahiEar_access_bot")).is_none());
        assert!(parse_command("hello", None).is_none());
        assert!(parse_command("", None).is_none());
    }

    #[test]
    fn html_is_escaped() {
        assert_eq!(escape("<b>&\""), "&lt;b&gt;&amp;&quot;");
        let u = TgUser {
            id: 1,
            first_name: "<A>".into(),
            last_name: None,
            username: Some("anna_p".into()),
        };
        assert_eq!(who(&u), "&lt;A&gt; (@anna_p)");
    }

    #[test]
    fn texts_have_no_long_dash() {
        for t in [EXPIRED, DESCRIPTION, SHORT_DESCRIPTION] {
            assert!(!t.contains('\u{2014}'));
        }
        assert!(SHORT_DESCRIPTION.chars().count() <= 120);
        assert!(DESCRIPTION.chars().count() <= 512);
    }

    #[test]
    fn backoff_is_capped() {
        assert_eq!(backoff(1), Duration::from_secs(3));
        assert_eq!(backoff(100), Duration::from_secs(192));
    }
}
