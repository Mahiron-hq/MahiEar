use serde_json::{Value, json};

use crate::catalog::{Manifest, Track};
use crate::pages::{Page, QuizView, quiz_path};
use crate::quiz::{Quiz, Site};

pub const SOURCE_URL: &str = "https://github.com/Mahiron-hq/MahiEar";
pub const CHANNEL_URL: &str = "https://t.me/mahiron_hq";
pub const ORDER_EMAIL: &str = "Mahiron.HQ@protonmail.com";
pub const ORDER_PRICE: u32 = 15_000;
pub const ORDER_PRICE_URGENT: u32 = 17_500;

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn rub(v: u32) -> String {
    let s = v.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(c);
    }
    out
}

pub fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
    let (m10, m100) = (n % 10, n % 100);
    let w = if m10 == 1 && m100 != 11 {
        one
    } else if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        few
    } else {
        many
    };
    format!("{n} {w}")
}

fn excerpt_label(t: &Track) -> String {
    let rest: Vec<&str> = [t.part.as_deref(), t.section.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    if rest.is_empty() {
        "отрывок".to_owned()
    } else {
        rest.join(" – ")
    }
}

struct Group<'a> {
    composer: &'a str,
    works: Vec<(&'a str, Vec<&'a Track>)>,
}

fn groups(m: &Manifest) -> Vec<Group<'_>> {
    let mut out: Vec<Group<'_>> = Vec::new();
    for b in &m.blocks {
        let tracks: Vec<&Track> = b
            .tracks
            .iter()
            .filter_map(|id| m.tracks.iter().find(|t| &t.id == id))
            .collect();
        match out.iter_mut().find(|g| g.composer == b.composer) {
            Some(g) => g.works.push((&b.work, tracks)),
            None => out.push(Group {
                composer: &b.composer,
                works: vec![(&b.work, tracks)],
            }),
        }
    }
    out
}

fn summary_list(m: &Manifest) -> String {
    let mut h = String::from("<ul>");
    for g in groups(m) {
        let works: Vec<String> = g
            .works
            .iter()
            .map(|(w, t)| {
                format!(
                    "«{}» ({})",
                    escape(w),
                    plural(t.len(), "отрывок", "отрывка", "отрывков")
                )
            })
            .collect();
        h.push_str(&format!(
            "<li><b>{}:</b> {}.</li>",
            escape(g.composer),
            works.join(", ")
        ));
    }
    h.push_str("</ul>");
    h
}

fn full_list(m: &Manifest) -> String {
    let mut h = String::new();
    for g in groups(m) {
        h.push_str(&format!("<h3>{}</h3><ul>", escape(g.composer)));
        for (work, tracks) in &g.works {
            h.push_str(&format!("<li><b>{}</b><ol>", escape(work)));
            for t in tracks {
                h.push_str(&format!("<li>{}</li>", escape(&excerpt_label(t))));
            }
            h.push_str("</ol></li>");
        }
        h.push_str("</ul>");
    }
    h
}

fn foot() -> String {
    format!(
        r#"<p><a href="/order">Заказать подготовку к своей викторине</a> · <a href="/data">О данных</a> · <a href="{SOURCE_URL}" rel="noopener noreferrer">Открытый код</a></p>"#
    )
}

fn counts(m: &Manifest) -> String {
    format!(
        "{}, {}",
        plural(m.tracks.len(), "отрывок", "отрывка", "отрывков"),
        plural(
            m.blocks.len(),
            "произведение",
            "произведения",
            "произведений"
        )
    )
}

const FINISHED: &str = "Подготовка завершена";

