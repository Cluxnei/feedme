//! A board's settings, for admins: its name, its columns, archiving it, and the other boards. Every
//! change is a plain form posted to this same page, which shows a refusal beside what it is about.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{CsrfForm, Cx, WebResult};
use crate::page::PageRequest;
use crate::service::board::boards::{
    self, Board, Column, ColumnPatch, NAME_MAX, NewColumn, Refusal,
};
use crate::service::board::{Kind, Place};
use crate::ui::form::{
    Form, Move, field, form, move_button, name_input, name_input_with, panel, refusal, select,
    submit,
};
use crate::ui::shell::{Nav, page_header_with};
use crate::ui::tag;
use crate::{App, Error, Language};

pub fn router() -> Router<App> {
    Router::new().route("/w/{ws}/boards/{board}", get(show).post(change))
}

/// The settings of a board, by its id.
pub(super) fn path(cx: &Cx, board: &str) -> String {
    cx.path(&format!("boards/{board}"))
}

/// What a form asks for, by the button that sent it.
#[derive(Clone, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Change {
    RenameBoard {
        name: String,
    },
    Archive,
    /// This board or another.
    Restore {
        board: String,
    },
    CreateBoard {
        name: String,
    },
    CreateColumn {
        name: String,
        kind: Kind,
    },
    RenameColumn {
        column: String,
        name: String,
    },
    ColumnEarlier {
        column: String,
    },
    ColumnLater {
        column: String,
    },
    DeleteColumn {
        column: String,
    },
}

impl Change {
    /// The id of the column in the list that it is about.
    fn column(&self) -> Option<&str> {
        match self {
            Self::RenameColumn { column, .. }
            | Self::ColumnEarlier { column }
            | Self::ColumnLater { column }
            | Self::DeleteColumn { column } => Some(column),
            _ => None,
        }
    }
}

struct Refused {
    change: Change,
    message: String,
}

#[derive(Default, Deserialize)]
struct After {
    /// The column that was just moved, and the button that did it.
    earlier: Option<String>,
    later: Option<String>,
    /// The column that was just created or renamed, or the one beside a column that was deleted.
    named: Option<String>,
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Path((_, board)): Path<(String, String)>,
    Query(after): Query<After>,
) -> WebResult<Html> {
    page(&app, &cx, board, &after, None).await
}

