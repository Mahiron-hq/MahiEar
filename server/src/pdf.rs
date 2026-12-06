use std::sync::OnceLock;

use printpdf::{
    Color, Op, ParsedFont, PdfDocument, PdfFontHandle, PdfPage, PdfSaveOptions, Point, Pt, Rgb,
    TextItem,
};
use unicode_normalization::UnicodeNormalization;

use crate::catalog::{Manifest, Track};
use crate::content::plural;
use crate::quiz::QuizInfo;

const REGULAR: &[u8] = include_bytes!("../fonts/Inter-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../fonts/Inter-SemiBold.ttf");

const MM: f32 = 72.0 / 25.4;
const PAGE_W: f32 = 210.0 * MM;
const PAGE_H: f32 = 297.0 * MM;
const LEFT: f32 = 20.0 * MM;
const RIGHT: f32 = PAGE_W - 20.0 * MM;
const TOP: f32 = PAGE_H - 20.0 * MM;
const BOTTOM: f32 = 20.0 * MM;
const FOOTER_Y: f32 = 11.0 * MM;
const NUMBER_COL: f32 = 24.0;
const LINE: f32 = 1.35;

#[derive(Debug, thiserror::Error)]
pub enum PdfError {
    #[error("built-in font cannot be read")]
    Font,
}

struct Fonts {
    regular: ParsedFont,
    bold: ParsedFont,
}

fn fonts() -> Option<&'static Fonts> {
    static FONTS: OnceLock<Option<Fonts>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let regular = ParsedFont::from_bytes(REGULAR, 0, &mut Vec::new())?;
            let bold = ParsedFont::from_bytes(BOLD, 0, &mut Vec::new())?;
            Some(Fonts { regular, bold })
        })
        .as_ref()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Weight {
    Regular,
    Bold,
}

impl Fonts {
    fn get(&self, w: Weight) -> &ParsedFont {
        match w {
            Weight::Regular => &self.regular,
            Weight::Bold => &self.bold,
        }
    }

    fn width(&self, w: Weight, size: f32, text: &str) -> f32 {
        let f = self.get(w);
        let units: u32 = text
            .chars()
            .map(|c| {
                f.lookup_glyph_index(u32::from(c))
                    .and_then(|g| f.get_glyph_width(g))
                    .map_or(0, u32::from)
            })
            .sum();
        units as f32 * size / f32::from(f.units_per_em.max(1))
    }

