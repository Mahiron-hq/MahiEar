use serde_json::{Value, json};

use crate::catalog::{Manifest, Track};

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

fn rub(v: u32) -> String {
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

fn plural(n: usize, one: &str, few: &str, many: &str) -> String {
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

fn home(m: &Manifest) -> String {
    let mut h = String::from(
        "<h1>MahiEar – подготовка к музыкальной викторине</h1>\
         <p>MahiEar помогает научиться узнавать на слух отрывки классической музыки. Отрывки звучат в случайном порядке, \
         а название каждого скрыто, пока вы не попробуете узнать его сами. Сайт бесплатный, работает без регистрации и без интернета.</p>",
    );
    if !m.tracks.is_empty() {
        h.push_str(&format!(
            "<h2>Что входит в набор</h2><p>{}, {}.</p>",
            plural(m.tracks.len(), "отрывок", "отрывка", "отрывков"),
            plural(
                m.blocks.len(),
                "произведение",
                "произведения",
                "произведений"
            )
        ));
        h.push_str(&summary_list(m));
    }
    h.push_str(
        "<h2>Как готовиться</h2><ul>\
         <li><b>Полный прогон:</b> все отрывки в случайном порядке, отрывки одного произведения идут подряд. После показа названия можно отметить «Знал» или «Не знал».</li>\
         <li><b>Вперемешку:</b> все отрывки в полностью случайном порядке, произведения не группируются.</li>\
         <li><a href=\"/select\">Выборочная подготовка</a> по композиторам и произведениям.</li>\
         <li><a href=\"/playlist\">Плейлист</a> с открытыми названиями, поиском и повтором.</li>\
         <li>Личная статистика: пройденные прогоны, прослушивания и отрывки, которые чаще всего не удаётся узнать.</li>\
         <li>Перенос прогресса на другое устройство файлом, без учётных записей.</li>\
         </ul>",
    );
    h.push_str(&foot());
    h
}

fn catalog_page(title: &str, intro: &str, m: &Manifest) -> String {
    let mut h = format!("<h1>{}</h1><p>{}</p>", escape(title), escape(intro));
    if m.tracks.is_empty() {
        h.push_str("<p>Отрывки пока не добавлены.</p>");
    } else {
        h.push_str(&format!(
            "<h2>Все отрывки ({})</h2>",
            plural(m.tracks.len(), "отрывок", "отрывка", "отрывков")
        ));
        h.push_str(&full_list(m));
    }
    h.push_str(r#"<p><a href="/">На главную</a></p>"#);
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
         <li>Прогресс подготовки: порядок отрывков, текущее место и ответы «Знал» и «Не знал» в незавершённых прогонах.</li>\
         <li>Личная статистика: сколько раз пройден полный прогон, сколько всего прослушано отрывков и как вы отвечали по каждому отрывку.</li>\
         <li>Последний выбор в выборочной подготовке и режимы плейлиста.</li>\
         <li>Список отрывков и файлы сайта, чтобы он быстро открывался и работал без интернета.</li>\
         <li>При включённом офлайн-режиме: сами аудиофайлы отрывков.</li>\
         <li>Счётчики прослушиваний, которые ещё не успели уйти на сервер.</li></ul>\
         <h2>На сервере</h2><ul>\
         <li>Сколько раз прозвучал каждый отрывок и сколько раз всего завершён полный прогон.</li>\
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

pub fn about(path: &str, m: &Manifest) -> String {
    match path {
        "/" => home(m),
        "/playlist" => catalog_page(
            "Плейлист – все отрывки с названиями",
            "Все отрывки викторины с открытыми названиями: поиск, повтор, перемешивание и работа без интернета.",
            m,
        ),
        "/select" => catalog_page(
            "Выборочная подготовка",
            "Подготовка только по выбранным композиторам и произведениям: тот же случайный порядок и самопроверка.",
            m,
        ),
        "/order" => order(),
        "/data" => data(),
        "/settings" => short(
            "Настройки MahiEar",
            "Задержка показа названия, автопереход, выравнивание громкости, работа в фоне и без интернета, перенос прогресса.",
        ),
        "/stats" => short(
            "Статистика подготовки",
            "Пройденные прогоны, прослушивания и отрывки, которые чаще всего не удаётся узнать. Хранится только на устройстве.",
        ),
        p if p.starts_with("/prep") => short(
            "Подготовка",
            "Тренировка узнавания музыкальных отрывков на слух. Название каждого отрывка скрыто до ответа.",
        ),
        p => match p
            .strip_prefix("/playlist/")
            .and_then(|id| m.tracks.iter().find(|t| t.id == id))
        {
            Some(t) => format!(
                r#"<h1>{}</h1><p>Отрывок из плейлиста MahiEar.</p><p><a href="/playlist">Все отрывки</a> · <a href="/">На главную</a></p>"#,
                escape(&t.title())
            ),
            None => short(
                "Страница не найдена",
                "Такой страницы на сайте MahiEar нет.",
            ),
        },
    }
}

fn author() -> Value {
    json!({
        "@type": "Person",
        "name": "Lev Burmistrov",
        "alternateName": "Mahiron-hq",
        "url": "https://github.com/Mahiron-hq",
    })
}

fn breadcrumbs(base: &str, name: &str, path: &str) -> Value {
    json!({
        "@context": "https://schema.org",
        "@type": "BreadcrumbList",
        "itemListElement": [
            {"@type": "ListItem", "position": 1, "name": "MahiEar", "item": format!("{base}/")},
            {"@type": "ListItem", "position": 2, "name": name, "item": format!("{base}{path}")},
        ],
    })
}

fn works_list(m: &Manifest) -> Value {
    let items: Vec<Value> = m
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
        "name": "Произведения викторины",
        "numberOfItems": items.len(),
        "itemListElement": items,
    })
}

pub fn structured(path: &str, m: &Manifest, base: &str, description: &str) -> Vec<Value> {
    match path {
        "/" => vec![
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
        ],
        "/playlist" | "/select" => {
            let name = if path == "/playlist" {
                "Плейлист"
            } else {
                "Выборочная подготовка"
            };
            vec![breadcrumbs(base, name, path), works_list(m)]
        }
        "/order" => vec![
            breadcrumbs(base, "Заказать подготовку", path),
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
        "/data" => vec![breadcrumbs(base, "О данных", path)],
        _ => Vec::new(),
    }
}

pub const SITEMAP_PATHS: [&str; 5] = ["/", "/select", "/playlist", "/order", "/data"];

pub fn sitemap(base: &str) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for p in SITEMAP_PATHS {
        s.push_str(&format!("  <url><loc>{}{p}</loc></url>\n", escape(base)));
    }
    s.push_str("</urlset>\n");
    s
}

pub fn llms(m: &Manifest, base: &str) -> String {
    let mut s = String::from(
        "# MahiEar\n\n> Сайт для подготовки к музыкальной викторине: отрывки классической музыки звучат в случайном порядке, \
         а вы учитесь узнавать их на слух. Бесплатно, без регистрации, работает без интернета. \
         Website for practising a music listening quiz (Russian only).\n\n",
    );
    if !m.tracks.is_empty() {
        s.push_str(&format!(
            "В наборе {} из {}:\n\n",
            plural(m.tracks.len(), "отрывок", "отрывка", "отрывков"),
            plural(
                m.blocks.len(),
                "произведения",
                "произведений",
                "произведений"
            )
        ));
        for g in groups(m) {
            for (work, tracks) in &g.works {
                let parts: Vec<String> = tracks.iter().map(|t| excerpt_label(t)).collect();
                s.push_str(&format!(
                    "- {} – «{}»: {}\n",
                    g.composer,
                    work,
                    parts.join("; ")
                ));
            }
        }
        s.push('\n');
    }
    s.push_str(
        "Возможности: полный прогон всех отрывков в случайном порядке с самопроверкой, режим «Вперемешку» без группировки по произведениям, \
         выборочная подготовка по композиторам и произведениям, плейлист с открытыми названиями и поиском, личная статистика, \
         перенос прогресса файлом, выравнивание громкости, установка как приложение и работа без интернета. \
         Автор: Lev Burmistrov (Mahiron-hq). Исходный код открыт, лицензия CC BY-NC-SA 4.0.\n\n",
    );
    s.push_str(&format!(
        "Подготовку к своей викторине можно заказать: {}\u{a0}₽ за викторину до 150 отрывков, срок до трёх дней. Подробности: {base}/order\n\n",
        rub(ORDER_PRICE)
    ));
    s.push_str("## Страницы\n\n");
    for (p, name, what) in [
        ("/", "Главная", "начало подготовки"),
        (
            "/select",
            "Выборочная подготовка",
            "подготовка только по выбранным композиторам и произведениям",
        ),
        (
            "/playlist",
            "Плейлист",
            "все отрывки с открытыми названиями, поиск, повтор, перемешивание",
        ),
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

    fn manifest() -> Manifest {
        let t = |id: &str, work: &str, part: Option<&str>| Track {
            id: id.into(),
            composer: "Вебер".into(),
            work: work.into(),
            part: part.map(Into::into),
            section: None,
            duration: 30.0,
            gain: 0.0,
        };
        Manifest::new(vec![
            t(
                "0123456789abcdef01234567",
                "Вольный <стрелок>",
                Some("Увертюра"),
            ),
            t("0123456789abcdef01234568", "Вольный <стрелок>", Some("Хор")),
            t("0123456789abcdef01234569", "Соло", None),
        ])
    }

    #[test]
    fn lists_every_excerpt_escaped() {
        let h = about("/playlist", &manifest());
        assert!(h.contains("Вольный &lt;стрелок&gt;"));
        assert!(
            h.contains("<li>Увертюра</li>")
                && h.contains("<li>Хор</li>")
                && h.contains("<li>отрывок</li>")
        );
        assert!(!h.contains("<стрелок>"));
    }

    #[test]
    fn home_counts_and_links() {
        let h = about("/", &manifest());
        assert!(h.contains("3 отрывка, 2 произведения"));
        assert!(h.contains(r#"href="/order""#));
    }

    #[test]
    fn excerpt_and_missing_pages() {
        let m = manifest();
        assert!(about("/playlist/0123456789abcdef01234569", &m).contains("Вебер - Соло"));
        assert!(about("/nope", &m).contains("Страница не найдена"));
    }

    #[test]
    fn russian_plurals() {
        assert_eq!(plural(1, "a", "b", "c"), "1 a");
        assert_eq!(plural(3, "a", "b", "c"), "3 b");
        assert_eq!(plural(11, "a", "b", "c"), "11 c");
        assert_eq!(plural(22, "a", "b", "c"), "22 b");
        assert_eq!(plural(40, "a", "b", "c"), "40 c");
        assert_eq!(rub(12_500), "12\u{a0}500");
    }

    #[test]
    fn sitemap_and_llms() {
        let s = sitemap("https://ear.example");
        assert!(s.contains("<loc>https://ear.example/order</loc>"));
        let l = llms(&manifest(), "https://ear.example");
        assert!(l.contains("Вебер – «Вольный <стрелок>»: Увертюра; Хор"));
        assert!(l.contains("https://ear.example/order"));
    }

    #[test]
    fn order_offer_in_structured_data() {
        let v = structured("/order", &manifest(), "https://ear.example", "");
        assert!(
            v.iter()
                .any(|x| x["@type"] == "Service" && x["offers"]["price"] == "15000")
        );
    }
}
