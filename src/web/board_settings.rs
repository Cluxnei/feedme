//! A board's settings, for admins: its name, its columns, its project, archiving it, and the other boards of
//! that. Every change is a plain form posted to this same page, which shows a refusal beside what it is about.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::{CsrfForm, Cx, WebResult, board::board_path, projects};
use crate::page::PageRequest;
use crate::service::board::boards::{
    self, Board, Column, ColumnPatch, NAME_MAX, NewBoard, NewColumn, Refusal, Which,
};
use crate::service::board::{Kind, Place};
use crate::texts::{say, say_html};
use crate::ui::form::{
    Form, Move, Refused, beside, checked, danger, field, focused_note, form, move_button,
    name_input, name_input_with, panel, refusal, select, submit, submit_one,
};
use crate::ui::listed;
use crate::ui::shell::{Nav, page_header_with};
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
    /// To another project, by its id, where it is called `name`.
    MoveBoard {
        project: String,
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

struct Rejected {
    /// What it is about, if that is a field of the form.
    field: Option<&'static str>,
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
    /// The board was just created or renamed.
    #[serde(default)]
    renamed: bool,
    /// The board was just archived, or restored.
    #[serde(default)]
    moved: bool,
    /// The board was just moved to another project.
    #[serde(default)]
    sent: bool,
}

/// Where the focus goes on the next page: `After`.
const RENAMED: &str = "?renamed=true";
const MOVED: &str = "?moved=true";
const SENT: &str = "?sent=true";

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
                    next.1 = RENAMED.into();
                }
                Change::Archive => {
                    boards::set_archived(app, &actor, &slug, &board, true)?;
                    next.1 = MOVED.into();
                }
                Change::Restore { board } => {
                    next.0 = boards::set_archived(app, &actor, &slug, &board, false)?.id;
                    next.1 = MOVED.into();
                }
                Change::CreateBoard { name } => {
                    // Beside this one.
                    let project = boards::get(app, &actor, &slug, Some(&board))?.project.id;
                    let new = NewBoard {
                        name,
                        project: Some(project),
                    };
                    next.0 = boards::create(app, &actor, &slug, new)?.id;
                    next.1 = RENAMED.into();
                }
                Change::MoveBoard { project, name } => {
                    boards::move_to(app, &actor, &slug, &board, &project, Some(&name))?;
                    next.1 = SENT.into();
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
    let Some((message, field)) = explain(cx.lang, &error) else {
        return Err(error.into());
    };
    let status = StatusCode::from_u16(error.status()).unwrap_or(StatusCode::CONFLICT);
    let refused = Rejected {
        change,
        message,
        field,
    };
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
/// about the form: that has a page of its own. With the field that it is about, if any.
fn explain(lang: Language, error: &Error) -> Option<(String, Option<&'static str>)> {
    let refusal = match error {
        Error::Board(refusal) => refusal,
        Error::Project(refusal) => return Some(projects::why(lang, refusal)),
        Error::Invalid { field: "name", .. } => {
            let words = say!(lang, settings::write_name, max = NAME_MAX);
            return Some((words, Some("name")));
        }
        Error::NotFound("column") => {
            let gone = say!(lang, settings::someone_deleted_this_column_in);
            return Some((gone.into(), None));
        }
        _ => return None,
    };
    let words = match refusal {
        Refusal::BoardNameTaken => say!(lang, settings::there_board_with_this_name).into(),
        Refusal::ColumnNameTaken => say!(lang, settings::this_board_has_column_with).into(),
        Refusal::ColumnHasCards { cards, archived } => {
            let mut what = Vec::new();
            if *cards > 0 {
                what.push(say!(lang, settings::cards, count = cards));
            }
            if *archived > 0 {
                what.push(say!(lang, settings::archived_cards, count = archived));
            }
            let what = listed(lang, &what);
            say!(lang, settings::column_has_cards, cards = what)
        }
        Refusal::LastOfKind(kind) => {
            let kind = kind_words(lang, *kind);
            say!(lang, settings::last_of_kind, kind = kind)
        }
        Refusal::OnlyBoard => say!(lang, settings::this_only_board_create_another).into(),
        Refusal::CardsClaimed(keys) => {
            let keys = keys.join(", ");
            say!(lang, settings::agents_working, cards = keys)
        }
        Refusal::BoardArchived => say!(lang, settings::someone_archived_this_board_in).into(),
    };
    let taken = matches!(refusal, Refusal::BoardNameTaken | Refusal::ColumnNameTaken);
    Some((words, taken.then_some("name")))
}

fn kind_words(lang: Language, kind: Kind) -> &'static str {
    match kind {
        Kind::Todo => say!(lang, settings::kind_to_do),
        Kind::Doing => say!(lang, settings::kind_in_progress),
        Kind::Done => say!(lang, settings::kind_done),
    }
}

