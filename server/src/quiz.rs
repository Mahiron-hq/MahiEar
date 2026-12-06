use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::catalog::Manifest;

// The quiz that existed before the site had several; old addresses and old clients map to it.
pub const LEGACY_CODE: &str = "weber-schubert";
pub const LEGACY_TITLE: &str = "Вебер и Шуберт";
pub const REGISTRY_FILE: &str = "quizzes.json";

const MAX_QUIZZES: usize = 100;
const MAX_CODE: usize = 64;
const MAX_TITLE: usize = 120;

// first path segments the site already uses
const RESERVED: &[&str] = &[
    "a",
    "api",
    "assets",
    "errors",
    "icons",
    "prep",
    "select",
    "playlist",
    "stats",
    "settings",
    "data",
    "order",
    "index",
    "admin",
    "static",
    "well-known",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    Public,
    Unlisted,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    Open,
    Telegram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cadence {
    Daily,
    Weekly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuizInfo {
    pub code: String,
    pub title: String,
    #[serde(default = "default_visibility")]
    pub visibility: Visibility,
    #[serde(default)]
    pub finished: bool,
    #[serde(default = "default_cadence")]
    pub report: Cadence,
    #[serde(default = "default_access")]
    pub access: Access,
}

fn default_visibility() -> Visibility {
    Visibility::Public
}

fn default_cadence() -> Cadence {
    Cadence::Daily
}

fn default_access() -> Access {
    Access::Open
}

impl QuizInfo {
    pub fn reachable(&self) -> bool {
        self.visibility != Visibility::Hidden
    }

    pub fn listed(&self) -> bool {
        self.visibility == Visibility::Public
    }

    pub fn restricted(&self) -> bool {
        self.access == Access::Telegram
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
    #[error("{REGISTRY_FILE}: {0}")]
    Syntax(String),
    #[error("{REGISTRY_FILE}: список викторин пуст")]
    Empty,
    #[error("{REGISTRY_FILE}: больше {MAX_QUIZZES} викторин")]
    TooMany,
    #[error("{REGISTRY_FILE}: неправильный код «{0}» (латиница в нижнем регистре, цифры и дефисы)")]
    BadCode(String),
    #[error("{REGISTRY_FILE}: код «{0}» занят адресом сайта")]
    ReservedCode(String),
    #[error("{REGISTRY_FILE}: код «{0}» повторяется")]
    DuplicateCode(String),
    #[error("{REGISTRY_FILE}: у викторины «{0}» пустое или слишком длинное название")]
    BadTitle(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RegistryFile {
    quizzes: Vec<QuizInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registry {
    pub quizzes: Vec<QuizInfo>,
}

pub fn is_code(code: &str) -> bool {
    !code.is_empty()
        && code.len() <= MAX_CODE
        && code.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

impl Registry {
    pub fn legacy_default() -> Self {
        Self {
            quizzes: vec![QuizInfo {
                code: LEGACY_CODE.to_owned(),
                title: LEGACY_TITLE.to_owned(),
                visibility: Visibility::Public,
                finished: false,
                report: Cadence::Daily,
                access: Access::Open,
            }],
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, RegistryError> {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let file: RegistryFile =
            serde_json::from_slice(bytes).map_err(|e| RegistryError::Syntax(e.to_string()))?;
        let mut quizzes = file.quizzes;
        if quizzes.is_empty() {
            return Err(RegistryError::Empty);
        }
        if quizzes.len() > MAX_QUIZZES {
            return Err(RegistryError::TooMany);
        }
        let mut seen = std::collections::HashSet::new();
        for q in &mut quizzes {
            q.code = q.code.trim().to_owned();
            q.title = q.title.split_whitespace().collect::<Vec<_>>().join(" ");
            if !is_code(&q.code) {
                return Err(RegistryError::BadCode(q.code.clone()));
            }
            if RESERVED.contains(&q.code.as_str()) {
                return Err(RegistryError::ReservedCode(q.code.clone()));
            }
            if !seen.insert(q.code.clone()) {
                return Err(RegistryError::DuplicateCode(q.code.clone()));
            }
            if q.title.is_empty()
                || q.title.chars().count() > MAX_TITLE
                || q.title.chars().any(char::is_control)
            {
                return Err(RegistryError::BadTitle(q.code.clone()));
            }
        }
        Ok(Self { quizzes })
    }
}

#[derive(Debug, Clone)]
pub struct Quiz {
    pub info: QuizInfo,
    pub manifest: Arc<Manifest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioGate {
    Open,
    // only quizzes behind Telegram access use this file
    Restricted(Vec<String>),
    Hidden,
}

#[derive(Debug, Clone, Default)]
pub struct Site {
    pub quizzes: Vec<Quiz>,
}

impl Site {
    pub fn get(&self, code: &str) -> Option<&Quiz> {
        self.quizzes.iter().find(|q| q.info.code == code)
    }

    // A quiz that can be opened by its address (public or unlisted).
    pub fn reachable(&self, code: &str) -> Option<&Quiz> {
        self.get(code).filter(|q| q.info.reachable())
    }

    pub fn listed(&self) -> impl Iterator<Item = &Quiz> {
        self.quizzes.iter().filter(|q| q.info.listed())
    }

    pub fn legacy(&self) -> Option<&Quiz> {
        self.reachable(LEGACY_CODE)
    }

    // Hidden quizzes must not leak their audio; anything else on disk may still be in use.
    pub fn audio_allowed(&self, id: &str) -> bool {
        !matches!(self.audio_gate(id), AudioGate::Hidden)
    }

    pub fn audio_gate(&self, id: &str) -> AudioGate {
        let mut hidden = false;
        let mut restricted = Vec::new();
        for q in &self.quizzes {
            if q.manifest.contains(id) {
                if !q.info.reachable() {
                    hidden = true;
                } else if q.info.restricted() {
                    restricted.push(q.info.code.clone());
                } else {
                    return AudioGate::Open;
                }
            }
        }
        if !restricted.is_empty() {
            AudioGate::Restricted(restricted)
        } else if hidden {
            AudioGate::Hidden
        } else {
            AudioGate::Open
        }
    }

    pub fn restricted(&self) -> impl Iterator<Item = &Quiz> {
        self.quizzes
            .iter()
            .filter(|q| q.info.reachable() && q.info.restricted())
    }

    pub fn registry(&self) -> Registry {
        Registry {
            quizzes: self.quizzes.iter().map(|q| q.info.clone()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Track;

    fn parse(s: &str) -> Result<Registry, RegistryError> {
        Registry::parse(s.as_bytes())
    }

    #[test]
    fn parses_with_defaults() {
        let r = parse(r#"{"quizzes":[{"code":"a-b","title":"  Мендельсон,   Шуман "}]}"#)
            .expect("valid");
        let q = &r.quizzes[0];
        assert_eq!(q.title, "Мендельсон, Шуман");
        assert_eq!(q.visibility, Visibility::Public);
        assert_eq!(q.report, Cadence::Daily);
        assert!(!q.finished);
    }

    #[test]
    fn parses_every_field_and_keeps_order() {
        let r = parse(
            r#"{"quizzes":[
                {"code":"new","title":"Новая","visibility":"unlisted","report":"daily"},
                {"code":"weber-schubert","title":"Вебер и Шуберт","finished":true,"report":"weekly","visibility":"hidden"}
            ]}"#,
        )
        .expect("valid");
        assert_eq!(r.quizzes[0].code, "new");
        assert_eq!(r.quizzes[0].visibility, Visibility::Unlisted);
        assert_eq!(r.quizzes[1].report, Cadence::Weekly);
        assert!(r.quizzes[1].finished);
        assert_eq!(r.quizzes[1].visibility, Visibility::Hidden);
    }

    #[test]
    fn accepts_a_byte_order_mark() {
        let mut bytes = b"\xef\xbb\xbf".to_vec();
        bytes.extend_from_slice(br#"{"quizzes":[{"code":"x","title":"X"}]}"#);
        assert!(Registry::parse(&bytes).is_ok());
    }

    #[test]
    fn rejects_typos_and_bad_values() {
        assert!(matches!(
            parse(r#"{"quizzes":[{"code":"x","title":"X","visibilty":"hidden"}]}"#),
            Err(RegistryError::Syntax(_))
        ));
        assert!(matches!(
            parse(r#"{"quizzes":[{"code":"x","title":"X","visibility":"secret"}]}"#),
            Err(RegistryError::Syntax(_))
        ));
        assert!(matches!(
            parse(r#"{"quizzes":[{"code":"x","title":"X","report":"hourly"}]}"#),
            Err(RegistryError::Syntax(_))
        ));
        assert!(matches!(
            parse(r#"{"quizzes":[{"code":"x"}]}"#),
            Err(RegistryError::Syntax(_))
        ));
        assert!(matches!(parse("not json"), Err(RegistryError::Syntax(_))));
        assert!(matches!(parse(""), Err(RegistryError::Syntax(_))));
        assert!(matches!(parse("[]"), Err(RegistryError::Syntax(_))));
        assert!(matches!(
            parse(r#"{"quizzes":[],"extra":1}"#),
            Err(RegistryError::Syntax(_))
        ));
        assert_eq!(parse(r#"{"quizzes":[]}"#), Err(RegistryError::Empty));
    }

    #[test]
    fn rejects_bad_codes() {
        for code in [
            "",
            "-a",
            "a-",
            "a--b",
            "A",
            "a_b",
            "a b",
            "a/b",
            "..",
            "a.b",
            "ä",
            "кириллица",
            "a\u{0}",
            &"a".repeat(65),
        ] {
            let json = serde_json::json!({"quizzes":[{"code": code, "title":"X"}]}).to_string();
            assert!(
                matches!(parse(&json), Err(RegistryError::BadCode(_))),
                "{code:?}"
            );
        }
        assert!(is_code(&"a".repeat(64)));
        assert!(is_code("2026-12"));
    }

    #[test]
    fn rejects_reserved_and_duplicate_codes() {
        for code in [
            "prep", "api", "a", "assets", "settings", "order", "playlist",
        ] {
            let json = serde_json::json!({"quizzes":[{"code": code, "title":"X"}]}).to_string();
            assert_eq!(parse(&json), Err(RegistryError::ReservedCode(code.into())));
        }
        assert_eq!(
            parse(r#"{"quizzes":[{"code":"x","title":"X"},{"code":" x ","title":"Y"}]}"#),
            Err(RegistryError::DuplicateCode("x".into()))
        );
    }

    #[test]
    fn rejects_bad_titles() {
        for title in ["", "   ", "a\nb", "a\u{7}"] {
            let json = serde_json::json!({"quizzes":[{"code":"x","title": title}]}).to_string();
            let r = parse(&json);
            // whitespace inside is collapsed, so only empty or control-only titles stay bad
            if title == "a\nb" {
                assert_eq!(r.expect("collapsed").quizzes[0].title, "a b");
            } else {
                assert_eq!(r, Err(RegistryError::BadTitle("x".into())), "{title:?}");
            }
        }
        let long =
            serde_json::json!({"quizzes":[{"code":"x","title": "я".repeat(121)}]}).to_string();
        assert_eq!(parse(&long), Err(RegistryError::BadTitle("x".into())));
    }

    #[test]
    fn rejects_too_many() {
        let list: Vec<_> = (0..101)
            .map(|i| serde_json::json!({"code": format!("q{i}"), "title": "X"}))
            .collect();
        let json = serde_json::json!({ "quizzes": list }).to_string();
        assert_eq!(parse(&json), Err(RegistryError::TooMany));
    }

    fn quiz(code: &str, visibility: Visibility, ids: &[&str]) -> Quiz {
        Quiz {
            info: QuizInfo {
                code: code.into(),
                title: code.into(),
                visibility,
                finished: false,
                report: Cadence::Daily,
                access: Access::Open,
            },
            manifest: Arc::new(Manifest::new(
                ids.iter()
                    .map(|id| Track {
                        id: (*id).into(),
                        composer: "C".into(),
                        work: "W".into(),
                        part: None,
                        section: None,
                        duration: 1.0,
                        gain: 0.0,
                    })
                    .collect(),
            )),
        }
    }

    #[test]
    fn site_lookups_respect_visibility() {
        let site = Site {
            quizzes: vec![
                quiz("pub", Visibility::Public, &["a", "shared"]),
                quiz("link", Visibility::Unlisted, &["b"]),
                quiz("secret", Visibility::Hidden, &["c", "shared"]),
            ],
        };
        assert!(site.reachable("pub").is_some());
        assert!(site.reachable("link").is_some());
        assert!(site.reachable("secret").is_none());
        assert!(site.get("secret").is_some());
        assert_eq!(
            site.listed()
                .map(|q| q.info.code.as_str())
                .collect::<Vec<_>>(),
            ["pub"]
        );
        assert!(site.legacy().is_none());
        assert!(site.audio_allowed("a"));
        assert!(site.audio_allowed("b"));
        assert!(!site.audio_allowed("c"));
        assert!(site.audio_allowed("shared"));
        assert!(site.audio_allowed("unknown-old-file"));
    }

    #[test]
    fn audio_of_restricted_quizzes_needs_access() {
        let mut closed = quiz("closed", Visibility::Public, &["x", "both", "hid"]);
        closed.info.access = Access::Telegram;
        let mut closed2 = quiz("closed2", Visibility::Unlisted, &["x"]);
        closed2.info.access = Access::Telegram;
        let site = Site {
            quizzes: vec![
                quiz("open", Visibility::Public, &["both"]),
                closed,
                closed2,
                quiz("secret", Visibility::Hidden, &["hid", "c"]),
            ],
        };
        assert_eq!(site.audio_gate("both"), AudioGate::Open);
        assert_eq!(
            site.audio_gate("x"),
            AudioGate::Restricted(vec!["closed".into(), "closed2".into()])
        );
        assert_eq!(
            site.audio_gate("hid"),
            AudioGate::Restricted(vec!["closed".into()])
        );
        assert_eq!(site.audio_gate("c"), AudioGate::Hidden);
        assert_eq!(site.audio_gate("unknown"), AudioGate::Open);
        assert!(site.audio_allowed("x"));
        assert_eq!(site.restricted().count(), 2);
        let r =
            parse(r#"{"quizzes":[{"code":"x","title":"X","access":"telegram"}]}"#).expect("valid");
        assert!(r.quizzes[0].restricted());
        assert!(parse(r#"{"quizzes":[{"code":"x","title":"X","access":"vip"}]}"#).is_err());
    }

    #[test]
    fn legacy_default_is_the_old_quiz() {
        let r = Registry::legacy_default();
        assert_eq!(r.quizzes.len(), 1);
        assert_eq!(r.quizzes[0].code, LEGACY_CODE);
        assert!(is_code(LEGACY_CODE));
        assert!(!RESERVED.contains(&LEGACY_CODE));
    }
}

#[cfg(test)]
pub mod sample {
    use super::*;
    use crate::catalog::Track;

    pub const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
    pub const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbb";
    pub const C: &str = "cccccccccccccccccccccccc";
    pub const N1: &str = "111111111111111111111111";
    pub const N2: &str = "222222222222222222222222";
    pub const L1: &str = "333333333333333333333333";
    pub const H1: &str = "444444444444444444444444";

    pub fn track(
        id: &str,
        composer: &str,
        work: &str,
        part: Option<&str>,
        section: Option<&str>,
    ) -> Track {
        Track {
            id: id.into(),
            composer: composer.into(),
            work: work.into(),
            part: part.map(Into::into),
            section: section.map(Into::into),
            duration: 30.0,
            gain: 0.0,
        }
    }

    pub fn quiz(
        code: &str,
        title: &str,
        visibility: Visibility,
        finished: bool,
        tracks: Vec<Track>,
    ) -> Quiz {
        Quiz {
            info: QuizInfo {
                code: code.into(),
                title: title.into(),
                visibility,
                finished,
                report: Cadence::Daily,
                access: Access::Open,
            },
            manifest: Arc::new(if tracks.is_empty() {
                Manifest::empty()
            } else {
                Manifest::new(tracks)
            }),
        }
    }

    pub fn site() -> Site {
        Site {
            quizzes: vec![
                quiz(
                    "new-one",
                    "Мендельсон, Шуман, Берлиоз",
                    Visibility::Public,
                    false,
                    vec![
                        track(
                            N1,
                            "Мендельсон",
                            "Сон в летнюю ночь",
                            Some("Увертюра"),
                            None,
                        ),
                        track(N2, "Шуман", "Карнавал", None, None),
                    ],
                ),
                quiz(
                    LEGACY_CODE,
                    LEGACY_TITLE,
                    Visibility::Public,
                    true,
                    vec![
                        track(
                            A,
                            "Вебер",
                            "Вольный стрелок",
                            Some("Увертюра"),
                            Some("Тема леса"),
                        ),
                        track(
                            B,
                            "Вебер",
                            "Вольный стрелок",
                            Some("№3 Ария <Макса> & хор"),
                            None,
                        ),
                        track(C, "Шуберт", "Липа", None, None),
                    ],
                ),
                quiz(
                    "link",
                    "По ссылке",
                    Visibility::Unlisted,
                    false,
                    vec![track(L1, "X", "Y", None, None)],
                ),
                quiz(
                    "secret",
                    "Скрытая",
                    Visibility::Hidden,
                    false,
                    vec![track(H1, "S", "T", None, None)],
                ),
                quiz("empty", "Пустая", Visibility::Public, false, vec![]),
            ],
        }
    }
}