fn chooser(site: &Site) -> String {
    let mut h = String::from(
        "<h1>MahiEar – подготовка к музыкальной викторине</h1>\
         <p>MahiEar помогает научиться узнавать на слух отрывки классической музыки. Отрывки звучат в случайном порядке, \
         а название каждого скрыто, пока вы не попробуете узнать его сами. Сайт бесплатный, работает без регистрации и без интернета.</p>",
    );
    let listed: Vec<&Quiz> = site.listed().collect();
    if !listed.is_empty() {
        h.push_str("<h2>Викторины</h2><ul>");
        for q in listed {
            let mut line = format!(
                r#"<li><a href="{}">{}</a>"#,
                quiz_path(q, ""),
                escape(&q.info.title)
            );
            if !q.manifest.tracks.is_empty() {
                line.push_str(&format!(": {}", counts(&q.manifest)));
            }
            if q.info.finished {
                line.push_str(&format!(" ({})", FINISHED.to_lowercase()));
            }
            line.push_str("</li>");
            h.push_str(&line);
        }
        h.push_str("</ul>");
    }
    h.push_str(
        "<h2>Как готовиться</h2><ul>\
         <li><b>Полный прогон:</b> все отрывки в случайном порядке, отрывки одного произведения идут подряд. После показа названия можно отметить «Знал» или «Не знал».</li>\
         <li><b>Вперемешку:</b> все отрывки в полностью случайном порядке, произведения не группируются.</li>\
         <li><b>Выборочная подготовка</b> по композиторам и произведениям.</li>\
         <li><b>Плейлист</b> с открытыми названиями, поиском и повтором.</li>\
         <li>Личная статистика: пройденные прогоны, прослушивания и отрывки, которые чаще всего не удаётся узнать.</li>\
         <li>Перенос прогресса на другое устройство файлом, без учётных записей.</li>\
         </ul>",
    );
    h.push_str(&foot());
    h
}

fn quiz_home(q: &Quiz) -> String {
    let m = &q.manifest;
    let mut h = format!(
        "<h1>{}</h1><p>Подготовка к музыкальной викторине: отрывки звучат в случайном порядке, название каждого скрыто, пока вы не попробуете узнать его сами.</p>",
        escape(&q.info.title)
    );
    if q.info.finished {
        h.push_str(&format!(
            "<p>{FINISHED}: викторина уже прошла, тренажёр остаётся открытым.</p>"
        ));
    }
    if m.tracks.is_empty() {
        h.push_str("<p>Отрывки пока не добавлены.</p>");
    } else {
        h.push_str(&format!("<h2>Что входит в набор</h2><p>{}.</p>", counts(m)));
        h.push_str(&summary_list(m));
    }
    h.push_str(&format!(
        "<h2>Как готовиться</h2><ul>\
         <li><b>Полный прогон:</b> все отрывки в случайном порядке, отрывки одного произведения идут подряд.</li>\
         <li><b>Вперемешку:</b> все отрывки в полностью случайном порядке.</li>\
         <li><a href=\"{select}\">Выборочная подготовка</a> по композиторам и произведениям.</li>\
         <li><a href=\"{playlist}\">Плейлист</a> с открытыми названиями, поиском и повтором.</li>\
         <li><a href=\"{pdf}\">Список отрывков в PDF</a>.</li>\
         </ul><p><a href=\"/\">Все викторины</a></p>",
        select = quiz_path(q, "select"),
        playlist = quiz_path(q, "playlist"),
        pdf = quiz_path(q, "list.pdf"),
    ));
    h.push_str(&foot());
    h
}

fn catalog_page(q: &Quiz, title: &str, intro: &str) -> String {
    let m = &q.manifest;
    let mut h = format!(
        "<h1>{} – {}</h1><p>{}</p>",
        escape(title),
        escape(&q.info.title),
        escape(intro)
    );
    if m.tracks.is_empty() {
        h.push_str("<p>Отрывки пока не добавлены.</p>");
    } else {
        h.push_str(&format!(
            "<h2>Все отрывки ({})</h2>",
            plural(m.tracks.len(), "отрывок", "отрывка", "отрывков")
        ));
        h.push_str(&full_list(m));
        h.push_str(&format!(
            r#"<p><a href="{}">Скачать список (PDF)</a></p>"#,
            quiz_path(q, "list.pdf")
        ));
    }
    h.push_str(&format!(
        r#"<p><a href="{}">К викторине</a> · <a href="/">Все викторины</a></p>"#,
        quiz_path(q, "")
    ));
    h.push_str(&foot());
    h
}