async fn page(
    app: &App,
    cx: &Cx,
    board: String,
    after: &After,
    refused: Option<Rejected>,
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
            let board = boards::get(app, &actor, &slug, Some(&board))?;
            // Those of the same project.
            let list = |archived| {
                let which = Which {
                    project: Some(board.project.id.clone()),
                    archived,
                };
                boards::list(app, &actor, &slug, which, &all)
            };
            let (active, archived) = (list(false)?.items, list(true)?.items);
            Ok((board, active, archived))
        })
        .await?;
    let lang = cx.lang;
    let here = path(cx, &board.id);
    let is_archived = board.archived_at.is_some();
    let said = refused.as_ref().map(|refused| Refused {
        message: &refused.message,
        field: refused.field,
    });
    let change = refused.as_ref().map(|refused| &refused.change);
    // About something that is no longer there to say it beside.
    let astray = is_archived
        || change
            .and_then(Change::column)
            .is_some_and(|id| !board.columns.iter().any(|column| column.id == id));
    // The refusal is for one form of the page, and in it for the field that it is about.
    let post = |content: &dyn Fn(Option<Refused>) -> Html, is_this: &dyn Fn(&Change) -> bool| {
        let error = said.filter(|_| !astray && change.is_some_and(is_this));
        let to = Form {
            to: &here,
            csrf: &cx.session.csrf,
            error,
        };
        form(&to, content(error))
    };
    let name_label = say!(lang, settings::name);
    let board_name = html! { strong { (board.name) } };
    let title = say!(lang, settings::board_settings);
    let project = &board.project;
    let others = projects::others(cx, project);
    let content = html! {
        (page_header_with(lang, title, false, html! {
            a.action href=(board_path(cx, project, &board.id)) { (say!(lang, settings::back_to_board)) }
        }))
        @if active.len() > 1 || is_archived {
            nav.tabs aria-label=(say!(lang, settings::boards)) {
                @for other in &active {
                    a href=(path(cx, &other.id))
                      aria-current=[(other.id == board.id).then_some("page")] { (other.name) }
                }
            }
        }
        @if let Some(refused) = said.filter(|_| astray) { (refusal(refused.message)) }
        @if after.moved && !is_archived {
            (focused_note(say_html!(lang, settings::was_restored, name = board_name)))
        }
        @if after.sent && !is_archived {
            @let project = html! { strong { (project.name) } };
            (focused_note(say_html!(lang, settings::was_moved, name = board_name, project = project)))
        }
        @if project.archived {
            (panel(&board.name, None, html! {
                p {
                    (say!(lang, settings::project_archived, project = project.name)) " "
                    a href=(projects::path(cx)) { (say!(lang, settings::to_the_projects)) }
                }
            }))
        } @else if is_archived {
            (panel(
                &board.name,
                Some(say!(lang, settings::this_board_archived_restore_to)),
                html! {
                    @if after.moved { (focused_note(say_html!(lang, settings::was_archived, name = board_name))) }
                    (post(&|_| restore(lang, &board), &|_| false))
                },
            ))
        } @else {
            (panel(say!(lang, settings::name_board), None, post(
                &|refused| html! {
                    @let typed = match change { Some(Change::RenameBoard { name }) => name, _ => &board.name };
                    div.row {
                        (name_input_with(Some(name_label), typed, NAME_MAX, refused, after.renamed))
                        (submit_one("rename_board", say!(lang, settings::rename), say!(lang, settings::rename_this_board)))
                    }
                    (beside(refused, "name"))
                },
                &|change| matches!(change, Change::RenameBoard { .. }),
            )))
            (panel(
                say!(lang, settings::columns),
                Some(say!(lang, settings::in_order_board_kind_says)),
                html! {
                    ul.items.states {
                        @for (at, column) in board.columns.iter().enumerate() {
                            li class=(column.kind.as_str()) {
                                (post(
                                    &|refused| column_row(lang, &board.columns, at, change, refused, after),
                                    &|change| change.column() == Some(&column.id),
                                ))
                            }
                        }
                    }
                },
            ))
            (panel(
                say!(lang, settings::new_column),
                Some(say!(lang, settings::goes_after_last_one_kind)),
                post(&|refused| new_column(lang, change, refused), &|change| matches!(change, Change::CreateColumn { .. })),
            ))
            @if !others.is_empty() {
                (panel(
                    say!(lang, settings::move_board),
                    Some(say!(lang, settings::cards_go_with_it)),
                    post(&|refused| move_board(lang, &board, &others, change, refused), &|change| matches!(change, Change::MoveBoard { .. })),
                ))
            }
            (panel(
                say!(lang, settings::archive_this_board),
                Some(say!(lang, settings::leaves_list_boards_and_agents)),
                post(&|_| danger("archive", say!(lang, settings::archive), false), &|change| matches!(change, Change::Archive)),
            ))
        }
        @if !project.archived { (panel(
            say!(lang, settings::new_board),
            Some(say!(lang, settings::starts_with_column_each_kind)),
            html! {
                // Its refusal has a place on an archived board's page too.
                @let mine = matches!(change, Some(Change::CreateBoard { .. }));
                @let refused = said.filter(|_| mine && !astray);
                @let to = Form { to: &here, csrf: &cx.session.csrf, error: refused };
                (form(&to, html! {
                    @let typed = match change { Some(Change::CreateBoard { name }) => name.as_str(), _ => "" };
                    div.row {
                        (name_input(Some(name_label), typed, NAME_MAX, refused))
                        (submit("create_board", say!(lang, settings::create_board), true))
                    }
                    (beside(refused, "name"))
                }))
            },
        )) }
        @if !project.archived && archived.iter().any(|other| other.id != board.id) {
            (panel(say!(lang, settings::archived_boards), None, html! {
                ul.items {
                    @for other in archived.iter().filter(|other| other.id != board.id) {
                        li {
                            (post(&|_| html! {
                                div.row {
                                    a href=(board_path(cx, project, &other.id)) { (other.name) }
                                    (restore(lang, other))
                                }
                            }, &|_| false))
                        }
                    }
                }
            }))
        }
    };
    let title = format!("{title}: {}", board.name);
    Ok(cx.page_in(project, &title, Nav::Board, content))
}

