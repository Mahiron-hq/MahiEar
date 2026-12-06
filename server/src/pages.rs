use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha2::{Digest, Sha256};

use crate::catalog::is_audio_id;
use crate::quiz::{Quiz, Site};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuizView {
    Home,
    Prep,
    Result,
    Select,
    Playlist,
    Track(String),
    Stats,
}

#[derive(Debug, Clone)]
pub enum Page<'a> {
    Chooser,
    Quiz(&'a Quiz, QuizView),
    Settings,
    Data,
    Order,
    Redirect(String),
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageMeta {
    pub title: String,
    pub description: String,
    pub canonical: Option<String>,
    pub indexable: bool,
    pub found: bool,
}

pub const SITE_DESCRIPTION: &str = "Узнавайте музыкальные отрывки на слух: полный прогон в случайном порядке, самопроверка, плейлист и работа без интернета.";
pub const PREP_DESCRIPTION: &str =
    "Тренировка узнавания музыкальных отрывков на слух. Название каждого отрывка скрыто до ответа.";
const STATS_DESCRIPTION: &str = "Личная статистика подготовки: пройденные прогоны и отрывки, которые чаще всего не удаётся узнать.";

pub fn normalize(path: &str) -> &str {
    let p = if path.len() > 1 {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    if p == "/index.html" { "/" } else { p }
}

const QUIZ_VIEWS: [(&str, QuizView); 9] = [
    ("", QuizView::Home),
    ("prep", QuizView::Prep),
    ("prep/selective", QuizView::Prep),
    ("prep/random", QuizView::Prep),
    ("prep/result", QuizView::Result),
    ("prep/selective/result", QuizView::Result),
    ("prep/random/result", QuizView::Result),
    ("select", QuizView::Select),
    ("playlist", QuizView::Playlist),
];

fn view_of(rest: &str) -> Option<QuizView> {
    if rest == "stats" {
        return Some(QuizView::Stats);
    }
    if let Some((_, v)) = QUIZ_VIEWS.iter().find(|(p, _)| *p == rest) {
        return Some(v.clone());
    }
    rest.strip_prefix("playlist/")
        .filter(|id| is_audio_id(id))
        .map(|id| QuizView::Track(id.to_owned()))
}

pub fn is_quiz_view(sub: &str) -> bool {
    view_of(sub).is_some()
}

// addresses of the single-quiz site, now inside the old quiz
fn is_legacy_path(p: &str) -> bool {
    p.strip_prefix('/')
        .and_then(view_of)
        .is_some_and(|v| v != QuizView::Home)
}

pub fn resolve<'a>(path: &str, site: &'a Site) -> Page<'a> {
    let p = normalize(path);
    match p {
        "/" => return Page::Chooser,
        "/settings" => return Page::Settings,
        "/data" => return Page::Data,
        "/order" => return Page::Order,
        _ => {}
    }
    if is_legacy_path(p) {
        return match site.legacy() {
            Some(q) => Page::Redirect(format!("/{}{p}", q.info.code)),
            None => Page::Missing,
        };
    }
    let Some(rest) = p.strip_prefix('/') else {
        return Page::Missing;
    };
    let (code, sub) = rest.split_once('/').unwrap_or((rest, ""));
    let Some(q) = site.reachable(code) else {
        return Page::Missing;
    };
    match view_of(sub) {
        Some(QuizView::Track(id)) if !q.manifest.contains(&id) => Page::Missing,
        Some(v) => Page::Quiz(q, v),
        None => Page::Missing,
    }
}

pub fn quiz_path(q: &Quiz, sub: &str) -> String {
    if sub.is_empty() {
        format!("/{}", q.info.code)
    } else {
        format!("/{}/{sub}", q.info.code)
    }
}

fn page(title: &str, description: &str, canonical: &str, indexable: bool) -> PageMeta {
    PageMeta {
        title: title.to_owned(),
        description: description.to_owned(),
        canonical: Some(canonical.to_owned()),
        indexable,
        found: true,
    }
}

pub fn quiz_description(q: &Quiz) -> String {
    let n = q.manifest.tracks.len();
    if n == 0 {
        format!(
            "Подготовка к музыкальной викторине «{}»: случайные прогоны с самопроверкой, плейлист и работа без интернета.",
            q.info.title
        )
    } else {
        format!(
            "Подготовка к музыкальной викторине «{}»: {}, случайные прогоны с самопроверкой, плейлист и работа без интернета.",
            q.info.title,
            crate::content::plural(n, "отрывок", "отрывка", "отрывков")
        )
    }
}