pub fn order() -> String {
    let price = rub(ORDER_PRICE);
    let urgent = rub(ORDER_PRICE_URGENT);
    format!(
        "<h1>Подготовка к вашей музыкальной викторине</h1>\
         <p>Сделаю такой же тренажёр, как этот, под список произведений вашей викторины: нарезка отрывков, названия, \
         случайные прогоны с самопроверкой, плейлист, работа без интернета. Викторина появится на этом сайте под своим адресом.</p>\
         <p><b>{price}\u{a0}₽</b> за одну викторину, до 150 отрывков. Срочно, быстрее трёх дней: {urgent}\u{a0}₽.</p>\
         <h2>Как это устроено</h2><ul>\
         <li>Срок: до трёх дней после того, как согласован список отрывков.</li>\
         <li>Отрывки подбираю и нарезаю сам или беру ваши, если они уже есть.</li>\
         <li>Правки после сдачи входят в стоимость.</li>\
         <li>Оплата: половина до начала работы, остальное по готовности. Работаю как самозанятый, на каждую оплату выдаю чек.</li>\
         <li>Викторина может быть открытой для всех или доступной только по ссылке.</li>\
         <li>При заказе составляется письменный договор: в нём закрепляются список отрывков, срок, стоимость и порядок оплаты.</li></ul>\
         <h2>Что нужно от вас</h2><p>Список произведений и фрагментов, которые будут на викторине, и дата викторины.</p>\
         <h2>Как заказать</h2><ul>\
         <li>Личные сообщения канала в Telegram: <a href=\"{CHANNEL_URL}\" rel=\"noopener noreferrer\">t.me/mahiron_hq</a>.</li>\
         <li>Комментарий под последним постом канала с хештегом #MahiEar.</li>\
         <li>Почта: <a href=\"mailto:{ORDER_EMAIL}\">{ORDER_EMAIL}</a>.</li></ul>\
         <p>Отрывки на сайте используются в учебных целях. Если вы правообладатель записи и возражаете против её размещения, \
         напишите на {ORDER_EMAIL}, и отрывок будет удалён.</p>\
         <p><a href=\"/\">На главную</a></p>"
    )
}

fn data() -> String {
    format!(
        "<h1>Какие данные хранит MahiEar</h1>\
         <p>MahiEar работает без регистрации. Почти всё, что нужно для работы, хранится только в вашем браузере на этом устройстве, \
         а на сервер попадают лишь обезличенные счётчики.</p>\
         <h2>На этом устройстве</h2><ul>\
         <li>Настройки: задержка показа названия, автопереход, громкость и другие параметры.</li>\
         <li>Прогресс подготовки, отдельно для каждой викторины: порядок отрывков, текущее место и ответы «Знал» и «Не знал» в незавершённых прогонах.</li>\
         <li>Личная статистика, тоже отдельно для каждой викторины: сколько раз пройден полный прогон, сколько всего прослушано отрывков и как вы отвечали по каждому отрывку.</li>\
         <li>Последний выбор в выборочной подготовке и режимы плейлиста.</li>\
         <li>Список викторин, списки отрывков открытых викторин и файлы сайта, чтобы он быстро открывался и работал без интернета.</li>\
         <li>При включённом офлайн-режиме: сами аудиофайлы отрывков всех открытых на устройстве викторин.</li>\
         <li>Счётчики прослушиваний, которые ещё не успели уйти на сервер.</li></ul>\
         <h2>На сервере</h2><ul>\
         <li>Сколько раз прозвучал каждый отрывок и сколько раз завершён полный прогон, отдельно по каждой викторине.</li>\
         <li>Случайные номера событий, чтобы одно прослушивание не посчиталось дважды. Номер не связан ни с устройством, ни с человеком.</li>\
         <li>Описания технических ошибок сайта, без сведений о посетителе.</li></ul>\
         <p>Учётных записей, постоянных идентификаторов, cookies, сторонних счётчиков, аналитики и рекламы нет.</p>\
         <p>Исходный код открыт: <a href=\"{SOURCE_URL}\" rel=\"noopener noreferrer\">github.com/Mahiron-hq/MahiEar</a>.</p>\
         <p><a href=\"/\">На главную</a></p>"
    )
}

fn short(title: &str, text: &str) -> String {
    format!(
        r#"<h1>{}</h1><p>{}</p><p><a href="/">На главную</a></p>"#,
        escape(title),
        escape(text)
    )
}

