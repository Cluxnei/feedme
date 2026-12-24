//! What the database is doing: what is wrong in words, then the numbers. A statement or a name of ours is in no
//! language (`zxx`).

use maud::{Html, html};

use super::usage::size;
use super::{Sample, relative_time};
use crate::Language;
use crate::db::watch::{BOUNDS, Spread, Statement};
use crate::service::database::{Facts, File, Report, Table, Warning, nine_in_ten};
use crate::texts::{say, say_html};
use crate::time::Timestamp;

/// `0.4 ms`, `35 ms`, or `2.1 s`
fn time(lang: Language, ns: u64) -> String {
    let ms = ns as f64 / 1e6;
    if ms >= 1000.0 {
        return say!(lang, database::seconds, number = lang.decimal(ms / 1000.0));
    }
    let number = if ms < 10.0 {
        lang.decimal(ms)
    } else {
        lang.number(ms.round() as i64)
    };
    say!(lang, database::milliseconds, number = number)
}

fn bytes(lang: Language, bytes: u64) -> String {
    size(lang, i64::try_from(bytes).unwrap_or(i64::MAX))
}

fn count(lang: Language, count: u64) -> String {
    lang.number(i64::try_from(count).unwrap_or(i64::MAX))
}

/// What is ours and in no language: SQL, the name of an operation or of a table.
fn ours(what: &str) -> Html {
    html! { code lang="zxx" { (what) } }
}

fn warning(lang: Language, warning: &Warning) -> Html {
    let (what, then) = match warning {
        Warning::DoesNotOpen { workspace, .. } => (
            say!(
                lang,
                database::workspace_does_not_open,
                workspace = workspace
            ),
            say!(lang, database::put_its_file_back).into(),
        ),
        Warning::DiskFull { days, free, .. } => (
            say!(lang, database::disk_will_be_full, count = *days),
            say!(lang, database::disk_at_this_pace, size = bytes(lang, *free)),
        ),
        Warning::DiskLow { free, .. } => (
            say!(lang, database::disk_almost_full).into(),
            say!(lang, database::disk_has_left, size = bytes(lang, *free)),
        ),
        Warning::LogLarge { bytes: size, .. } => (
            say!(lang, database::log_does_not_shrink).into(),
            say!(lang, database::log_has, size = bytes(lang, *size)),
        ),
        Warning::BecameSlow { ns, before_ns, .. } => (
            say!(lang, database::became_slow).into(),
            say!(
                lang,
                database::takes_and_took,
                now = time(lang, *ns),
                before = time(lang, *before_ns)
            ),
        ),
        Warning::WritersWait { worst_ns, .. } => (
            say!(lang, database::changes_wait).into(),
            say!(lang, database::one_waited, time = time(lang, *worst_ns)),
        ),
        Warning::FreePages { bytes: size, .. } => (
            say!(lang, database::much_is_empty).into(),
            say!(lang, database::vacuum_gives_back, size = bytes(lang, *size)),
        ),
    };
    html! { li {
        strong { (what) } " " (then)
        @if let Warning::BecameSlow { sql, .. } = warning { " " (ours(sql)) }
        @if let Warning::DoesNotOpen { why, .. } = warning { " " (ours(why)) }
        @if let Some(file) = warning.file() { " " (ours(file)) }
    } }
}

pub fn database(lang: Language, report: &Report) -> Html {
    let taken = relative_time(lang, Timestamp(report.taken_at));
    html! {
        p.notice {
            @if report.counting {
                (say_html!(lang, database::numbers_of, time = taken, since = relative_time(lang, Timestamp(report.since))))
            } @else {
                (say_html!(lang, database::counting_is_off, time = taken))
            }
        }
        section.card-section {
            h2 { (say!(lang, database::what_is_wrong)) }
            @if report.warnings.is_empty() {
                p { (say!(lang, database::nothing_wrong)) }
            } @else {
                ul.warnings { @for each in &report.warnings { (warning(lang, each)) } }
            }
        }
        section.card-section {
            h2 { (say!(lang, database::the_file)) }
            (files(lang, &report.files, report.counting))
        }
        @if report.counting {
            section.card-section {
                h2 { (say!(lang, database::statements_by_time)) }
                (statements(lang, &report.statements))
                @if report.statements.len() < report.statement_count {
                    p.hint { (say!(
                        lang,
                        database::first_of,
                        shown = count(lang, report.statements.len() as u64),
                        all = count(lang, report.statement_count as u64)
                    )) }
                }
            }
        }
        section.card-section {
            h2 { (say!(lang, database::largest_tables)) }
            @if let Some(at) = report.tables_at {
                p.hint { (say_html!(lang, database::tables_sized, time = relative_time(lang, Timestamp(at)))) }
                (tables(lang, &report.tables))
            } @else if report.counting {
                p.hint { (say!(lang, database::tables_not_sized)) }
            } @else {
                p.hint { (say_html!(lang, database::tables_never_sized, command = ours("feedme admin database --tables"))) }
            }
        }
    }
}