pub fn meta_for(page_: &Page<'_>) -> PageMeta {
    match page_ {
        Page::Chooser => page(
            "MahiEar · Подготовка к музыкальной викторине",
            SITE_DESCRIPTION,
            "/",
            true,
        ),
        Page::Settings => page(
            "Настройки · MahiEar",
            "Задержка показа названия, автопереход, выравнивание громкости, работа в фоне и без интернета.",
            "/settings",
            false,
        ),
        Page::Order => page(
            "Заказать подготовку к музыкальной викторине · MahiEar",
            &format!(
                "Тренажёр как MahiEar под список произведений вашей викторины: {}\u{a0}₽, до 150 отрывков, срок до трёх дней.",
                crate::content::rub(crate::content::ORDER_PRICE)
            ),
            "/order",
            true,
        ),
        Page::Data => page(
            "О данных · MahiEar",
            "Что MahiEar хранит на устройстве и на сервере и как удалить эти данные.",
            "/data",
            true,
        ),
        Page::Quiz(q, view) => {
            let t = &q.info.title;
            let listed = q.info.listed();
            let playlist_desc = format!(
                "Все отрывки викторины «{t}» с открытыми названиями: поиск, повтор, перемешивание и работа без интернета."
            );
            match view {
                QuizView::Home => page(
                    &format!("MahiEar · {t}"),
                    &quiz_description(q),
                    &quiz_path(q, ""),
                    listed,
                ),
                QuizView::Prep => page(
                    &format!("Подготовка · MahiEar · {t}"),
                    PREP_DESCRIPTION,
                    &quiz_path(q, "prep"),
                    false,
                ),
                QuizView::Result => page(
                    &format!("Итоги · MahiEar · {t}"),
                    PREP_DESCRIPTION,
                    &quiz_path(q, "prep"),
                    false,
                ),
                QuizView::Select => page(
                    &format!("Выборочная подготовка · MahiEar · {t}"),
                    &format!(
                        "Подготовка только по выбранным композиторам и произведениям викторины «{t}»: тот же случайный порядок и самопроверка."
                    ),
                    &quiz_path(q, "select"),
                    listed,
                ),
                QuizView::Playlist => page(
                    &format!("Плейлист · MahiEar · {t}"),
                    &playlist_desc,
                    &quiz_path(q, "playlist"),
                    listed,
                ),
                QuizView::Track(id) => {
                    let name = q
                        .manifest
                        .tracks
                        .iter()
                        .find(|x| &x.id == id)
                        .map_or_else(|| t.clone(), |x| x.title());
                    page(
                        &format!("{name} · MahiEar"),
                        &playlist_desc,
                        &quiz_path(q, "playlist"),
                        false,
                    )
                }
                QuizView::Stats => page(
                    &format!("Статистика · MahiEar · {t}"),
                    STATS_DESCRIPTION,
                    &quiz_path(q, "stats"),
                    false,
                ),
            }
        }
        Page::Redirect(_) | Page::Missing => PageMeta {
            title: "Страница не найдена · MahiEar".to_owned(),
            description: "Такой страницы на сайте MahiEar нет.".to_owned(),
            canonical: None,
            indexable: false,
            found: false,
        },
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
pub fn head_tags(meta: &PageMeta, base: &str, ld: &[serde_json::Value]) -> String {
    let title = escape(&meta.title);
    let desc = escape(&meta.description);
    let image = format!("{base}/og-image.png");
    let alt = "Надпись MahiEar и подпись «Подготовка к музыкальной викторине» на тёмном фоне";
    let mut t = vec![
        format!("<title>{title}</title>"),
        format!(r#"<meta name="description" content="{desc}" />"#),
        format!(
            r#"<meta name="robots" content="{}" />"#,
            if meta.indexable {
                "index, follow"
            } else {
                "noindex, follow"
            }
        ),
        r#"<meta property="og:site_name" content="MahiEar" />"#.to_owned(),
        r#"<meta property="og:type" content="website" />"#.to_owned(),
        r#"<meta property="og:locale" content="ru_RU" />"#.to_owned(),
        format!(r#"<meta property="og:title" content="{title}" />"#),
        format!(r#"<meta property="og:description" content="{desc}" />"#),
        format!(r#"<meta property="og:image" content="{image}" />"#),
        r#"<meta property="og:image:type" content="image/png" />"#.to_owned(),
        r#"<meta property="og:image:width" content="1200" />"#.to_owned(),
        r#"<meta property="og:image:height" content="630" />"#.to_owned(),
        format!(r#"<meta property="og:image:alt" content="{alt}" />"#),
        r#"<meta name="twitter:card" content="summary_large_image" />"#.to_owned(),
        format!(r#"<meta name="twitter:title" content="{title}" />"#),
        format!(r#"<meta name="twitter:description" content="{desc}" />"#),
        format!(r#"<meta name="twitter:image" content="{image}" />"#),
        format!(r#"<meta name="twitter:image:alt" content="{alt}" />"#),
    ];
    if let Some(c) = &meta.canonical {
        let url = format!("{base}{c}");
        t.push(format!(r#"<meta property="og:url" content="{url}" />"#));
        t.push(format!(r#"<link rel="canonical" href="{url}" />"#));
    }
    for v in ld {
        let json = v.to_string().replace('<', "\\u003c");
        t.push(format!(
            r#"<script type="application/ld+json">{json}</script>"#
        ));
    }
    t.join("\n    ")
}

const ABOUT_START: &str = "<!--about-->";
const ABOUT_END: &str = "<!--/about-->";

fn replace_about(html: String, about: Option<&str>) -> String {
    let Some(about) = about else { return html };
    match (html.find(ABOUT_START), html.find(ABOUT_END)) {
        (Some(a), Some(b)) if a < b => {
            format!("{}{}{}", &html[..a + ABOUT_START.len()], about, &html[b..])
        }
        _ => html,
    }
}

pub fn render(
    shell: &str,
    meta: &PageMeta,
    base: &str,
    ld: &[serde_json::Value],
    about: Option<&str>,
) -> String {
    let tags = head_tags(meta, base, ld);
    let html = if let (Some(start), Some(end)) = (shell.find("<title>"), shell.find("</title>"))
        && start < end
    {
        let end = end + "</title>".len();
        format!("{}{}{}", &shell[..start], tags, &shell[end..])
    } else {
        match shell.find("</head>") {
            Some(i) => format!("{}{}\n  {}", &shell[..i], tags, &shell[i..]),
            None => shell.to_owned(),
        }
    };
    replace_about(html, about)
}
pub fn inline_style_hashes(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(open) = rest.find("<style>") {
        let body = &rest[open + "<style>".len()..];
        let Some(close) = body.find("</style>") else {
            break;
        };
        let digest = Sha256::digest(&body.as_bytes()[..close]);
        out.push(format!("'sha256-{}'", STANDARD.encode(digest)));
        rest = &body[close..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quiz::LEGACY_CODE;
    use crate::quiz::sample::{self, A, H1, L1, N1};

    const SHELL: &str =
        "<html><head>\n<title>MahiEar</title>\n<style>a{}</style></head><body></body></html>";

    fn meta(path: &str) -> PageMeta {
        let site = sample::site();
        meta_for(&resolve(path, &site))
    }

    fn kind(path: &str) -> String {
        let site = sample::site();
        match resolve(path, &site) {
            Page::Chooser => "chooser".into(),
            Page::Quiz(q, v) => format!("{}:{v:?}", q.info.code),
            Page::Settings => "settings".into(),
            Page::Data => "data".into(),
            Page::Order => "order".into(),
            Page::Redirect(to) => format!("-> {to}"),
            Page::Missing => "missing".into(),
        }
    }

    #[test]
    fn resolves_global_pages() {
        assert_eq!(kind("/"), "chooser");
        assert_eq!(kind("/index.html"), "chooser");
        assert_eq!(kind("//"), "chooser");
        assert_eq!(kind("/settings/"), "settings");
        assert_eq!(kind("/data"), "data");
        assert_eq!(kind("/order"), "order");
    }

    #[test]
    fn resolves_quiz_pages() {
        assert_eq!(kind("/new-one"), "new-one:Home");
        assert_eq!(kind("/new-one/"), "new-one:Home");
        assert_eq!(kind("/new-one/prep"), "new-one:Prep");
        assert_eq!(kind("/new-one/prep/random"), "new-one:Prep");
        assert_eq!(kind("/new-one/prep/selective/result"), "new-one:Result");
        assert_eq!(kind("/new-one/select"), "new-one:Select");
        assert_eq!(kind("/new-one/playlist"), "new-one:Playlist");
        assert_eq!(kind("/new-one/stats"), "new-one:Stats");
        assert_eq!(
            kind(&format!("/new-one/playlist/{N1}")),
            format!("new-one:Track({N1:?})")
        );
        assert_eq!(kind("/link/playlist"), "link:Playlist");
    }

    #[test]
    fn old_addresses_redirect_into_the_old_quiz() {
        for p in [
            "/prep",
            "/prep/",
            "/prep/selective",
            "/prep/random",
            "/prep/result",
            "/prep/selective/result",
            "/prep/random/result",
            "/select",
            "/playlist",
            "/stats",
        ] {
            assert_eq!(kind(p), format!("-> /{LEGACY_CODE}{}", normalize(p)), "{p}");
        }
        assert_eq!(
            kind(&format!("/playlist/{A}")),
            format!("-> /{LEGACY_CODE}/playlist/{A}")
        );
        // an old link to an excerpt that no longer exists still redirects and then gets 404
        assert_eq!(
            kind("/playlist/0123456789abcdef01234567"),
            format!("-> /{LEGACY_CODE}/playlist/0123456789abcdef01234567")
        );
        assert_eq!(kind("/playlist/../etc"), "missing");
    }

    #[test]
    fn old_addresses_are_missing_without_the_old_quiz() {
        let mut site = sample::site();
        site.quizzes.retain(|q| q.info.code != LEGACY_CODE);
        assert!(matches!(resolve("/prep", &site), Page::Missing));
        assert!(matches!(resolve("/playlist", &site), Page::Missing));
        assert!(matches!(resolve("/", &site), Page::Chooser));
    }

    #[test]
    fn unknown_hidden_and_odd_addresses_are_missing() {
        for p in [
            "/nope",
            "/secret",
            "/secret/playlist",
            &format!("/secret/playlist/{H1}"),
            &format!("/new-one/playlist/{A}"),
            &format!("/{LEGACY_CODE}/playlist/{}", A.to_uppercase()),
            "/new-one/prep/unknown",
            "/new-one/playlist/",
            "/new-one/stats/extra",
            "/new-one//prep",
            "/NEW-ONE",
            "/new-one/settings",
            "/new-one/order",
            "/%2e%2e",
            "/new-one/../weber-schubert",
            "",
            "relative",
        ] {
            assert_eq!(
                kind(p),
                if p == "/new-one/playlist/" {
                    "new-one:Playlist".to_owned()
                } else {
                    "missing".to_owned()
                },
                "{p:?}"
            );
        }
    }

    #[test]
    fn quiz_titles_follow_the_tab_scheme() {
        assert_eq!(
            meta("/new-one").title,
            "MahiEar · Мендельсон, Шуман, Берлиоз"
        );
        assert_eq!(
            meta("/new-one/playlist").title,
            "Плейлист · MahiEar · Мендельсон, Шуман, Берлиоз"
        );
        assert_eq!(
            meta("/new-one/prep/random").title,
            "Подготовка · MahiEar · Мендельсон, Шуман, Берлиоз"
        );
        assert_eq!(
            meta(&format!("/new-one/playlist/{N1}")).title,
            "Мендельсон - Сон в летнюю ночь - Увертюра · MahiEar"
        );
        assert_eq!(
            meta("/").title,
            "MahiEar · Подготовка к музыкальной викторине"
        );
        assert!(meta("/new-one").description.contains("2 отрывка"));
        assert!(!meta("/empty").description.contains("0 "));
    }

    #[test]
    fn indexing_follows_visibility_and_page_kind() {
        assert!(meta("/new-one").indexable);
        assert!(meta("/new-one/playlist").indexable);
        assert!(meta("/new-one/select").indexable);
        assert!(!meta("/new-one/prep").indexable);
        assert!(!meta("/new-one/stats").indexable);
        assert!(!meta(&format!("/new-one/playlist/{N1}")).indexable);
        assert!(!meta("/link").indexable);
        assert!(!meta("/link/playlist").indexable);
        assert!(meta("/link").found);
        assert!(!meta("/settings").indexable);
        assert!(meta("/order").indexable);
        assert!(meta("/order").description.contains("15\u{a0}000"));
    }

    #[test]
    fn prep_pages_stay_neutral() {
        for p in [
            "/new-one/prep",
            "/new-one/prep/selective",
            "/new-one/prep/result",
        ] {
            let m = meta(p);
            assert_eq!(m.description, PREP_DESCRIPTION);
            assert_eq!(m.canonical.as_deref(), Some("/new-one/prep"));
        }
        assert_eq!(
            meta(&format!("/new-one/playlist/{N1}"))
                .canonical
                .as_deref(),
            Some("/new-one/playlist")
        );
        assert_eq!(
            meta(&format!("/link/playlist/{L1}")).canonical.as_deref(),
            Some("/link/playlist")
        );
    }

    #[test]
    fn every_page_gets_full_preview_tags() {
        let html = render(
            SHELL,
            &meta("/new-one/playlist"),
            "https://ear.example",
            &[],
            None,
        );
        for needle in [
            "<title>Плейлист · MahiEar · Мендельсон, Шуман, Берлиоз</title>",
            r#"property="og:url" content="https://ear.example/new-one/playlist""#,
            r#"rel="canonical" href="https://ear.example/new-one/playlist""#,
            r#"property="og:image" content="https://ear.example/og-image.png""#,
            r#"name="twitter:card" content="summary_large_image""#,
            r#"property="og:locale" content="ru_RU""#,
            r#"content="index, follow""#,
        ] {
            assert!(html.contains(needle), "{needle}");
        }
        assert_eq!(html.matches("<title>").count(), 1);
    }

    #[test]
    fn titles_with_markup_are_escaped_in_the_head() {
        let mut site = sample::site();
        site.quizzes[0].info.title = r#"<script>"x" & y</script>"#.into();
        let m = meta_for(&resolve("/new-one", &site));
        let html = render(SHELL, &m, "https://ear.example", &[], None);
        assert!(!html.contains("<script>\"x\""));
        assert!(html.contains("&lt;script&gt;&quot;x&quot; &amp; y&lt;/script&gt;"));
    }

    #[test]
    fn unknown_pages_are_not_found_and_noindex() {
        let m = meta("/wdsf");
        assert!(!m.found && !m.indexable && m.canonical.is_none());
        let html = render(SHELL, &m, "https://ear.example", &[], None);
        assert!(html.contains(r#"content="noindex, follow""#));
        assert!(!html.contains("og:url"));
    }

    #[test]
    fn shells_without_title_or_head_still_render() {
        let m = meta("/");
        let no_title = render(
            "<html><head></head><body></body></html>",
            &m,
            "https://x",
            &[],
            None,
        );
        assert!(no_title.contains("<title>MahiEar · Подготовка"));
        assert_eq!(render("plain", &m, "https://x", &[], None), "plain");
        let reversed = render(
            "<html><head></title><title></head></html>",
            &m,
            "https://x",
            &[],
            None,
        );
        assert!(reversed.contains("<title>MahiEar"));
    }

    #[test]
    fn about_block_is_replaced() {
        let shell =
            "<html><head><title>x</title></head><body><!--about-->old<!--/about--></body></html>";
        let html = render(
            shell,
            &meta("/"),
            "https://ear.example",
            &[],
            Some("<h1>new</h1>"),
        );
        assert!(html.contains("<!--about--><h1>new</h1><!--/about-->"));
        assert!(!html.contains("old"));
        let ld = [serde_json::json!({"name": "</script>"})];
        let html = render(shell, &meta("/"), "https://ear.example", &ld, None);
        assert!(html.contains("\\u003c/script>") && html.contains("old"));
        let broken = "<body><!--/about-->x<!--about--></body>";
        assert_eq!(replace_about(broken.into(), Some("new")), broken);
    }

    #[test]
    fn hashes_inline_styles() {
        let h = inline_style_hashes(SHELL);
        assert_eq!(h.len(), 1);
        assert!(h[0].starts_with("'sha256-") && h[0].ends_with('\''));
        assert!(inline_style_hashes("<style>unclosed").is_empty());
        assert_eq!(
            inline_style_hashes("<style>a</style><style>a</style>").len(),
            2
        );
    }

    #[test]
    fn escapes_attribute_values() {
        assert_eq!(escape(r#"a"<b>&"#), "a&quot;&lt;b&gt;&amp;");
    }
}