pub fn about(page: &Page<'_>, site: &Site) -> String {
    match page {
        Page::Chooser => chooser(site),
        Page::Order => order(),
        Page::Data => data(),
        Page::Settings => short(
            "Настройки MahiEar",
            "Задержка показа названия, автопереход, выравнивание громкости, работа в фоне и без интернета, перенос прогресса.",
        ),
        Page::Quiz(q, view) => match view {
            QuizView::Home => quiz_home(q),
            QuizView::Playlist => catalog_page(
                q,
                "Плейлист",
                "Все отрывки викторины с открытыми названиями: поиск, повтор, перемешивание и работа без интернета.",
            ),
            QuizView::Select => catalog_page(
                q,
                "Выборочная подготовка",
                "Подготовка только по выбранным композиторам и произведениям: тот же случайный порядок и самопроверка.",
            ),
            QuizView::Stats => short(
                "Статистика подготовки",
                "Пройденные прогоны, прослушивания и отрывки, которые чаще всего не удаётся узнать. Хранится только на устройстве.",
            ),
            QuizView::Prep | QuizView::Result => short(
                "Подготовка",
                "Тренировка узнавания музыкальных отрывков на слух. Название каждого отрывка скрыто до ответа.",
            ),
            QuizView::Track(id) => match q.manifest.tracks.iter().find(|t| &t.id == id) {
                Some(t) => format!(
                    r#"<h1>{}</h1><p>Отрывок из плейлиста викторины «{}».</p><p><a href="{}">Все отрывки</a> · <a href="/">Все викторины</a></p>"#,
                    escape(&t.title()),
                    escape(&q.info.title),
                    quiz_path(q, "playlist")
                ),
                None => missing(),
            },
        },
        Page::Redirect(_) | Page::Missing => missing(),
    }
}

fn missing() -> String {
    short(
        "Страница не найдена",
        "Такой страницы на сайте MahiEar нет.",
    )
}

fn author() -> Value {
    json!({
        "@type": "Person",
        "name": "Lev Burmistrov",
        "alternateName": "Mahiron-hq",
        "url": "https://github.com/Mahiron-hq",
    })
}

fn breadcrumbs(base: &str, items: &[(&str, String)]) -> Value {
    let mut list = vec![
        json!({"@type": "ListItem", "position": 1, "name": "MahiEar", "item": format!("{base}/")}),
    ];
    for (i, (name, path)) in items.iter().enumerate() {
        list.push(json!({"@type": "ListItem", "position": i + 2, "name": name, "item": format!("{base}{path}")}));
    }
    json!({
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": list,
    })
}

fn works_list(q: &Quiz) -> Value {
    let items: Vec<Value> = q
        .manifest
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| {
            json!({
                "@type": "ListItem",
                "position": i + 1,
                "item": {
                    "@type": "MusicComposition",
                    "name": b.work,
                    "composer": {"@type": "Person", "name": b.composer},
                },
            })
        })
        .collect();
    json!({
        "@context": "https://schema.org",
        "@type": "ItemList",
        "name": format!("Произведения викторины «{}»", q.info.title),
        "numberOfItems": items.len(),
        "itemListElement": items,
    })
}