async fn change(
    State(app): State<App>,
    cx: Cx,
    Path((_, board)): Path<(String, String)>,
    CsrfForm(change): CsrfForm<Change>,
) -> WebResult<Response> {
    let done = {
        let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
        let (board, change) = (board.clone(), change.clone());
        app.call(move |app| {
            let update = |column: &str, patch| {
                boards::update_column(app, &actor, &slug, &board, column, patch)
            };
            // Where to go next: a board's settings, and a query.
            let mut next = (board.clone(), String::new());
            match change {
                Change::RenameBoard { name } => {
                    boards::rename(app, &actor, &slug, &board, &name)?;
                }
                Change::Archive => {
                    boards::set_archived(app, &actor, &slug, &board, true)?;
                }
                Change::Restore { board } => {
                    next.0 = boards::set_archived(app, &actor, &slug, &board, false)?.id;
                }
                Change::CreateBoard { name } => {
                    next.0 = boards::create(app, &actor, &slug, &name)?.id;
                }
                Change::CreateColumn { name, kind } => {
                    let now = boards::get(app, &actor, &slug, Some(&board))?;
                    let alike = now.columns.iter().rfind(|column| column.kind == kind);
                    let place = alike.map(|column| Place::After(column.id.clone()));
                    let new = NewColumn { name, kind, place };
                    let column = boards::create_column(app, &actor, &slug, &board, new)?;
                    next.1 = format!("?named={}", column.id);
                }
                Change::RenameColumn { column, name } => {
                    let patch = ColumnPatch {
                        name: Some(name),
                        place: None,
                    };
                    update(&column, patch)?;
                    next.1 = format!("?named={column}");
                }
                Change::ColumnEarlier { column } => {
                    let columns = boards::get(app, &actor, &slug, Some(&board))?.columns;
                    if let Some(other) = neighbour(&columns, &column, -1)? {
                        let place = Some(Place::Before(other));
                        update(&column, ColumnPatch { name: None, place })?;
                    }
                    next.1 = format!("?earlier={column}");
                }
                Change::ColumnLater { column } => {
                    let columns = boards::get(app, &actor, &slug, Some(&board))?.columns;
                    if let Some(other) = neighbour(&columns, &column, 1)? {
                        let place = Some(Place::After(other));
                        update(&column, ColumnPatch { name: None, place })?;
                    }
                    next.1 = format!("?later={column}");
                }
                Change::DeleteColumn { column } => {
                    let columns = boards::get(app, &actor, &slug, Some(&board))?.columns;
                    let beside = match neighbour(&columns, &column, 1)? {
                        None => neighbour(&columns, &column, -1)?,
                        next => next,
                    };
                    boards::delete_column(app, &actor, &slug, &board, &column)?;
                    if let Some(beside) = beside {
                        next.1 = format!("?named={beside}");
                    }
                }
            }
            Ok(next)
        })
        .await
    };
    let error = match done {
        Ok((board, query)) => {
            let to = format!("{}{query}", path(&cx, &board));
            return Ok(Redirect::to(&to).into_response());
        }
        Err(error) => error,
    };
    let Some(message) = explain(cx.lang, &error) else {
        return Err(error.into());
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let refused = Refused { change, message };
    let page = page(&app, &cx, board, &After::default(), Some(refused)).await?;
    Ok((status, page).into_response())
}

/// The id of the column `by` places from this one, None at the end of the board.
fn neighbour(columns: &[Column], id: &str, by: isize) -> Result<Option<String>, Error> {
    let at = columns.iter().position(|column| column.id == id);
    let at = at.ok_or(Error::NotFound("column"))?;
    let other = at.checked_add_signed(by).and_then(|at| columns.get(at));
    Ok(other.map(|column| column.id.clone()))
}

/// What went wrong and what to do, for a person who cannot move cards here. None for what is not
/// about the form: that has a page of its own.
fn explain(lang: Language, error: &Error) -> Option<String> {
    let refusal = match error {
        Error::Board(refusal) => refusal,
        Error::Invalid { field: "name", .. } => {
            return Some(match lang {
                Language::English => format!("Write a name of up to {NAME_MAX} characters."),
                Language::Portuguese => format!("Escreva um nome de até {NAME_MAX} caracteres."),
            });
        }
        Error::NotFound("column") => {
            let gone = lang.pick(
                "Someone deleted this column in the meantime. The list below is current.",
                "Alguém excluiu essa coluna nesse meio-tempo. A lista abaixo está atualizada.",
            );
            return Some(gone.into());
        }
        _ => return None,
    };
    let words = match refusal {
        Refusal::BoardNameTaken => lang.pick(
            "There is a board with this name, perhaps an archived one. Choose another name.",
            "Já existe um board com esse nome, talvez arquivado. Escolha outro nome.",
        ),
        Refusal::ColumnNameTaken => lang.pick(
            "This board has a column with this name. Choose another name.",
            "Este board já tem uma coluna com esse nome. Escolha outro nome.",
        ),
        Refusal::ColumnHasCards { cards, archived } => {
            let (cards, archived) = (count(lang, *cards), count_archived(lang, *archived));
            let what = match (cards, archived) {
                (Some(cards), Some(archived)) => {
                    format!("{cards} {} {archived}", lang.pick("and", "e"))
                }
                (cards, archived) => cards.or(archived).unwrap_or_default(),
            };
            return Some(match lang {
                Language::English => format!(
                    "Only an empty column can be deleted, and this one has {what}. Ask an agent to \
                     move them to another column first."
                ),
                Language::Portuguese => format!(
                    "Só dá para excluir uma coluna vazia, e esta tem {what}. Peça antes a um agente \
                     para levar tudo para outra coluna."
                ),
            });
        }
        Refusal::LastOfKind(kind) => {
            let kind = kind_words(lang, *kind);
            return Some(match lang {
                Language::English => format!(
                    "A board needs a column of each kind, and this is the last “{kind}” one. Rename \
                     it, or create another of that kind first."
                ),
                Language::Portuguese => format!(
                    "Um board precisa de uma coluna de cada tipo, e esta é a última do tipo “{kind}”. \
                     Mude o nome dela, ou crie antes outra desse tipo."
                ),
            });
        }
        Refusal::OnlyBoard => lang.pick(
            "This is the only board. Create another one before you archive it.",
            "Este é o único board. Crie outro antes de arquivá-lo.",
        ),
        Refusal::CardsClaimed(keys) => {
            let keys = keys.join(", ");
            return Some(match lang {
                Language::English => {
                    format!("Agents are working on {keys}. Archive the board when they finish.")
                }
                Language::Portuguese => {
                    format!("Há agentes trabalhando em {keys}. Arquive o board quando terminarem.")
                }
            });
        }
        Refusal::BoardArchived => lang.pick(
            "Someone archived this board in the meantime. Restore it to change it.",
            "Alguém arquivou este board nesse meio-tempo. Restaure-o para fazer mudanças.",
        ),
    };
    Some(words.into())
}

fn count(lang: Language, cards: i64) -> Option<String> {
    match cards {
        0 => None,
        1 => Some("1 card".into()),
        _ => Some(format!("{cards} {}", lang.pick("cards", "cards"))),
    }
}

fn count_archived(lang: Language, cards: i64) -> Option<String> {
    let words = match cards {
        0 => return None,
        1 => lang.pick("archived card", "card arquivado"),
        _ => lang.pick("archived cards", "cards arquivados"),
    };
    Some(format!("{cards} {words}"))
}

fn kind_words(lang: Language, kind: Kind) -> &'static str {
    match kind {
        Kind::Todo => lang.pick("to do", "a fazer"),
        Kind::Doing => lang.pick("in progress", "em andamento"),
        Kind::Done => lang.pick("done", "concluído"),
    }
}

