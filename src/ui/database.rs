//! What the database is doing: what is wrong in words, then the numbers. A statement or a name of ours is in no
//! language (`zxx`).

use maud::{Html, html};

use super::Sample;
use super::usage::{grouped, size};
use crate::Language;
use crate::db::watch::Statement;
use crate::service::database::{File, Report, Table, Warning, nine_in_ten};

/// `0.4 ms`, `35 ms`, or `2.1 s`
fn time(lang: Language, ns: u64) -> String {
    let ms = ns as f64 / 1e6;
    let words = match ms {
        ..10.0 => format!("{ms:.1} ms"),
        ..1000.0 => format!("{ms:.0} ms"),
        _ => format!("{:.1} s", ms / 1000.0),
    };
    lang.pick(words.clone(), words.replace('.', ","))
}

fn bytes(lang: Language, bytes: u64) -> String {
    size(lang, i64::try_from(bytes).unwrap_or(i64::MAX))
}

fn count(lang: Language, count: u64) -> String {
    grouped(lang, i64::try_from(count).unwrap_or(i64::MAX))
}

/// The one file there is needs no name.
fn warning(lang: Language, warning: &Warning) -> Html {
    let (what, then) = match warning {
        Warning::DiskFull { days, free, .. } => (
            lang.pick(
                format!("The disk will be full in {days} days"),
                format!("O disco vai encher em {days} dias"),
            ),
            lang.pick(
                format!(
                    "It has {} left, at the pace of the last weeks.",
                    bytes(lang, *free)
                ),
                format!(
                    "Restam {}, no ritmo das últimas semanas.",
                    bytes(lang, *free)
                ),
            ),
        ),
        Warning::DiskLow { free, .. } => (
            lang.pick("The disk is almost full", "O disco está quase cheio")
                .into(),
            lang.pick(
                format!(
                    "It has {} left. When there is none, nothing can be saved.",
                    bytes(lang, *free)
                ),
                format!(
                    "Restam {}. Quando acabar, nada mais pode ser salvo.",
                    bytes(lang, *free)
                ),
            ),
        ),
        Warning::LogLarge { bytes: size, .. } => (
            lang.pick(
                "The write-ahead log does not shrink",
                "O log de escrita não diminui",
            )
            .into(),
            lang.pick(
                format!(
                    "It has {}, where 4 MB is usual: something has been reading for very long.",
                    bytes(lang, *size)
                ),
                format!(
                    "Está com {}, e o normal são 4 MB: alguma leitura não termina.",
                    bytes(lang, *size)
                ),
            ),
        ),
        Warning::BecameSlow { sql, ns, before_ns } => (
            lang.pick("A statement became slow", "Uma consulta ficou lenta")
                .into(),
            slower(lang, sql, *ns, *before_ns),
        ),
        Warning::WritersWait { worst_ns, .. } => (
            lang.pick(
                "Changes wait for each other",
                "Mudanças esperam umas pelas outras",
            )
            .into(),
            lang.pick(
                format!(
                    "One waited {} in the last minutes. Only one is written at a time.",
                    time(lang, *worst_ns)
                ),
                format!(
                    "Uma esperou {} nos últimos minutos. Só uma é escrita por vez.",
                    time(lang, *worst_ns)
                ),
            ),
        ),
        Warning::FreePages { bytes: size, .. } => (
            lang.pick(
                "Much of the file is empty",
                "Boa parte do arquivo está vazia",
            )
            .into(),
            lang.pick(
                format!(
                    "{} are kept for what comes next. A VACUUM gives them back to the disk.",
                    bytes(lang, *size)
                ),
                format!(
                    "{} ficam guardados para o que vier. Um VACUUM os devolve ao disco.",
                    bytes(lang, *size)
                ),
            ),
        ),
    };
    html! { li { strong { (what) } " " (then) } }
}

fn slower(lang: Language, sql: &str, ns: u64, before: u64) -> String {
    let (now, then) = (time(lang, ns), time(lang, before));
    lang.pick(
        format!("It takes {now} on average, and took {then}: {sql}"),
        format!("Leva {now} em média, e levava {then}: {sql}"),
    )
}

pub fn database(lang: Language, report: &Report) -> Html {
    html! {
        section.card-section {
            h2 { (lang.pick("What is wrong", "O que está errado")) }
            @if report.warnings.is_empty() {
                p { (lang.pick("Nothing that asks for anything.", "Nada que peça alguma coisa.")) }
            } @else {
                ul.warnings { @for each in &report.warnings { (warning(lang, each)) } }
            }
        }
        section.card-section {
            h2 { (lang.pick("The file", "O arquivo")) }
            (files(lang, &report.files))
        }
        @if report.counting {
            section.card-section {
                h2 { (lang.pick("Statements, by the time they took in all", "Consultas, pelo tempo que levaram no total")) }
                (statements(lang, &report.statements))
                @if report.statements.len() < report.statement_count {
                    p.hint { (lang.pick(
                        format!("The first {} of {}.", report.statements.len(), report.statement_count),
                        format!("As primeiras {} de {}.", report.statements.len(), report.statement_count),
                    )) }
                }
            }
        }
        section.card-section {
            h2 { (lang.pick("The largest tables and indexes", "As maiores tabelas e índices")) }
            @if report.tables.is_empty() {
                p.hint { (lang.pick(
                    "They are sized once a day, ten minutes after the server starts, up to 2 GB.",
                    "São medidos uma vez por dia, dez minutos depois que o servidor inicia, até 2 GB.",
                )) }
            } @else {
                (tables(lang, &report.tables))
            }
        }
    }
}