pub fn structured(page: &Page<'_>, site: &Site, base: &str, description: &str) -> Vec<Value> {
    match page {
        Page::Chooser => {
            let quizzes: Vec<Value> = site
                .listed()
                .enumerate()
                .map(|(i, q)| {
                    json!({
                        "@type": "ListItem",
                        "position": i + 1,
                        "name": q.info.title,
                        "url": format!("{base}{}", quiz_path(q, "")),
                    })
                })
                .collect();
            let mut v = vec![
                json!({
                    "@context": "https://schema.org",
                    "@type": "WebSite",
                    "name": "MahiEar",
                    "url": format!("{base}/"),
                    "inLanguage": "ru",
                }),
                json!({
                    "@context": "https://schema.org",
                    "@type": "WebApplication",
                    "name": "MahiEar",
                    "url": format!("{base}/"),
                    "description": description,
                    "inLanguage": "ru",
                    "applicationCategory": "EducationalApplication",
                    "operatingSystem": "Any",
                    "browserRequirements": "Requires JavaScript",
                    "isAccessibleForFree": true,
                    "offers": {"@type": "Offer", "price": "0", "priceCurrency": "RUB"},
                    "image": format!("{base}/og-image.png"),
                    "license": "https://creativecommons.org/licenses/by-nc-sa/4.0/",
                    "sameAs": [SOURCE_URL],
                    "author": author(),
                }),
            ];
            if !quizzes.is_empty() {
                v.push(json!({
                    "@context": "https://schema.org",
                    "@type": "ItemList",
                    "name": "Викторины",
                    "numberOfItems": quizzes.len(),
                    "itemListElement": quizzes,
                }));
            }
            v
        }
        Page::Quiz(q, view) if q.info.listed() => {
            let home = (q.info.title.as_str(), quiz_path(q, ""));
            match view {
                QuizView::Home => vec![breadcrumbs(base, &[home]), works_list(q)],
                QuizView::Playlist => vec![
                    breadcrumbs(base, &[home, ("Плейлист", quiz_path(q, "playlist"))]),
                    works_list(q),
                ],
                QuizView::Select => vec![
                    breadcrumbs(
                        base,
                        &[home, ("Выборочная подготовка", quiz_path(q, "select"))],
                    ),
                    works_list(q),
                ],
                _ => Vec::new(),
            }
        }
        Page::Order => vec![
            breadcrumbs(base, &[("Заказать подготовку", "/order".to_owned())]),
            json!({
                "@context": "https://schema.org",
                "@type": "Service",
                "name": "Подготовка к музыкальной викторине",
                "description": "Тренажёр для подготовки к музыкальной викторине под ваш список произведений: нарезка отрывков, случайные прогоны с самопроверкой, плейлист, работа без интернета.",
                "areaServed": "RU",
                "inLanguage": "ru",
                "provider": author(),
                "url": format!("{base}/order"),
                "offers": {
                    "@type": "Offer",
                    "price": ORDER_PRICE.to_string(),
                    "priceCurrency": "RUB",
                },
            }),
        ],
        Page::Data => vec![breadcrumbs(base, &[("О данных", "/data".to_owned())])],
        _ => Vec::new(),
    }
}