async fn page(
    app: &App,
    cx: &Cx,
    board: String,
    after: &After,
    refused: Option<Refused>,
) -> WebResult<Html> {
    if !boards::may_manage(&cx.access) {
        return Err(Error::Forbidden("board settings are for admins".into()).into());
    }
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    let (board, active, archived) = app
        .call(move |app| {
            let all = PageRequest {
                limit: Some(100),
                cursor: None,
            };
            Ok((
                boards::get(app, &actor, &slug, Some(&board))?,
                boards::list(app, &actor, &slug, false, &all)?.items,
                boards::list(app, &actor, &slug, true, &all)?.items,
            ))
        })
        .await?;
    let lang = cx.lang;
    let here = path(cx, &board.id);
    let is_archived = board.archived_at.is_some();
    let message = refused.as_ref().map(|refused| refused.message.as_str());
    let change = refused.as_ref().map(|refused| &refused.change);
    // About something that is no longer there to say it beside.
    let astray = is_archived
        || change
            .and_then(Change::column)
            .is_some_and(|id| !board.columns.iter().any(|column| column.id == id));
    let post = |content: Html, is_this: &dyn Fn(&Change) -> bool| {
        let error = message.filter(|_| !astray && change.is_some_and(is_this));
        let to = Form {
            to: &here,
            csrf: &cx.session.csrf,
            error,
        };
        form(&to, content)
    };
    let name_label = lang.pick("Name", "Nome");
    let title = lang.pick("Board settings", "Configurações do board");
    let content = html! {
        (page_header_with(lang, title, false, html! {
            a.action href={ (cx.path("board")) "?board=" (board.id) } { (lang.pick("Back to the board", "Voltar ao board")) }
        }))
        @if active.len() > 1 || is_archived {
            nav.tabs aria-label=(lang.pick("Boards", "Boards")) {
                @for other in &active {
                    a href=(path(cx, &other.id))
                      aria-current=[(other.id == board.id).then_some("page")] { (other.name) }
                }
            }
        }
        @if let Some(message) = message.filter(|_| astray) { (refusal(message)) }
        @if is_archived {
            (panel(
                &board.name,
                Some(lang.pick(
                    "This board is archived. Restore it to change it or to put its cards back to work.",
                    "Este board está arquivado. Restaure-o para fazer mudanças ou para voltar a trabalhar nos cards.",
                )),
                post(restore(lang, &board), &|_| false),
            ))
        } @else {
            (panel(lang.pick("Name of the board", "Nome do board"), None, post(
                html! {
                    @let typed = match change { Some(Change::RenameBoard { name }) => name, _ => &board.name };
                    div.row {
                        (name_input(Some(name_label), typed, NAME_MAX))
                        (submit("rename_board", lang.pick("Rename", "Renomear"), false))
                    }
                },
                &|change| matches!(change, Change::RenameBoard { .. }),
            )))
            (panel(
                lang.pick("Columns", "Colunas"),
                Some(lang.pick(
                    "In the order of the board. The kind says what being in the column means for a card.",
                    "Na ordem do board. O tipo diz o que estar na coluna significa para um card.",
                )),
                html! {
                    ul.items {
                        @for (at, column) in board.columns.iter().enumerate() {
                            li {
                                (post(
                                    column_row(lang, &board.columns, at, change, after),
                                    &|change| change.column() == Some(&column.id),
                                ))
                            }
                        }
                    }
                },
            ))
            (panel(
                lang.pick("New column", "Nova coluna"),
                Some(lang.pick(
                    "It goes after the last one of its kind, and can be moved from there.",
                    "Ela entra depois da última do mesmo tipo, e dá para mudar de lugar depois.",
                )),
                post(new_column(lang, change), &|change| matches!(change, Change::CreateColumn { .. })),
            ))
            (panel(
                lang.pick("Archive this board", "Arquivar este board"),
                Some(lang.pick(
                    "It leaves the list of boards, and agents are not handed its cards. Nothing is deleted, and it can be restored.",
                    "Ele sai da lista de boards, e os cards deixam de ser entregues a agentes. Nada é excluído, e dá para restaurar.",
                )),
                post(submit("archive", lang.pick("Archive", "Arquivar"), false), &|change| matches!(change, Change::Archive)),
            ))
        }
        (panel(
            lang.pick("New board", "Novo board"),
            Some(lang.pick(
                "It starts with a column of each kind.",
                "Ele começa com uma coluna de cada tipo.",
            )),
            html! {
                // Its refusal has a place on an archived board's page too.
                @let mine = matches!(change, Some(Change::CreateBoard { .. }));
                @let to = Form { to: &here, csrf: &cx.session.csrf, error: message.filter(|_| mine && !astray) };
                (form(&to, html! {
                    @let typed = match change { Some(Change::CreateBoard { name }) => name.as_str(), _ => "" };
                    div.row {
                        (name_input(Some(name_label), typed, NAME_MAX))
                        (submit("create_board", lang.pick("Create board", "Criar board"), false))
                    }
                }))
            },
        ))
        @if archived.iter().any(|other| other.id != board.id) {
            (panel(lang.pick("Archived boards", "Boards arquivados"), None, html! {
                ul.items {
                    @for other in archived.iter().filter(|other| other.id != board.id) {
                        li {
                            (post(html! {
                                div.row {
                                    a href={ (cx.path("board")) "?board=" (other.id) } { (other.name) }
                                    (restore(lang, other))
                                }
                            }, &|_| false))
                        }
                    }
                }
            }))
        }
    };
    Ok(cx.page(&format!("{title}: {}", board.name), Nav::Board, content))
}

