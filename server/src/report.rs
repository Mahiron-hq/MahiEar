use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use jiff::civil::{Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan};
use tokio_util::sync::CancellationToken;

use crate::db::{self, Db, ReportData};
use crate::library::{FileProblem, unix_now};
use crate::notify::Notifier;
use crate::quiz::{Cadence, Site};

const MESSAGE_LIMIT: usize = 3800;
const SEEN_EVENTS_TTL_DAYS: i64 = 400;
const BACKUPS_KEPT: usize = 14;

pub struct Schedule {
    pub at: Time,
    pub tz: TimeZone,
}

impl Schedule {
    pub fn next_after(&self, last: Timestamp, cadence: Cadence) -> Timestamp {
        let local = last.to_zoned(self.tz.clone());
        let mut date = local.date();
        loop {
            let day_ok = cadence == Cadence::Daily || date.weekday() == Weekday::Monday;
            let candidate = date
                .to_datetime(self.at)
                .to_zoned(self.tz.clone())
                .map(|z| z.timestamp());
            match candidate {
                Ok(ts) if day_ok && ts > last => return ts,
                _ => match date.tomorrow() {
                    Ok(d) => date = d,
                    Err(_) => return last.checked_add(24.hours()).unwrap_or(last),
                },
            }
        }
    }

    fn format(&self, unix: i64) -> String {
        Timestamp::from_second(unix)
            .map(|t| {
                t.to_zoned(self.tz.clone())
                    .strftime("%d.%m.%Y %H:%M")
                    .to_string()
            })
            .unwrap_or_default()
    }
}

const MAX_WAIT: u64 = 300;

// one pass over all quizzes; returns how long to sleep before the next pass
async fn report_pass(
    db: &Arc<Db>,
    site: &Site,
    notifier: &Notifier,
    schedule: &Arc<Schedule>,
) -> Duration {
    let mut wait = MAX_WAIT;
    for q in site.quizzes.iter().filter(|q| q.info.reachable()) {
        let code = q.info.code.clone();
        let init = code.clone();
        if let Err(e) = db
            .call(move |c| db::init_report_clock(c, &init, unix_now()))
            .await
        {
            tracing::error!(quiz = %code, error = %e, "cannot initialise report clock");
            continue;
        }
        let read = code.clone();
        let last = match db.call(move |c| db::last_report_at(c, &read)).await {
            Ok(Some(last)) => last,
            Ok(None) => continue,
            Err(e) => {
                tracing::error!(quiz = %code, error = %e, "report clock read failed");
                wait = wait.min(60);
                continue;
            }
        };
        let cadence = q.info.report;
        let due = Timestamp::from_second(last)
            .map(|t| schedule.next_after(t, cadence))
            .unwrap_or_else(|_| Timestamp::now());
        let now = Timestamp::now();
        if now < due {
            let left = (due.as_second() - now.as_second()).max(1);
            wait = wait.min(u64::try_from(left).unwrap_or(1));
            continue;
        }
        let s = Arc::clone(schedule);
        let title = q.info.title.clone();
        let quiz = code.clone();
        let restricted = q.info.restricted();
        match db
            .call(move |c| {
                db::close_report_period(c, &quiz, now.as_second(), restricted, |d| {
                    render_report(d, &s, &title, cadence)
                })
            })
            .await
        {
            Ok(data) => {
                tracing::info!(quiz = %code, changes = data.changes.len(), "report queued");
                notifier.wake();
            }
            Err(e) => tracing::error!(quiz = %code, error = %e, "report generation failed"),
        }
        wait = 1;
    }
    Duration::from_secs(wait.max(1))
}

pub async fn run_reports(
    db: Arc<Db>,
    site: Arc<ArcSwap<Site>>,
    notifier: Notifier,
    schedule: Schedule,
    cancel: CancellationToken,
) {
    let schedule = Arc::new(schedule);
    loop {
        let current = site.load_full();
        let wait = report_pass(&db, &current, &notifier, &schedule).await;
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(wait) => {}
        }
    }
}