pub fn sitemap(site: &Site, base: &str) -> String {
    let mut paths: Vec<String> = vec!["/".into()];
    for q in site.listed() {
        for sub in ["", "select", "playlist"] {
            paths.push(quiz_path(q, sub));
        }
    }
    paths.push("/order".into());
    paths.push("/data".into());
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for p in paths {
        s.push_str(&format!(
            "  <url><loc>{}{}</loc></url>\n",
            escape(base),
            escape(&p)
        ));
    }
    s.push_str("</urlset>\n");
    s
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn llms(site: &Site, base: &str) -> String {
    let mut s = String::from(
        "# MahiEar\n\n> Сайт для подготовки к музыкальной викторине: отрывки классической музыки звучат в случайном порядке, \
         а вы учитесь узнавать их на слух. Бесплатно, без регистрации, работает без интернета. \
         Website for practising a music listening quiz (Russian only).\n\n",
    );
    s.push_str(
        "Возможности: полный прогон всех отрывков в случайном порядке с самопроверкой, режим «Вперемешку» без группировки по произведениям, \
         выборочная подготовка по композиторам и произведениям, плейлист с открытыми названиями и поиском, список отрывков в PDF, личная статистика, \
         перенос прогресса файлом, выравнивание громкости, установка как приложение и работа без интернета. \
         Автор: Lev Burmistrov (Mahiron-hq). Исходный код открыт, лицензия CC BY-NC-SA 4.0.\n\n",
    );
    s.push_str(&format!(
        "Подготовку к своей викторине можно заказать: {}\u{a0}₽ за викторину до 150 отрывков, срок до трёх дней. Подробности: {base}/order\n\n",
        rub(ORDER_PRICE)
    ));
    for q in site.listed() {
        let m = &q.manifest;
        s.push_str(&format!("## {}\n\n", one_line(&q.info.title)));
        if q.info.finished {
            s.push_str(&format!("{FINISHED}.\n\n"));
        }
        s.push_str(&format!(
            "- [Главная викторины]({base}{}): режимы подготовки\n- [Плейлист]({base}{}): все отрывки с открытыми названиями\n- [Выборочная подготовка]({base}{})\n- [Список отрывков в PDF]({base}{})\n\n",
            quiz_path(q, ""),
            quiz_path(q, "playlist"),
            quiz_path(q, "select"),
            quiz_path(q, "list.pdf"),
        ));
        if !m.tracks.is_empty() {
            s.push_str(&format!("В наборе {}:\n\n", counts(m)));
            for g in groups(m) {
                for (work, tracks) in &g.works {
                    let parts: Vec<String> =
                        tracks.iter().map(|t| one_line(&excerpt_label(t))).collect();
                    s.push_str(&format!(
                        "- {} – «{}»: {}\n",
                        one_line(g.composer),
                        one_line(work),
                        parts.join("; ")
                    ));
                }
            }
            s.push('\n');
        }
    }
    s.push_str("## Страницы сайта\n\n");
    for (p, name, what) in [
        ("/", "Главная", "выбор викторины"),
        (
            "/order",
            "Заказать подготовку",
            "тренажёр под вашу викторину, цена и контакты",
        ),
        (
            "/data",
            "О данных",
            "что сайт хранит на устройстве и на сервере и как удалить эти данные",
        ),
    ] {
        s.push_str(&format!("- [{name}]({base}{p}): {what}\n"));
    }
    s.push_str(&format!("\n## Исходный код\n\n- [GitHub]({SOURCE_URL})\n"));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::resolve;
    use crate::quiz::LEGACY_CODE;
    use crate::quiz::sample::{self, A, H1, L1};

    const BASE: &str = "https://ear.example";

    fn about_at(path: &str) -> String {
        let site = sample::site();
        about(&resolve(path, &site), &site)
    }

    fn ld_at(path: &str) -> Vec<Value> {
        let site = sample::site();
        structured(&resolve(path, &site), &site, BASE, "d")
    }

    #[test]
    fn chooser_lists_only_public_quizzes_in_order() {
        let h = about_at("/");
        let new = h.find(r#"href="/new-one""#).expect("new quiz");
        let old = h
            .find(&format!(r#"href="/{LEGACY_CODE}""#))
            .expect("old quiz");
        assert!(new < old);
        assert!(h.contains("подготовка завершена"));
        assert!(h.contains("2 отрывка, 2 произведения"));
        assert!(!h.contains("/link") && !h.contains("/secret") && !h.contains("Скрытая"));
        assert!(h.contains(r#"href="/order""#));
    }

    #[test]
    fn quiz_home_has_its_own_links_and_no_other_quiz() {
        let h = about_at(&format!("/{LEGACY_CODE}"));
        assert!(h.contains("<h1>Вебер и Шуберт</h1>"));
        assert!(h.contains("Подготовка завершена"));
        assert!(h.contains(&format!(r#"href="/{LEGACY_CODE}/playlist""#)));
        assert!(h.contains(&format!(r#"href="/{LEGACY_CODE}/list.pdf""#)));
        assert!(h.contains("3 отрывка, 2 произведения"));
        assert!(!h.contains("Мендельсон"));
        assert!(!about_at("/new-one").contains("Подготовка завершена"));
    }

    #[test]
    fn lists_every_excerpt_escaped() {
        let h = about_at(&format!("/{LEGACY_CODE}/playlist"));
        assert!(h.contains("№3 Ария &lt;Макса&gt; &amp; хор"));
        assert!(h.contains("<li>Увертюра – Тема леса</li>"));
        assert!(h.contains("<li>отрывок</li>"));
        assert!(!h.contains("<Макса>"));
        assert!(h.contains("Скачать список (PDF)"));
    }

    #[test]
    fn empty_quiz_pages_do_not_break() {
        let h = about_at("/empty");
        assert!(h.contains("Отрывки пока не добавлены"));
        assert!(about_at("/empty/playlist").contains("Отрывки пока не добавлены"));
        assert!(!about_at("/empty/playlist").contains("Скачать список"));
        assert!(!llms(&sample::site(), BASE).contains("В наборе 0"));
    }

    #[test]
    fn excerpt_and_missing_pages() {
        assert!(
            about_at(&format!("/{LEGACY_CODE}/playlist/{A}"))
                .contains("Вебер - Вольный стрелок - Увертюра - Тема леса")
        );
        assert!(about_at("/nope").contains("Страница не найдена"));
        assert!(about_at(&format!("/secret/playlist/{H1}")).contains("Страница не найдена"));
        assert!(about_at("/prep").contains("Страница не найдена"));
    }

    #[test]
    fn prep_text_never_names_excerpts() {
        for p in ["/new-one/prep", "/new-one/prep/result", "/new-one/stats"] {
            let h = about_at(p);
            assert!(!h.contains("Сон") && !h.contains("Карнавал"), "{p}");
        }
    }

    #[test]
    fn russian_plurals() {
        assert_eq!(plural(0, "a", "b", "c"), "0 c");
        assert_eq!(plural(1, "a", "b", "c"), "1 a");
        assert_eq!(plural(3, "a", "b", "c"), "3 b");
        assert_eq!(plural(11, "a", "b", "c"), "11 c");
        assert_eq!(plural(12, "a", "b", "c"), "12 c");
        assert_eq!(plural(21, "a", "b", "c"), "21 a");
        assert_eq!(plural(22, "a", "b", "c"), "22 b");
        assert_eq!(plural(40, "a", "b", "c"), "40 c");
        assert_eq!(plural(111, "a", "b", "c"), "111 c");
        assert_eq!(plural(101, "a", "b", "c"), "101 a");
        assert_eq!(rub(17_500), "17\u{a0}500");
        assert_eq!(rub(0), "0");
        assert_eq!(rub(999), "999");
        assert_eq!(rub(1_000_000), "1\u{a0}000\u{a0}000");
    }

    #[test]
    fn sitemap_lists_public_quizzes_only() {
        let s = sitemap(&sample::site(), BASE);
        assert!(s.contains("<loc>https://ear.example/</loc>"));
        assert!(s.contains("<loc>https://ear.example/new-one/playlist</loc>"));
        assert!(s.contains(&format!(
            "<loc>https://ear.example/{LEGACY_CODE}/select</loc>"
        )));
        assert!(s.contains("<loc>https://ear.example/order</loc>"));
        assert!(!s.contains("/link") && !s.contains("/secret"));
        assert!(!s.contains("/prep"));
        let empty = sitemap(&Site::default(), "https://x&y");
        assert!(empty.contains("https://x&amp;y/order"));
    }

    #[test]
    fn llms_describes_every_public_quiz() {
        let l = llms(&sample::site(), BASE);
        assert!(l.contains("## Мендельсон, Шуман, Берлиоз"));
        assert!(l.contains("## Вебер и Шуберт\n\nПодготовка завершена."));
        assert!(
            l.contains("Вебер – «Вольный стрелок»: Увертюра – Тема леса; №3 Ария <Макса> & хор")
        );
        assert!(l.contains("https://ear.example/new-one/list.pdf"));
        assert!(l.contains("https://ear.example/order"));
        assert!(!l.contains("По ссылке") && !l.contains("Скрытая"));
    }

    #[test]
    fn titles_with_line_breaks_stay_on_one_line_in_llms() {
        let mut site = sample::site();
        site.quizzes[0].info.title = "Две\nстроки".into();
        assert!(llms(&site, BASE).contains("## Две строки\n"));
    }

    #[test]
    fn structured_data_per_page() {
        let root = ld_at("/");
        assert!(root.iter().any(|x| x["@type"] == "WebApplication"));
        let list = root
            .iter()
            .find(|x| x["@type"] == "ItemList")
            .expect("quiz list");
        assert_eq!(list["numberOfItems"], 3);
        assert_eq!(
            list["itemListElement"][0]["url"],
            "https://ear.example/new-one"
        );
        let playlist = ld_at("/new-one/playlist");
        let crumbs = &playlist[0]["itemListElement"];
        assert_eq!(crumbs[1]["name"], "Мендельсон, Шуман, Берлиоз");
        assert_eq!(crumbs[2]["item"], "https://ear.example/new-one/playlist");
        assert_eq!(playlist[1]["numberOfItems"], 2);
        assert!(ld_at("/link").is_empty());
        assert!(ld_at(&format!("/link/playlist/{L1}")).is_empty());
        assert!(ld_at("/new-one/prep").is_empty());
        assert!(ld_at("/nope").is_empty());
        assert!(
            ld_at("/order")
                .iter()
                .any(|x| x["@type"] == "Service" && x["offers"]["price"] == "15000")
        );
    }

    #[test]
    fn order_text_has_prices_and_the_contract() {
        let h = order();
        assert!(h.contains("15\u{a0}000\u{a0}₽"));
        assert!(h.contains("17\u{a0}500\u{a0}₽"));
        assert!(h.contains("письменный договор"));
        assert!(h.contains(ORDER_EMAIL) && h.contains(CHANNEL_URL));
    }
}