/// A row for each thing that is known, and a column for each file.
fn files(lang: Language, files: &[File]) -> Html {
    type Cell = fn(Language, &File) -> Option<String>;
    let rows: [(&str, Cell); 11] = [
        (lang.pick("Size", "Tamanho"), |lang, f| {
            Some(bytes(lang, f.facts.bytes))
        }),
        (
            lang.pick("Growth a day", "Crescimento por dia"),
            |lang, f| f.facts.a_day.map(|more| size(lang, more)),
        ),
        (
            lang.pick("Empty pages in it", "Páginas vazias nele"),
            |lang, f| Some(bytes(lang, f.facts.free_bytes)),
        ),
        (
            lang.pick("Left on the disk", "Livre no disco"),
            |lang, f| f.facts.disk_free.map(|free| bytes(lang, free)),
        ),
        (lang.pick("Write-ahead log", "Log de escrita"), |lang, f| {
            Some(bytes(lang, f.facts.log_bytes))
        }),
        (
            lang.pick("Of it, not in the file yet", "Dele, ainda fora do arquivo"),
            |lang, f| {
                f.facts
                    .log_waiting_bytes
                    .map(|waiting| bytes(lang, waiting))
            },
        ),
        (
            lang.pick("Times the log started over", "Vezes que o log recomeçou"),
            |lang, f| f.facts.log_restarts.map(|times| count(lang, times.into())),
        ),
        (
            lang.pick("Changes written", "Mudanças escritas"),
            |lang, f| Some(count(lang, f.writer.held.count)),
        ),
        (
            lang.pick("Wait to write", "Espera para escrever"),
            |lang, f| Some(mean_and_worst(lang, &f.writer.waited)),
        ),
        (lang.pick("Time to write", "Tempo escrevendo"), |lang, f| {
            Some(mean_and_worst(lang, &f.writer.held))
        }),
        (
            lang.pick("Reading now, and at most", "Lendo agora, e no máximo"),
            |lang, f| {
                Some(format!(
                    "{} / {}",
                    count(lang, f.reading as u64),
                    count(lang, f.most_reading as u64)
                ))
            },
        ),
    ];
    html! {
        div.usage tabindex="0" role="region" aria-label=(lang.pick("The file", "O arquivo")) {
            table {
                @if files.len() > 1 {
                    thead { tr { th {} @for file in files { th.number scope="col" { (file.name) } } } }
                }
                tbody {
                    @for (title, cell) in rows {
                        @let cells: Vec<_> = files.iter().map(|file| cell(lang, file)).collect();
                        @if cells.iter().any(Option::is_some) {
                            tr {
                                th scope="row" { (title) }
                                @for cell in cells { td.number { (cell.unwrap_or_default()) } }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn mean_and_worst(lang: Language, spread: &crate::db::watch::Spread) -> String {
    let (mean, worst) = (time(lang, spread.mean_ns()), time(lang, spread.worst_ns));
    let who = spread
        .worst_in
        .as_ref()
        .map(|name| format!(" ({name})"))
        .unwrap_or_default();
    lang.pick(
        format!("{mean} on average, {worst} at worst{who}"),
        format!("{mean} em média, {worst} no pior caso{who}"),
    )
}

fn statements(lang: Language, rows: &[Statement]) -> Html {
    let titles = [
        lang.pick("Times", "Vezes"),
        lang.pick("In all", "No total"),
        lang.pick("Average", "Média"),
        lang.pick("9 in 10 under", "9 em 10 abaixo de"),
        lang.pick("Worst", "Pior"),
        lang.pick("Rows each", "Linhas cada"),
    ];
    html! {
        div.usage tabindex="0" role="region" aria-label=(lang.pick("Statements", "Consultas")) {
            table {
                thead { tr {
                    th scope="col" { (lang.pick("Statement", "Consulta")) }
                    @for title in titles { th.number scope="col" { (title) } }
                } }
                tbody { @for row in rows { tr {
                    th scope="row" {
                        @if row.sql.chars().count() > SHORT {
                            details { summary { code lang="zxx" { (row.sql.chars().take(SHORT).collect::<String>()) "…" } } code lang="zxx" { (row.sql) } }
                        } @else { code lang="zxx" { (row.sql) } }
                        @if let Some(who) = &row.time.worst_in {
                            p.hint { (lang.pick(html! { "Slowest in " code lang="zxx" { (who) } }, html! { "Mais lenta em " code lang="zxx" { (who) } })) }
                        }
                        @if row.scanned >= SCANNED_MANY {
                            p.unusual { (lang.pick(
                                format!("goes through {} rows of a table each time", count(lang, row.scanned)),
                                format!("percorre {} linhas de uma tabela a cada vez", count(lang, row.scanned)),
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

fn tables(lang: Language, rows: &[Table]) -> Html {
    html! {
        div.usage tabindex="0" role="region" aria-label=(lang.pick("Tables and indexes", "Tabelas e índices")) {
            table { tbody { @for row in rows { tr {
                th scope="row" {
                    code lang="zxx" { (row.name) }
                    @if let Some(table) = &row.index_of {
                        " " (lang.pick(html! { "index of " code lang="zxx" { (table) } }, html! { "índice de " code lang="zxx" { (table) } }))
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
    vec![(
        lang.pick("Database", "Banco de dados"),
        database(lang, &report),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_as_exact_as_is_of_use() {
        let (en, pt) = (Language::English, Language::Portuguese);
        assert_eq!(time(en, 430_000), "0.4 ms");
        assert_eq!(time(en, 35_400_000), "35 ms");
        assert_eq!(time(pt, 2_140_000_000), "2,1 s");
    }
}