pub fn render_report(
    d: &ReportData,
    schedule: &Schedule,
    title: &str,
    cadence: Cadence,
) -> Vec<String> {
    let period = format!(
        "{} – {}",
        schedule.format(d.period_start),
        schedule.format(d.period_end)
    );
    let name = escape(title);
    let access = d.access.map(|a| {
        format!(
            "Доступ: заявок +{}, выдано +{}, входов на сайт +{}",
            a.requests, a.grants, a.logins
        )
    });
    let quiet_access = d
        .access
        .is_none_or(|a| a.requests == 0 && a.grants == 0 && a.logins == 0);
    if d.changes.is_empty() && d.new_completions == 0 {
        let span = d.period_end - d.period_start;
        let mut text = if span <= 26 * 3600 {
            format!("{name}: за сутки изменений нет")
        } else if cadence == Cadence::Weekly && span <= 8 * 86_400 {
            format!("{name}: за неделю изменений нет")
        } else {
            format!("{name}: изменений нет\n<i>{}</i>", escape(&period))
        };
        if !quiet_access && let Some(a) = &access {
            text.push('\n');
            text.push_str(a);
        }
        return vec![text];
    }
    let new_plays: i64 = d.changes.iter().map(|c| c.plays).sum();
    let mut lines = vec![
        format!("<b>MahiEar · {name}</b>"),
        format!(
            "<i>{} · {}</i>",
            if cadence == Cadence::Weekly {
                "отчёт за неделю"
            } else {
                "отчёт"
            },
            escape(&period)
        ),
        String::new(),
        format!("<b>Новые прослушивания: +{new_plays}</b>"),
    ];
    lines.extend(
        d.changes
            .iter()
            .map(|c| format!("+{} · {}", c.plays, escape(&c.title))),
    );
    lines.push(String::new());
    lines.push(format!(
        "<b>Завершённые прогоны: +{}</b>",
        d.new_completions
    ));
    for (what, factor) in [
        ("прослушиваний", d.spike_plays),
        ("завершённых прогонов", d.spike_completions),
    ] {
        if let Some(f) = factor {
            lines.push(String::new());
            lines.push(if f > 0 {
                format!("<b>Внимание:</b> {what} в {f} раз больше обычного, возможна накрутка")
            } else {
                format!("<b>Внимание:</b> необычно много {what}, возможна накрутка")
            });
        }
    }
    lines.push(String::new());
    lines.push("<b>Всего</b>".to_owned());
    lines.push(format!("Прослушиваний: {}", d.total_plays));
    lines.push(format!("Завершённых прогонов: {}", d.total_completions));
    if let Some(a) = access {
        lines.push(String::new());
        lines.push(a);
    }
    chunk(&lines)
}

pub fn render_problems(title: &str, problems: &[FileProblem]) -> Vec<String> {
    let mut lines = vec![
        format!(
            "<b>MahiEar · {} · файлы не опубликованы: {}</b>",
            escape(title),
            problems.len()
        ),
        String::new(),
    ];
    for p in problems {
        lines.push(format!(
            "• {}\n  <i>{}</i>",
            escape(&p.file),
            escape(&p.reason)
        ));
    }
    chunk(&lines)
}

fn chunk(lines: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for line in lines {
        if !cur.is_empty() && cur.len() + line.len() + 1 > MESSAGE_LIMIT {
            out.push(std::mem::take(&mut cur).trim_end().to_owned());
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim_end().to_owned());
    }
    out
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub async fn run_maintenance(db: Arc<Db>, backup_dir: PathBuf, cancel: CancellationToken) {
    loop {
        if let Err(e) = tokio::fs::create_dir_all(&backup_dir).await {
            tracing::error!(error = %e, dir = %backup_dir.display(), "cannot create backup dir");
        } else {
            let name = format!(
                "stats-{}.sqlite",
                Timestamp::now().strftime("%Y%m%d-%H%M%S")
            );
            let path = backup_dir.join(name);
            let before = unix_now() - SEEN_EVENTS_TTL_DAYS * 86_400;
            let target = path.clone();
            let res = db
                .call(move |c| {
                    db::prune_seen(c, before)?;
                    crate::access::prune(c, unix_now())?;
                    db::backup_to(c, &target)
                })
                .await;
            match res {
                Ok(()) => {
                    restrict(&path);
                    tracing::info!(file = %path.display(), "backup written");
                    if let Err(e) = prune_backups(&backup_dir) {
                        tracing::warn!(error = %e, "old backups not removed");
                    }
                }
                Err(e) => tracing::error!(error = %e, "backup failed"),
            }
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = tokio::time::sleep(Duration::from_secs(24 * 3600)) => {}
        }
    }
}

#[cfg(unix)]
fn restrict(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
        tracing::warn!(error = %e, "cannot restrict backup permissions");
    }
}

#[cfg(not(unix))]
fn restrict(_path: &std::path::Path) {}