/// A row for each thing that is known, and a column for each file.
fn files(lang: Language, files: &[File], counting: bool) -> Html {
    type Cell = fn(Language, &File) -> Option<Html>;
    fn text(words: String) -> Option<Html> {
        Some(html! { (words) })
    }
    let rows: [(&str, Cell); 11] = [
        (say!(lang, database::size), |lang, f| {
            text(bytes(lang, f.facts.bytes))
        }),
        (say!(lang, database::growth_a_day), |lang, f| {
            text(size(lang, f.facts.a_day?))
        }),
        (say!(lang, database::empty_pages), |lang, f| {
            text(bytes(lang, f.facts.free_bytes))
        }),
        (say!(lang, database::left_on_disk), |lang, f| {
            text(bytes(lang, f.facts.disk_free?))
        }),
        (say!(lang, database::write_ahead_log), |lang, f| {
            text(bytes(lang, f.facts.log_bytes))
        }),
        (say!(lang, database::log_not_in_file), |lang, f| {
            text(bytes(lang, f.facts.log_waiting_bytes?))
        }),
        (say!(lang, database::log_started_over), |lang, f| {
            text(count(lang, f.facts.log_restarts?.into()))
        }),
        // From here on, counted.
        (say!(lang, database::changes_written), |lang, f| {
            text(count(lang, f.writer.held.count))
        }),
        (say!(lang, database::wait_to_write), |lang, f| {
            Some(mean_and_worst(lang, &f.writer.waited))
        }),
        (say!(lang, database::time_to_write), |lang, f| {
            Some(mean_and_worst(lang, &f.writer.held))
        }),
        (say!(lang, database::reading_now), |lang, f| {
            let (now, most) = (f.reading as u64, f.most_reading as u64);
            text(format!("{} / {}", count(lang, now), count(lang, most)))
        }),
    ];
    let known = if counting { rows.len() } else { 7 };
    html! {
        // One fits a narrow screen. More scroll, and there two show beside the names of the rows.
        div.usage.one-file[files.len() == 1].many-files[files.len() > 1] tabindex="0" role="region" aria-label=(say!(lang, database::the_file)) {
            table {
                @if files.len() > 1 {
                    thead { tr { th {} @for file in files { th.number scope="col" {
                        (ours(&file.name))
                        @if let Some(slug) = &file.workspace { p.hint { (ours(slug)) } }
                    } } } }
                }
                tbody {
                    @for (title, cell) in rows.into_iter().take(known) {
                        @let cells: Vec<_> = files.iter().map(|file| cell(lang, file)).collect();
                        @if cells.iter().any(Option::is_some) {
                            tr {
                                th scope="row" { (title) }
                                @for cell in cells { td.number { @if let Some(cell) = cell { (cell) } } }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn mean_and_worst(lang: Language, spread: &Spread) -> Html {
    let (mean, worst) = (time(lang, spread.mean_ns()), time(lang, spread.worst_ns));
    html! {
        (say!(lang, database::mean_and_worst, mean = mean, worst = worst))
        @if let Some(who) = &spread.worst_in { p.hint { (slowest_in(lang, who)) } }
    }
}

fn slowest_in(lang: Language, who: &str) -> Html {
    say_html!(lang, database::slowest_in, operation = ours(who))
}

fn statements(lang: Language, rows: &[Statement]) -> Html {
    let titles = [
        say!(lang, database::times),
        say!(lang, database::in_all),
        say!(lang, database::average),
        say!(lang, database::nine_in_ten),
        say!(lang, database::worst),
        say!(lang, database::rows_each),
    ];
    html! {
        div.usage.statements tabindex="0" role="region" aria-label=(say!(lang, database::statements)) {
            table {
                thead { tr {
                    th scope="col" { (say!(lang, database::statement)) }
                    @for title in titles { th.number scope="col" { (title) } }
                } }
                tbody { @for row in rows { tr {
                    th scope="row" {
                        (statement(lang, row))
                        @if row.scanned >= SCANNED_MANY && !is_sizing(&row.sql) {
                            p.unusual { (say!(
                                lang,
                                database::goes_through,
                                count = count(lang, row.scanned)
                            )) }
                        }
                    }
                    td.number { (count(lang, row.time.count)) }
                    td.number { (time(lang, row.time.total_ns)) }
                    td.number { (time(lang, row.time.mean_ns())) }
                    td.number { @if let Some(us) = nine_in_ten(&row.time) { (time(lang, us * 1000)) } @else { "–" } }
                    td.number { (time(lang, row.time.worst_ns)) }
                    td.number { (count(lang, row.rows / row.time.count.max(1))) }
                } } }
            }
        }
    }
}

/// What is seen of a longer one until it is opened.
const SHORT: usize = 90;
const SCANNED_MANY: u64 = 1000;

/// What sizes the tables reads all there is, once a day, and nobody can do anything about it.
fn is_sizing(sql: &str) -> bool {
    sql.contains(" FROM dbstat ")
}

/// Its start. Opened, all of it, how long it took how often, and what it was slowest in.
fn statement(lang: Language, row: &Statement) -> Html {
    let long = row.sql.chars().count() > SHORT;
    let short: String = row.sql.chars().take(SHORT).collect();
    html! {
        details {
            summary { code lang="zxx" { (short) @if long { "…" } } }
            @if long { p { (ours(&row.sql)) } }
            p.hint { (say!(lang, database::how_long)) }
            ul.hint { @for words in spread(lang, &row.time) { li { (words) } } }
            @if let Some(who) = &row.time.worst_in { p.hint { (slowest_in(lang, who)) } }
        }
    }
}

/// `under 1 ms: 40`, for each length of time that something took.
fn spread(lang: Language, spread: &Spread) -> Vec<String> {
    let words = |(slot, times): (usize, &u64)| {
        let limit = |us: u64| time(lang, us * 1000);
        let counted = count(lang, *times);
        match BOUNDS.get(slot) {
            Some(us) => say!(lang, database::under, time = limit(*us), times = counted),
            None => {
                let last = limit(BOUNDS[BOUNDS.len() - 1]);
                say!(lang, database::or_more, time = last, times = counted)
            }
        }
    };
    let all = spread.times.iter().enumerate();
    all.filter(|(_, times)| **times > 0).map(words).collect()
}

fn tables(lang: Language, rows: &[Table]) -> Html {
    html! {
        div.usage tabindex="0" role="region" aria-label=(say!(lang, database::tables_and_indexes)) {
            table { tbody { @for row in rows { tr {
                th scope="row" {
                    (ours(&row.name))
                    @if let Some(table) = &row.index_of {
                        " " (say_html!(lang, database::index_of, table = ours(table)))
                    }
                }
                td.number { (bytes(lang, row.bytes)) }
            } } } }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let mut report = Report::empty();
    report.warnings = vec![
        Warning::DiskFull {
            file: String::new(),
            days: 12,
            free: 3_221_225_472,
        },
        Warning::BecameSlow {
            sql: "SELECT id FROM cards WHERE column_id = ?1".into(),
            ns: 412_000_000,
            before_ns: 3_100_000,
        },
    ];
    report.files = vec![File {
        facts: Facts {
            bytes: 52_428_800,
            log_bytes: 4_194_304,
            a_day: Some(1_258_291),
            ..Facts::default()
        },
        ..File::default()
    }];
    let mut statement = Statement::new("SELECT id FROM cards WHERE column_id = ?1");
    statement.rows = 60_200;
    statement.time = Spread {
        count: 1_204,
        total_ns: 2_408_000_000,
        worst_ns: 38_000_000,
        times: [0, 1_100, 100, 4, 0, 0],
        worst_in: Some("GET /w/{ws}/board".into()),
    };
    report.statements = vec![statement];
    report.statement_count = report.statements.len();
    vec![(say!(lang, database::database), database(lang, &report))]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_as_exact_as_is_of_use() {
        let (en, pt) = (Language::English, Language::Portuguese);
        assert_eq!(time(en, 430_000), "0.4\u{a0}ms");
        assert_eq!(time(en, 35_400_000), "35\u{a0}ms");
        assert_eq!(time(pt, 2_140_000_000), "2,1\u{a0}s");
    }

    #[test]
    fn only_the_lengths_that_were_seen_are_told() {
        let seen = Spread {
            times: [0, 40, 0, 0, 0, 2],
            ..Spread::default()
        };
        let words = spread(Language::English, &seen);
        assert_eq!(words, ["under 1.0\u{a0}ms: 40", "1.0\u{a0}s or more: 2"]);
    }
}