/// Every project begins with a board of the same name, so the form also takes what it is to be called there.
fn move_board(
    lang: Language,
    board: &Board,
    others: &[(&str, &str)],
    change: Option<&Change>,
    refused: Option<Refused>,
) -> Html {
    let (chosen, typed) = match change {
        Some(Change::MoveBoard { project, name }) => (project.as_str(), name.as_str()),
        _ => ("", board.name.as_str()),
    };
    html! {
        (checked(refused, "project", field(say!(lang, settings::project), None, select("project", chosen, others))))
        (checked(refused, "name", field(
            say!(lang, settings::name_there),
            Some(say!(lang, settings::another_if_taken)),
            name_input(None, typed, NAME_MAX, refused),
        )))
        (submit("move_board", say!(lang, settings::move_it), false))
    }
}

fn restore(lang: Language, board: &Board) -> Html {
    html! {
        input type="hidden" name="board" value=(board.id);
        (submit_one("restore", say!(lang, settings::restore), &say!(lang, settings::restore_board, name = board.name)))
    }
}

fn column_row(
    lang: Language,
    columns: &[Column],
    at: usize,
    change: Option<&Change>,
    refused: Option<Refused>,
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
    let label = say!(lang, settings::name_of_column, name = name);
    let (up, down) = (
        say!(lang, settings::move_column_up, name = name),
        say!(lang, settings::move_column_down, name = name),
    );
    let delete = say!(lang, settings::delete_column_name, name = name);
    html! {
        input type="hidden" name="column" value=(column.id);
        div.row {
            span.state { (kind_words(lang, column.kind)) }
            (name_input_with(Some(&label), typed, NAME_MAX, refused, is(&after.named)))
            (submit_one("rename_column", say!(lang, settings::rename), &say!(lang, settings::rename_column, name = name)))
            div.row.end {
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
                button.quiet.danger name="action" value="delete_column" formnovalidate aria-label=(delete) {
                    (say!(lang, settings::delete))
                }
            }
        }
        (beside(refused, "name"))
    }
}

fn new_column(lang: Language, change: Option<&Change>, refused: Option<Refused>) -> Html {
    let (typed, chosen) = match change {
        Some(Change::CreateColumn { name, kind }) => (name.as_str(), kind.as_str()),
        _ => ("", Kind::Doing.as_str()),
    };
    html! {
        (checked(refused, "name", field(say!(lang, settings::name), None, name_input(None, typed, NAME_MAX, refused))))
        (field(
            say!(lang, settings::kind),
            Some(say!(lang, settings::never_changes)),
            select("kind", chosen, &[
                (Kind::Todo.as_str(), say!(lang, settings::explain_to_do)),
                (Kind::Doing.as_str(), say!(lang, settings::explain_in_progress)),
                (Kind::Done.as_str(), say!(lang, settings::explain_done)),
            ]),
        ))
        (submit("create_column", say!(lang, settings::create_column), true))
    }
}