fn prune_backups(dir: &std::path::Path) -> std::io::Result<()> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("stats-") && n.ends_with(".sqlite"))
        })
        .collect();
    files.sort();
    let excess = files.len().saturating_sub(BACKUPS_KEPT);
    for f in files.into_iter().take(excess) {
        std::fs::remove_file(f)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TrackDelta;

    fn moscow() -> Schedule {
        Schedule {
            at: Time::constant(21, 0, 0, 0),
            tz: TimeZone::get("Europe/Moscow").expect("tzdb"),
        }
    }

    fn ts(s: &str) -> Timestamp {
        s.parse().expect("timestamp")
    }

    #[test]
    fn next_report_time() {
        let s = moscow();
        assert_eq!(
            s.next_after(ts("2026-10-30T10:00:00Z"), Cadence::Daily),
            ts("2026-10-30T18:00:00Z")
        );
        assert_eq!(
            s.next_after(ts("2026-10-30T18:00:00Z"), Cadence::Daily),
            ts("2026-10-31T18:00:00Z")
        );
        assert_eq!(
            s.next_after(ts("2026-10-30T19:00:00Z"), Cadence::Daily),
            ts("2026-10-31T18:00:00Z")
        );
    }

    #[test]
    fn weekly_reports_fall_on_monday_evening() {
        let s = moscow();
        // 2026-12-06 is a Sunday
        assert_eq!(
            s.next_after(ts("2026-12-06T10:00:00Z"), Cadence::Weekly),
            ts("2026-12-07T18:00:00Z")
        );
        // Monday before 21:00 Moscow time: the same evening
        assert_eq!(
            s.next_after(ts("2026-12-07T17:59:59Z"), Cadence::Weekly),
            ts("2026-12-07T18:00:00Z")
        );
        // exactly at report time: a week later
        assert_eq!(
            s.next_after(ts("2026-12-07T18:00:00Z"), Cadence::Weekly),
            ts("2026-12-14T18:00:00Z")
        );
        // Monday late night in Moscow is already Tuesday there
        assert_eq!(
            s.next_after(ts("2026-12-07T21:30:00Z"), Cadence::Weekly),
            ts("2026-12-14T18:00:00Z")
        );
        // a clock months behind catches up with one report, not a backlog
        let next = s.next_after(ts("2026-01-01T00:00:00Z"), Cadence::Weekly);
        assert_eq!(next, ts("2026-01-05T18:00:00Z"));
    }

    #[test]
    fn next_report_time_across_dst() {
        let s = Schedule {
            at: Time::constant(2, 30, 0, 0),
            tz: TimeZone::get("Europe/Berlin").expect("tzdb"),
        };
        for cadence in [Cadence::Daily, Cadence::Weekly] {
            let next = s.next_after(ts("2026-03-28T12:00:00Z"), cadence);
            assert!(next > ts("2026-03-28T12:00:00Z"));
            assert!(next < ts("2026-04-07T12:00:00Z"));
        }
    }

    fn data(changes: Vec<TrackDelta>, completions: i64, span: i64) -> ReportData {
        ReportData {
            period_start: 1_790_000_000,
            period_end: 1_790_000_000 + span,
            changes,
            new_completions: completions,
            total_plays: 10,
            total_completions: 3,
            spike_plays: None,
            spike_completions: None,
            access: None,
        }
    }

    #[test]
    fn restricted_quizzes_report_access() {
        let s = moscow();
        let mut d = data(Vec::new(), 0, 86_400);
        d.access = Some(crate::access::Counts::default());
        let quiet = render_report(&d, &s, "Q", Cadence::Daily);
        assert_eq!(quiet, vec!["Q: за сутки изменений нет".to_owned()]);
        d.access = Some(crate::access::Counts {
            requests: 2,
            grants: 1,
            logins: 3,
        });
        let text = render_report(&d, &s, "Q", Cadence::Daily).join(
            "
",
        );
        assert!(
            text.contains("Доступ: заявок +2, выдано +1, входов на сайт +3"),
            "{text}"
        );
        let mut d = data(
            vec![TrackDelta {
                title: "T".into(),
                plays: 1,
            }],
            0,
            86_400,
        );
        d.access = Some(crate::access::Counts::default());
        let text = render_report(&d, &s, "Q", Cadence::Daily).join(
            "
",
        );
        assert!(
            text.contains("Доступ: заявок +0, выдано +0, входов на сайт +0"),
            "{text}"
        );
    }

    #[test]
    fn quiet_periods_are_one_short_message() {
        let s = moscow();
        assert_eq!(
            render_report(&data(vec![], 0, 86_400), &s, "Вебер", Cadence::Daily),
            vec!["Вебер: за сутки изменений нет"]
        );
        assert_eq!(
            render_report(&data(vec![], 0, 7 * 86_400), &s, "Вебер", Cadence::Weekly),
            vec!["Вебер: за неделю изменений нет"]
        );
        let long = render_report(&data(vec![], 0, 3 * 86_400), &s, "Вебер", Cadence::Daily);
        assert!(long[0].starts_with("Вебер: изменений нет"));
        let long = render_report(&data(vec![], 0, 30 * 86_400), &s, "Вебер", Cadence::Weekly);
        assert!(long[0].starts_with("Вебер: изменений нет\n<i>"));
    }

    #[test]
    fn report_lists_changes_escaped_with_the_quiz_name() {
        let msg = render_report(
            &data(
                vec![TrackDelta {
                    title: "Вебер - <Ария> & хор".into(),
                    plays: 3,
                }],
                1,
                86_400,
            ),
            &moscow(),
            "Мендельсон <&> Шуман",
            Cadence::Daily,
        );
        assert_eq!(msg.len(), 1);
        assert!(msg[0].starts_with("<b>MahiEar · Мендельсон &lt;&amp;&gt; Шуман</b>"));
        assert!(msg[0].contains("+3 · Вебер - &lt;Ария&gt; &amp; хор"));
        assert!(msg[0].contains("Новые прослушивания: +3"));
        assert!(msg[0].contains("Завершённые прогоны: +1"));
        assert!(msg[0].contains("Завершённых прогонов: 3"));
        assert!(!msg[0].contains("за неделю"));
        let weekly = render_report(
            &data(vec![], 2, 7 * 86_400),
            &moscow(),
            "Вебер",
            Cadence::Weekly,
        );
        assert!(weekly[0].contains("отчёт за неделю"));
    }

    #[test]
    fn spike_is_flagged() {
        let mut d = data(
            vec![TrackDelta {
                title: "A".into(),
                plays: 900,
            }],
            0,
            86_400,
        );
        d.spike_plays = Some(9);
        d.spike_completions = Some(0);
        let msg = render_report(&d, &moscow(), "Q", Cadence::Daily);
        assert!(msg[0].contains("прослушиваний в 9 раз больше обычного"));
        assert!(msg[0].contains("необычно много завершённых прогонов"));
    }

    #[test]
    fn long_reports_are_split() {
        let changes = (0..300)
            .map(|i| TrackDelta {
                title: format!("Отрывок номер {i} с длинным названием"),
                plays: 1,
            })
            .collect();
        let msgs = render_report(&data(changes, 0, 86_400), &moscow(), "Q", Cadence::Daily);
        assert!(msgs.len() > 1);
        assert!(msgs.iter().all(|m| m.len() <= MESSAGE_LIMIT));
        assert!(msgs[0].starts_with("<b>MahiEar · Q</b>"));
    }

    #[test]
    fn one_huge_line_is_not_lost() {
        let msgs = chunk(&["x".repeat(MESSAGE_LIMIT * 2), "tail".into()]);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1], "tail");
        assert!(chunk(&[String::new(), "  ".into()]).is_empty());
    }

    #[test]
    fn problems_name_the_quiz() {
        let msgs = render_problems(
            "Новая <викторина>",
            &[FileProblem {
                file: "1. a.mp3".into(),
                reason: "битый файл".into(),
            }],
        );
        assert!(msgs[0].contains("Новая &lt;викторина&gt; · файлы не опубликованы: 1"));
        assert!(msgs[0].contains("битый файл"));
    }

    #[test]
    fn old_backups_are_pruned() {
        let dir = tempfile::tempdir().expect("tempdir");
        for i in 0..20 {
            std::fs::write(dir.path().join(format!("stats-2026010{i:02}.sqlite")), b"x")
                .expect("write");
        }
        std::fs::write(dir.path().join("keep-me.txt"), b"x").expect("write");
        prune_backups(dir.path()).expect("prune");
        let left: Vec<String> = std::fs::read_dir(dir.path())
            .expect("dir")
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        assert_eq!(left.len(), BACKUPS_KEPT + 1);
        assert!(left.contains(&"keep-me.txt".to_owned()));
        assert!(left.contains(&"stats-202601019.sqlite".to_owned()));
        assert!(!left.contains(&"stats-202601000.sqlite".to_owned()));
    }
}