    // characters missing from the font lose their accents or become "?"
    fn printable(&self, text: &str) -> String {
        let f = &self.regular;
        let has = |c: char| f.lookup_glyph_index(u32::from(c)).is_some();
        let mut out = String::new();
        for c in text.nfc() {
            if c.is_control() {
                out.push(' ');
            } else if has(c) {
                out.push(c);
            } else {
                let base: String = c.to_string().nfd().filter(|&d| has(d)).collect();
                if base.is_empty() {
                    out.push('?');
                } else {
                    out.push_str(&base);
                }
            }
        }
        out.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    fn wrap(&self, w: Weight, size: f32, text: &str, max: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut cur = String::new();
        for word in text.split(' ').filter(|w| !w.is_empty()) {
            let candidate = if cur.is_empty() {
                word.to_owned()
            } else {
                format!("{cur} {word}")
            };
            if self.width(w, size, &candidate) <= max {
                cur = candidate;
                continue;
            }
            if !cur.is_empty() {
                lines.push(std::mem::take(&mut cur));
            }
            // a single word wider than the line is cut by characters
            for c in word.chars() {
                let next = format!("{cur}{c}");
                if !cur.is_empty() && self.width(w, size, &next) > max {
                    lines.push(std::mem::take(&mut cur));
                    cur.push(c);
                } else {
                    cur = next;
                }
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }
}

struct Item {
    weight: Weight,
    size: f32,
    gray: f32,
    indent: f32,
    number: Option<String>,
    text: String,
    gap: f32,
    keep_with_next: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct Placed {
    weight: Weight,
    size: f32,
    gray: f32,
    x: f32,
    y: f32,
    text: String,
    heading: bool,
}

fn excerpt_label(t: &Track) -> Option<String> {
    let rest: Vec<&str> = [t.part.as_deref(), t.section.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    (!rest.is_empty()).then(|| rest.join(" – "))
}

fn items(fonts: &Fonts, quiz: &QuizInfo, m: &Manifest) -> Vec<Item> {
    let p = |s: &str| fonts.printable(s);
    let mut out = vec![
        Item {
            weight: Weight::Bold,
            size: 20.0,
            gray: 0.0,
            indent: 0.0,
            number: None,
            text: p(&quiz.title),
            gap: 0.0,
            keep_with_next: true,
        },
        Item {
            weight: Weight::Regular,
            size: 10.5,
            gray: 0.35,
            indent: 0.0,
            number: None,
            text: if m.tracks.is_empty() {
                "Список отрывков · отрывки пока не добавлены".to_owned()
            } else {
                format!(
                    "Список отрывков · {}, {}",
                    plural(m.tracks.len(), "отрывок", "отрывка", "отрывков"),
                    plural(
                        m.blocks.len(),
                        "произведение",
                        "произведения",
                        "произведений"
                    )
                )
            },
            gap: 4.0,
            keep_with_next: false,
        },
    ];
    let mut n = 0usize;
    let mut composer: Option<&str> = None;
    for b in &m.blocks {
        if composer != Some(b.composer.as_str()) {
            composer = Some(&b.composer);
            out.push(Item {
                weight: Weight::Bold,
                size: 14.0,
                gray: 0.0,
                indent: 0.0,
                number: None,
                text: p(&b.composer),
                gap: 16.0,
                keep_with_next: true,
            });
        }
        let tracks: Vec<&Track> = b
            .tracks
            .iter()
            .filter_map(|id| m.tracks.iter().find(|t| &t.id == id))
            .collect();
        let single = tracks.len() == 1 && excerpt_label(tracks[0]).is_none();
        if single {
            n += 1;
            out.push(Item {
                weight: Weight::Bold,
                size: 11.0,
                gray: 0.0,
                indent: 0.0,
                number: Some(format!("{n}.")),
                text: p(&b.work),
                gap: 7.0,
                keep_with_next: false,
            });
            continue;
        }
        out.push(Item {
            weight: Weight::Bold,
            size: 11.0,
            gray: 0.0,
            indent: NUMBER_COL,
            number: None,
            text: p(&b.work),
            gap: 7.0,
            keep_with_next: true,
        });
        for t in tracks {
            n += 1;
            out.push(Item {
                weight: Weight::Regular,
                size: 10.5,
                gray: 0.1,
                indent: 0.0,
                number: Some(format!("{n}.")),
                text: p(&excerpt_label(t).unwrap_or_else(|| "Отрывок".to_owned())),
                gap: 2.0,
                keep_with_next: false,
            });
        }
    }
    out
}

fn wrapped(fonts: &Fonts, it: &Item) -> Vec<String> {
    let text_x = LEFT + it.indent + if it.number.is_some() { NUMBER_COL } else { 0.0 };
    fonts.wrap(it.weight, it.size, &it.text, RIGHT - text_x)
}

fn layout(fonts: &Fonts, items: &[Item]) -> Vec<Vec<Placed>> {
    let mut pages: Vec<Vec<Placed>> = vec![Vec::new()];
    let mut y = TOP;
    for (i, it) in items.iter().enumerate() {
        let lines = wrapped(fonts, it);
        let lh = it.size * LINE;
        let fresh = pages.last().is_some_and(Vec::is_empty);
        let mut need = if fresh { 0.0 } else { it.gap } + lines.len() as f32 * lh;
        if it.keep_with_next
            && let Some(next) = items.get(i + 1)
        {
            need += next.gap + next.size * LINE;
        }
        if !fresh && y - need < BOTTOM {
            pages.push(Vec::new());
            y = TOP;
        }
        if !pages.last().is_some_and(Vec::is_empty) {
            y -= it.gap;
        }
        let text_x = LEFT + it.indent + if it.number.is_some() { NUMBER_COL } else { 0.0 };
        for (j, line) in lines.into_iter().enumerate() {
            // an entry longer than a page continues on the next one
            if j > 0 && y - lh < BOTTOM {
                pages.push(Vec::new());
                y = TOP;
            }
            y -= lh;
            let Some(page) = pages.last_mut() else {
                break;
            };
            if j == 0
                && let Some(num) = &it.number
            {
                page.push(Placed {
                    weight: Weight::Regular,
                    size: it.size,
                    gray: 0.45,
                    x: LEFT + it.indent,
                    y,
                    text: num.clone(),
                    heading: false,
                });
            }
            page.push(Placed {
                weight: it.weight,
                size: it.size,
                gray: it.gray,
                x: text_x,
                y,
                text: line,
                heading: it.keep_with_next,
            });
        }
    }
    pages
}

pub fn render(quiz: &QuizInfo, m: &Manifest, site_url: &str) -> Result<Vec<u8>, PdfError> {
    let fonts = fonts().ok_or(PdfError::Font)?;
    let pages = layout(fonts, &items(fonts, quiz, m));
    let mut doc = PdfDocument::new(&format!("{} · список отрывков · MahiEar", quiz.title));
    doc.metadata.info.author = "Lev Burmistrov (Mahiron-hq)".to_owned();
    doc.metadata.info.creator = "MahiEar".to_owned();
    doc.metadata.info.subject = format!("Список отрывков викторины «{}»", quiz.title);
    let regular = doc.add_font(&fonts.regular);
    let bold = doc.add_font(&fonts.bold);
    let total = pages.len();
    let link = fonts.printable(&format!(
        "{}/{}",
        site_url
            .trim_start_matches("https://")
            .trim_start_matches("http://"),
        quiz.code
    ));
    let mut out = Vec::with_capacity(total);
    for (i, placed) in pages.into_iter().enumerate() {
        let footer_right = format!("{} из {}", i + 1, total);
        let mut ops = Vec::new();
        let text =
            |ops: &mut Vec<Op>, w: Weight, size: f32, gray: f32, x: f32, y: f32, s: String| {
                ops.push(Op::StartTextSection);
                ops.push(Op::SetFillColor {
                    col: Color::Rgb(Rgb::new(gray, gray, gray, None)),
                });
                ops.push(Op::SetFont {
                    font: PdfFontHandle::External(match w {
                        Weight::Regular => regular.clone(),
                        Weight::Bold => bold.clone(),
                    }),
                    size: Pt(size),
                });
                ops.push(Op::SetTextCursor {
                    pos: Point { x: Pt(x), y: Pt(y) },
                });
                ops.push(Op::ShowText {
                    items: vec![TextItem::Text(s)],
                });
                ops.push(Op::EndTextSection);
            };
        for p in placed {
            text(&mut ops, p.weight, p.size, p.gray, p.x, p.y, p.text);
        }
        text(
            &mut ops,
            Weight::Regular,
            8.5,
            0.5,
            LEFT,
            FOOTER_Y,
            link.clone(),
        );
        let w = fonts.width(Weight::Regular, 8.5, &footer_right);
        text(
            &mut ops,
            Weight::Regular,
            8.5,
            0.5,
            RIGHT - w,
            FOOTER_Y,
            footer_right,
        );
        out.push(PdfPage::new(printpdf::Mm(210.0), printpdf::Mm(297.0), ops));
    }
    let opts = PdfSaveOptions {
        subset_fonts: false,
        ..PdfSaveOptions::default()
    };
    let mut warnings = Vec::new();
    Ok(doc.with_pages(out).save(&opts, &mut warnings))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::quiz::sample;

    fn f() -> &'static Fonts {
        fonts().expect("bundled fonts parse")
    }

    #[test]
    fn bundled_fonts_cover_russian_and_signs() {
        let fonts = f();
        for c in "АБВЁЖЯабвёжяABCxyz0123456789«»–—№₽…“”’ äöüéèçñß".chars()
        {
            assert!(
                fonts.regular.lookup_glyph_index(u32::from(c)).is_some(),
                "{c}"
            );
            assert!(fonts.bold.lookup_glyph_index(u32::from(c)).is_some(), "{c}");
        }
        assert!(fonts.width(Weight::Regular, 10.0, "Вебер") > 10.0);
        assert!(
            fonts.width(Weight::Bold, 10.0, "Вебер") >= fonts.width(Weight::Regular, 10.0, "Вебер")
        );
        assert_eq!(fonts.width(Weight::Regular, 10.0, ""), 0.0);
    }

    #[test]
    fn unknown_characters_degrade_gracefully() {
        let fonts = f();
        assert_eq!(fonts.printable("Dvořák"), "Dvořák");
        assert_eq!(fonts.printable("漢字 и\tэмодзи 🎵"), "?? и эмодзи ?");
        assert_eq!(fonts.printable("  много\n\nпробелов  "), "много пробелов");
        assert_eq!(fonts.printable("Wa\u{0308}lder"), "Wälder");
    }

    #[test]
    fn wrapping_keeps_every_character_and_fits() {
        let fonts = f();
        let text = "Мендельсон Сон в летнюю ночь ".repeat(20);
        let lines = fonts.wrap(Weight::Regular, 10.5, text.trim(), 200.0);
        assert!(lines.len() > 5);
        assert!(
            lines
                .iter()
                .all(|l| fonts.width(Weight::Regular, 10.5, l) <= 200.0)
        );
        assert_eq!(lines.join(" "), text.trim());
        let long = "Ж".repeat(500);
        let lines = fonts.wrap(Weight::Bold, 20.0, &long, 100.0);
        assert!(lines.len() > 10);
        assert_eq!(lines.concat(), long);
        assert_eq!(
            fonts.wrap(Weight::Regular, 10.0, "", 100.0),
            vec![String::new()]
        );
        assert_eq!(
            fonts.wrap(Weight::Regular, 10.0, "a b", 0.1),
            vec!["a", "b"]
        );
    }

    #[test]
    fn layout_numbers_every_excerpt_and_breaks_pages() {
        let fonts = f();
        let tracks: Vec<Track> = (0..150)
            .map(|i| {
                sample::track(
                    &format!("{i:024x}"),
                    &format!("Композитор {}", i / 30),
                    &format!("Произведение {}", i / 3),
                    Some(&format!("Часть {i}")),
                    (i % 2 == 0).then_some("Раздел с очень длинным названием, которое точно не поместится в одну строку на странице формата A4"),
                )
            })
            .collect();
        let m = Manifest::new(tracks);
        let q = sample::site().quizzes[0].info.clone();
        let pages = layout(fonts, &items(fonts, &q, &m));
        assert!(pages.len() > 3);
        let numbers: Vec<&str> = pages
            .iter()
            .flatten()
            .filter(|p| p.text.ends_with('.') && p.text[..p.text.len() - 1].parse::<u32>().is_ok())
            .map(|p| p.text.as_str())
            .collect();
        assert_eq!(numbers.len(), 150);
        assert_eq!(numbers[149], "150.");
        for page in &pages {
            assert!(!page.is_empty());
            for p in page {
                assert!(p.y >= BOTTOM - 0.01, "{p:?}");
                assert!(p.y <= TOP);
                assert!(p.x >= LEFT && p.x < RIGHT);
            }
        }
        // a heading is never the last line of a page
        for page in &pages[..pages.len() - 1] {
            let last = page.last().expect("line");
            assert!(!last.heading, "{last:?}");
        }
    }

    #[test]
    fn single_excerpt_works_are_one_numbered_line() {
        let fonts = f();
        let site = sample::site();
        let q = &site.quizzes[1];
        let pages = layout(fonts, &items(fonts, &q.info, &q.manifest));
        let texts: Vec<&str> = pages.iter().flatten().map(|p| p.text.as_str()).collect();
        let i = texts.iter().position(|t| *t == "Липа").expect("work line");
        assert_eq!(texts[i - 1], "3.");
        assert!(texts.contains(&"Увертюра – Тема леса"));
        assert!(texts.contains(&"№3 Ария <Макса> & хор"));
    }

    #[test]
    fn renders_a_pdf_for_every_sample_quiz() {
        let site = sample::site();
        for q in &site.quizzes {
            let bytes = render(&q.info, &q.manifest, "https://ear.example").expect("pdf");
            assert!(bytes.starts_with(b"%PDF-"), "{}", q.info.code);
            assert!(
                bytes.len() < 400_000,
                "{} is {} bytes",
                q.info.code,
                bytes.len()
            );
            let tail =
                String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(64)..]).into_owned();
            assert!(tail.contains("%%EOF"));
        }
    }

    #[test]
    fn hostile_titles_do_not_break_rendering() {
        let mut q = sample::site().quizzes[0].clone();
        q.info.title = "(\\) ) ( <script> %PDF-1.0 endobj\u{0}".into();
        let m = Manifest::new(vec![sample::track(
            "0123456789abcdef01234567",
            ")(",
            "\\",
            Some("%%EOF"),
            Some(&"x".repeat(3000)),
        )]);
        let bytes = render(&q.info, &m, "https://ear.example").expect("pdf");
        assert!(bytes.starts_with(b"%PDF-"));
    }
}