fn restore(lang: Language, board: &Board) -> Html {
    html! {
        input type="hidden" name="board" value=(board.id);
        (submit("restore", lang.pick("Restore", "Restaurar"), false))
    }
}

fn column_row(
    lang: Language,
    columns: &[Column],
    at: usize,
    change: Option<&Change>,
    after: &After,
) -> Html {
    let column = &columns[at];
    let name = &column.name;
    let typed = match change {
        Some(Change::RenameColumn { column: id, name }) if *id == column.id => name,
        _ => name,
    };
    let is = |changed: &Option<String>| changed.as_ref() == Some(&column.id);
    let (first, last) = (at == 0, at + 1 == columns.len());
    let label = match lang {
        Language::English => format!("Name of the column {name}"),
        Language::Portuguese => format!("Nome da coluna {name}"),
    };
    let (up, down) = match lang {
        Language::English => (format!("Move {name} up"), format!("Move {name} down")),
        Language::Portuguese => (format!("Subir {name}"), format!("Descer {name}")),
    };
    let delete = match lang {
        Language::English => format!("Delete the column {name}"),
        Language::Portuguese => format!("Excluir a coluna {name}"),
    };
    html! {
        input type="hidden" name="column" value=(column.id);
        div.row {
            (name_input_with(Some(&label), typed, NAME_MAX, is(&after.named)))
            (submit("rename_column", lang.pick("Rename", "Renomear"), false))
            div.row.end {
                (tag(kind_words(lang, column.kind)))
                // At an end, the arrow that got it there is off, and the other one takes the focus.
                (move_button(&Move {
                    action: "column_earlier",
                    arrow: "↑",
                    label: &up,
                    possible: !first,
                    focus: is(&after.earlier) || (is(&after.later) && last),
                }))
                (move_button(&Move {
                    action: "column_later",
                    arrow: "↓",
                    label: &down,
                    possible: !last,
                    focus: is(&after.later) || (is(&after.earlier) && first),
                }))
                button.quiet name="action" value="delete_column" formnovalidate aria-label=(delete) {
                    (lang.pick("Delete", "Excluir"))
                }
            }
        }
    }
}

fn new_column(lang: Language, change: Option<&Change>) -> Html {
    let (typed, chosen) = match change {
        Some(Change::CreateColumn { name, kind }) => (name.as_str(), kind.as_str()),
        _ => ("", Kind::Doing.as_str()),
    };
    html! {
        (field(lang.pick("Name", "Nome"), None, name_input(None, typed, NAME_MAX)))
        (field(
            lang.pick("Kind", "Tipo"),
            Some(lang.pick("It never changes.", "Não muda depois.")),
            select("kind", chosen, &[
                (Kind::Todo.as_str(), lang.pick("To do: waiting to be taken", "A fazer: espera alguém começar")),
                (Kind::Doing.as_str(), lang.pick("In progress: work has started", "Em andamento: o trabalho começou")),
                (Kind::Done.as_str(), lang.pick("Done: finished, and blocks nothing", "Concluído: terminou e não bloqueia nada")),
            ]),
        ))
        (submit("create_column", lang.pick("Create column", "Criar coluna"), false))
    }
}
