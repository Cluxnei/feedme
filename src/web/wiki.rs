//! The wiki's pages, all read-only: the tree beside a page, its versions, and the loose pages.
//!
//! Addresses shown to people use slugs. Live regions and links from events use ids, which stay.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::{author, back_to_latest};
use super::{Cx, View as Shown, WebResult, activity, board, files};
use crate::http::segment;
use crate::page::{Page, PageRequest};
use crate::service::Actor;
use crate::service::attachments;
use crate::service::board::cards::Link;
use crate::service::board::mentions;
use crate::service::events::Event;
use crate::service::projects::ProjectRef;
use crate::service::wiki::text::{Heading, outline, slugify};
use crate::service::wiki::{
    self, Content, Filter, PageInfo, PageRef, PageView, Place, TreeNode, VersionInfo, View,
};
use crate::texts::{say, say_html};
use crate::ui::brand::{self, symbol};
use crate::ui::connect::which_project;
use crate::ui::files::file_size;
use crate::ui::markdown::{CitedCard, FileLink, PageLink, markdown_of_workspace};
use crate::ui::shell::{Nav, following, page_header};
use crate::ui::tree::{Node, tree};
use crate::ui::wiki::{
    PageItem, VersionItem, breadcrumb, byline, contents, page_list, version_list,
};
use crate::ui::{diff, empty_state, label, live_region};
use crate::{App, Error, Language, Result};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/wiki", get(home))
        .route("/w/{ws}/wiki/recent", get(home_recent))
        .route("/w/{ws}/wiki/changes", get(changes))
        .route("/w/{ws}/wiki/tree", get(side_tree))
        .route("/w/{ws}/p/{project}/wiki", get(home))
        .route("/w/{ws}/p/{project}/wiki/recent", get(home_recent))
        .route("/w/{ws}/p/{project}/wiki/changes", get(changes))
        .route("/w/{ws}/p/{project}/wiki/tree", get(side_tree))
        .route("/w/{ws}/pages", get(loose))
        .route("/w/{ws}/p/{project}/pages", get(loose))
        .route("/w/{ws}/pages/{page}", get(show))
        .route("/w/{ws}/pages/{page}/content", get(show_content))
        .route("/w/{ws}/pages/{page}/cards", get(show_cards))
        .route("/w/{ws}/pages/{page}/versions", get(versions))
        .route("/w/{ws}/pages/{page}/versions/list", get(versions_list))
        .route("/w/{ws}/pages/{page}/versions/{version}", get(version))
        .route("/w/{ws}/pages/{page}/diff", get(compare))
}

/// The address of a page, by its slug, a former slug or its id.
pub(super) fn page_url(ws: &str, page: &str) -> String {
    format!("/w/{ws}/pages/{}", segment(page))
}

/// Runs a service call as the person looking.
async fn call<T: Send + 'static>(
    app: &App,
    cx: &Cx,
    f: impl FnOnce(&App, &Actor, &str) -> Result<T> + Send + 'static,
) -> WebResult<T> {
    let (actor, slug) = (cx.session.actor.clone(), cx.slug().to_owned());
    Ok(app.call(move |app| f(app, &actor, &slug)).await?)
}

// ---- The frame: the tree beside the content ----

/// What the tree marks as open.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Here<'a> {
    /// The wiki without a page in its tree, which shows what changed.
    Home,
    Changes,
    Loose,
    Page(&'a str),
}

#[derive(Deserialize)]
struct Current {
    current: Option<String>,
}

fn nodes<'a>(
    nodes: &'a [TreeNode],
    hrefs: &mut impl Iterator<Item = &'a str>,
    here: Here,
) -> Vec<Node<'a>> {
    nodes
        .iter()
        .map(|node| Node {
            id: &node.id,
            title: &node.title,
            href: hrefs.next().unwrap_or_default(),
            current: here == Here::Page(&node.id),
            children: self::nodes(&node.children, hrefs, here),
        })
        .collect()
}

fn hrefs(ws: &str, nodes: &[TreeNode], into: &mut Vec<String>) {
    for node in nodes {
        into.push(page_url(ws, &node.slug));
        hrefs(ws, &node.children, into);
    }
}

fn render_tree(cx: &Cx, pages: &[TreeNode], here: Here) -> Html {
    let mut addresses = Vec::new();
    hrefs(cx.slug(), pages, &mut addresses);
    let nodes = nodes(pages, &mut addresses.iter().map(String::as_str), here);
    html! {
        @if nodes.is_empty() { p.muted { (say!(cx.lang, wiki::no_pages_in_tree)) } } @else { (tree(cx.lang, &nodes)) }
    }
}

async fn side_tree(
    State(app): State<App>,
    cx: Cx,
    Query(Current { current }): Query<Current>,
) -> WebResult<Response> {
    let mut project = cx.asked_or_first().clone();
    // A page may be moved to another project while it is read.
    if let Some(id) = current.clone().filter(|_| cx.has_several()) {
        let page = id.clone();
        let now = call(&app, &cx, move |app, actor, ws| {
            match wiki::project_of(app, actor, ws, &page) {
                Err(Error::NotFound(_)) => Ok(None),
                found => found.map(Some),
            }
        })
        .await?;
        match now {
            Some(now) if cx.asked().is_some_and(|asked| asked.id != now.id) => {
                // The script loads the page again for a redirect, and the bar says where it is now.
                return Ok(Redirect::temporary(&page_url(cx.slug(), &id)).into_response());
            }
            Some(now) => project = now,
            None => {}
        }
    }
    let pages = load_tree(&app, &cx, &project).await?;
    let here = current.as_deref().map_or(Here::Home, Here::Page);
    Ok(render_tree(&cx, &pages, here).into_response())
}

async fn load_tree(app: &App, cx: &Cx, project: &ProjectRef) -> WebResult<Vec<TreeNode>> {
    let project = project.id.clone();
    call(app, cx, move |app, actor, ws| {
        wiki::tree_of(app, actor, ws, Some(&project))
    })
    .await
}

fn recent_changes(lang: Language) -> &'static str {
    say!(lang, wiki::recent_changes)
}

/// The pages outside the tree.
fn loose_pages(lang: Language) -> &'static str {
    say!(lang, wiki::loose_pages)
}

/// A page of the wiki: `content` with the tree beside it. On a narrow screen the tree opens over
/// the content, except at the wiki's home, where it comes first.
async fn frame(
    app: &App,
    cx: &Cx,
    project: &ProjectRef,
    title: &str,
    here: Here<'_>,
    content: Html,
) -> WebResult<Html> {
    let lang = cx.lang;
    let pages = load_tree(app, cx, project).await?;
    let query = match here {
        Here::Page(id) => format!("?current={id}"),
        _ => String::new(),
    };
    let current = |place| (here == place).then_some("page");
    let content = html! {
        // Above the tree too, which comes before the content on a narrow screen.
        @if here == Here::Home { (page_header(lang, title, true)) }
        div class={ "wiki" @if here == Here::Home { " home" } } {
            @if here != Here::Home {
                button.wiki-open type="button" popovertarget="wiki-side" { (say!(lang, wiki::pages)) }
            }
            div.wiki-side #wiki-side popover {
                (cx.live_in(
                    project,
                    &format!("wiki/tree{query}"),
                    &["page"],
                    render_tree(cx, &pages, here),
                ))
                ul.wiki-places {
                    li { a href=(cx.place(project, "wiki/changes")) aria-current=[current(Here::Changes).or(current(Here::Home))] { (recent_changes(lang)) } }
                    li { a href=(cx.place(project, "pages")) aria-current=[current(Here::Loose)] { (loose_pages(lang)) } }
                }
            }
            div.wiki-main id=(CONTENT) { (content) }
        }
    };
    let view = Shown {
        skip: CONTENT,
        project: Some(project),
        ..Shown::new(title, Nav::Wiki)
    };
    Ok(cx.show(&view, content))
}

/// The id of what is beside the tree. No heading of a text has a colon in its own.
const CONTENT: &str = "wiki:content";

/// Where a page is, above it, and whether it follows events.
fn path_row(lang: Language, path: Html, live: bool) -> Html {
    html! { div.page-header { (path) @if live { (following(lang)) } } }
}

// ---- Lists ----

fn render_list(cx: &Cx, pages: &[PageInfo]) -> Html {
    let addresses: Vec<String> = pages
        .iter()
        .map(|page| page_url(cx.slug(), &page.slug))
        .collect();
    let items: Vec<PageItem> = pages
        .iter()
        .zip(&addresses)
        .map(|(page, href)| PageItem {
            id: &page.id,
            title: &page.title,
            href,
            labels: &page.labels,
            by: author(cx.slug(), &page.updated_by),
            at: page.updated_at,
        })
        .collect();
    page_list(cx.lang, &items)
}

/// Of a new project, or of a workspace.
fn empty_wiki(lang: Language, project: &ProjectRef) -> Html {
    let text = html! {
        (say!(lang, wiki::pages_that_agents_write_appear))
        @if let Some(slug) = project.told() { " " (which_project(lang, slug)) }
    };
    html! {
        div.sheet.blank {
            (symbol(brand::State::Hungry))
            (empty_state(say!(lang, wiki::wiki_still_empty), text))
        }
    }
}

/// Over the pages of a project that is archived, which are archived with it.
fn archived_project(lang: Language, project: &ProjectRef) -> Html {
    html! {
        @if project.archived { p.notice { (say!(lang, wiki::project_archived_pages_stay)) } }
    }
}

async fn load_recent(app: &App, cx: &Cx, project: &ProjectRef) -> WebResult<Html> {
    let filter = pages_of(project, None);
    let recent = call(app, cx, move |app, actor, ws| {
        let request = PageRequest {
            limit: Some(20),
            cursor: None,
        };
        wiki::list(app, actor, ws, &filter, &request)
    })
    .await?;
    let lang = cx.lang;
    Ok(html! {
        (archived_project(lang, project))
        @if !recent.items.is_empty() {
            h2.wiki-heading { (recent_changes(lang)) } (render_list(cx, &recent.items))
        } @else if !project.archived {
            (empty_wiki(lang, project))
        }
    })
}

/// What a list of a project's pages shows. Of one that is archived, its pages, which are archived too.
fn pages_of(project: &ProjectRef, place: Option<Place>) -> Filter {
    Filter {
        project: Some(project.id.clone()),
        place,
        archived: project.archived,
        ..Filter::default()
    }
}

/// The first page of the tree. Without one, what changed.
async fn home(State(app): State<App>, cx: Cx) -> WebResult<Response> {
    let project = cx.asked_or_first();
    if !cx.is_at(project) {
        return Ok(cx.to_place(project, "wiki"));
    }
    if let Some(first) = load_tree(&app, &cx, project).await?.first() {
        // Not a permanent redirect: another page may come before it.
        let to = Redirect::temporary(&page_url(cx.slug(), &first.slug));
        return Ok(cx.answer_in(&app, project, to));
    }
    let recent = load_recent(&app, &cx, project).await?;
    let content = cx.live_in(project, "wiki/recent", &["page"], recent);
    let title = say!(cx.lang, shell::wiki);
    let page = frame(&app, &cx, project, title, Here::Home, content).await?;
    Ok(cx.answer_in(&app, project, page))
}

async fn home_recent(State(app): State<App>, cx: Cx) -> WebResult<Html> {
    load_recent(&app, &cx, cx.asked_or_first()).await
}

#[derive(Deserialize)]
struct Fragment {
    /// Only the list, for the live region.
    #[serde(default)]
    list: bool,
}

async fn changes(
    State(app): State<App>,
    cx: Cx,
    Query(request): Query<PageRequest>,
    Query(Fragment { list }): Query<Fragment>,
) -> WebResult<Response> {
    let empty = empty_wiki(cx.lang, cx.asked_or_first());
    listed(&app, &cx, Here::Changes, request, list, empty).await
}

async fn loose(
    State(app): State<App>,
    cx: Cx,
    Query(request): Query<PageRequest>,
    Query(Fragment { list }): Query<Fragment>,
) -> WebResult<Response> {
    let empty = html! {
        div.sheet {
            (empty_state(
                say!(cx.lang, wiki::no_loose_pages),
                html! {
                    (say!(cx.lang, wiki::reports_and_notes_that_not))
                },
            ))
        }
    };
    listed(&app, &cx, Here::Loose, request, list, empty).await
}

/// The loose pages or, for the recent changes, every page: the last one changed first.
async fn listed(
    app: &App,
    cx: &Cx,
    here: Here<'_>,
    request: PageRequest,
    list: bool,
    empty: Html,
) -> WebResult<Response> {
    let lang = cx.lang;
    let project = cx.asked_or_first();
    let (title, rest, place) = match here {
        Here::Loose => (loose_pages(lang), "pages", Some(Place::Loose)),
        _ => (recent_changes(lang), "wiki/changes", None),
    };
    let base = cx.place(project, rest);
    let newest = request.cursor.is_none();
    // The list alone, and an older part of it, are answered where they are asked for: a page from before there were
    // several projects does.
    if !list && newest && !cx.is_at(project) {
        return Ok(cx.to_place(project, rest));
    }
    let filter = pages_of(project, place);
    let pages = call(app, cx, move |app, actor, ws| {
        wiki::list(app, actor, ws, &filter, &request)
    })
    .await?;
    let content = html! {
        (archived_project(lang, project))
        @if !pages.items.is_empty() {
            (render_list(cx, &pages.items))
            (older(lang, &base, &pages))
        } @else if !project.archived {
            (empty)
        }
    };
    if list {
        return Ok(content.into_response());
    }
    let content = html! {
        (page_header(lang, title, newest))
        @if newest {
            (cx.live_in(project, &format!("{rest}?list=true"), &["page"], content))
        } @else {
            (content)
            p.older { a href=(base) { (back_to_latest(lang)) } }
        }
    };
    let page = frame(app, cx, project, title, here, content).await?;
    Ok(cx.answer_in(app, project, page))
}

fn older<T>(lang: Language, base: &str, page: &Page<T>) -> Html {
    html! {
        @if let Some(cursor) = &page.next_cursor {
            p.older { a href={ (base) "?cursor=" (cursor) } { (activity::older(lang)) } }
        }
    }
}

// ---- A page ----

/// How many of the cards that its text mentions a page shows after it.
const MENTIONS: usize = 50;

/// Page and what is shown around it.
struct Loaded {
    page: PageView,
    ancestors: Vec<PageRef>,
    backlinks: Page<PageRef>,
    body: Html,
    headings: Vec<Heading>,
}

/// A text of the workspace as HTML, with its links to pages and cards and its images. Cards and comments use it too.
/// `ids` goes before the addresses in it, where the page shows other texts.
pub(super) fn render_body(
    lang: Language,
    app: &App,
    actor: &Actor,
    ws: &str,
    ids: &str,
    body: &str,
) -> Result<Html> {
    let pages = wiki::linked_pages(app, actor, ws, body)?;
    let mentioned = attachments::mentioned(app, actor, ws, body)?;
    let page = |name: &str| {
        pages.get(&slugify(name)).map(|page| PageLink {
            href: page_url(ws, &page.slug),
            title: page.title.clone(),
        })
    };
    let cited = mentions::cited_cards(app, actor, ws, body)?;
    let card = |key: &str| {
        cited.get(key).map(|card| {
            let named = format!("{key} {}", card.title);
            let label = if card.archived {
                say!(
                    lang,
                    common::cited_card_archived,
                    card = named,
                    column = card.column
                )
            } else {
                format!("{named} — {}", card.column)
            };
            CitedCard {
                href: board::card_path(ws, key),
                label,
                done: card.done,
            }
        })
    };
    let base = files::files_url(ws);
    let file = |id: &str| {
        mentioned.get(id).map(|file| FileLink {
            href: files::file_href(ws, file),
            name: file.name.clone(),
            size: file_size(lang, file.size),
            image: file
                .width
                .zip(file.height)
                .filter(|_| file.withheld.is_none()),
        })
    };
    Ok(markdown_of_workspace(
        lang, body, ids, page, card, &base, file,
    ))
}

async fn load(app: &App, cx: &Cx, page: String) -> WebResult<Loaded> {
    let lang = cx.lang;
    call(app, cx, move |app, actor, ws| {
        let page = wiki::get(app, actor, ws, &page, View::Full)?;
        let id = &page.info.id;
        let request = PageRequest {
            limit: Some(100),
            cursor: None,
        };
        let (body, headings) = match &page.content {
            Content::Body(body) => (render_body(lang, app, actor, ws, "", body)?, outline(body)),
            _ => (html! {}, vec![]),
        };
        Ok(Loaded {
            ancestors: wiki::ancestors(app, actor, ws, id)?,
            backlinks: wiki::backlinks(app, actor, ws, id, &request)?,
            page,
            body,
            headings,
        })
    })
    .await
}

/// The way to a page: down the tree, or from the loose pages.
fn way(cx: &Cx, info: &PageInfo, ancestors: &[PageRef]) -> Html {
    let mut steps = match info.place {
        Place::Wiki => vec![(say!(cx.lang, shell::wiki), cx.place(&info.project, "wiki"))],
        Place::Loose => vec![(loose_pages(cx.lang), cx.place(&info.project, "pages"))],
    };
    for page in ancestors {
        steps.push((&page.title, page_url(cx.slug(), &page.slug)));
    }
    breadcrumb(cx.lang, &steps)
}

fn render_page(cx: &Cx, loaded: &Loaded) -> Html {
    let lang = cx.lang;
    let info = &loaded.page.info;
    let url = page_url(cx.slug(), &info.slug);
    let backlinks = &loaded.backlinks;
    let headings = loaded.headings.iter();
    let headings = headings.map(|one| (one.level, one.heading.as_str(), one.anchor.as_str()));
    // In the order of a narrow screen and of the keyboard. The stylesheet puts beside the text what is about it.
    html! {
        (path_row(lang, way(cx, info, &loaded.ancestors), true))
        h1.page-heading { (info.title) }
        section.page-meta aria-label=(say!(lang, wiki::about_this_page)) {
            @if info.version > 1 {
                (byline(lang, &author(cx.slug(), &info.updated_by), html! { (say!(lang, wiki::edited)) }, info.updated_at))
            }
            (byline(lang, &author(cx.slug(), &info.author), html! { (say!(lang, wiki::created)) }, info.created_at))
            a href={ (url) "/versions" } {
                (say!(lang, wiki::version_count, count = info.version))
            }
            @if !info.labels.is_empty() {
                div.labels { @for text in &info.labels { (label(text)) } }
            }
        }
        (contents(lang, headings))
        div.sheet.page-text {
            @if info.project.archived {
                p.notice { (say!(lang, wiki::project_archived_page_stays)) }
            } @else if info.archived_at.is_some() {
                p.notice {
                    (say!(lang, wiki::this_page_archived_out_tree))
                }
            }
            @if info.size == 0 { p.muted { (say!(lang, wiki::this_page_has_no_text)) } } @else { (loaded.body) }
            @if !loaded.page.attachments.is_empty() {
                h2.of-files { (say!(lang, wiki::files)) " " span.count { (loaded.page.attachments.len()) } }
                (files::render(lang, cx.slug(), &loaded.page.attachments))
            }
        }
        // Of its own, so that the work on the board does not swap the text under who reads it.
        (live_region(
            &format!("{}/cards", page_url(cx.slug(), &info.id)),
            &["card"],
            render_cards(cx, &loaded.page),
        ))
        @if !backlinks.items.is_empty() {
            section.sheet.around {
                h2 { (say!(lang, wiki::linked_from)) }
                ul.inline {
                    @for page in &backlinks.items {
                        li { a href=(page_url(cx.slug(), &page.slug)) { (page.title) } }
                    }
                    @if backlinks.next_cursor.is_some() { li.muted { (say!(lang, wiki::and_others)) } }
                }
            }
        }
    }
}

/// The cards that somebody linked to the page, then those that its text mentions.
fn render_cards(cx: &Cx, page: &PageView) -> Html {
    let lang = cx.lang;
    let mentions = &page.mentions[..page.mentions.len().min(MENTIONS)];
    let section = |class: &str, title: &str, cards: &[Link], more: bool| {
        html! {
            @if !cards.is_empty() {
                section class={ "sheet around" (class) } {
                    h2 { (title) }
                    (board::card_links(lang, cx.slug(), cards))
                    @if more { p.muted { (say!(lang, wiki::and_other_cards)) } }
                }
            }
        }
    };
    html! {
        (section(" linked", say!(lang, wiki::cards), &page.cards, false))
        (section("", say!(lang, wiki::mentioned_in_the_text), mentions, mentions.len() < page.mentions.len()))
    }
}

async fn show(
    State(app): State<App>,
    cx: Cx,
    Path((_, page)): Path<(String, String)>,
) -> WebResult<Response> {
    let loaded = load(&app, &cx, page.clone()).await?;
    let info = &loaded.page.info;
    if info.slug != page {
        // Its id, or a former slug. Not a permanent redirect: the page may take that slug back.
        return Ok(Redirect::temporary(&page_url(cx.slug(), &info.slug)).into_response());
    }
    let url = format!("{}/content", page_url(cx.slug(), &info.id));
    let content = html! {
        div.page {
            (cx.live(&url, &["page"], render_page(&cx, &loaded)))
            p.report { a href={ (cx.path("report")) "?page=" (info.slug) } { (say!(cx.lang, wiki::report_abuse)) } }
        }
    };
    let page = frame(
        &app,
        &cx,
        &info.project,
        &info.title,
        Here::Page(&info.id),
        content,
    )
    .await?;
    Ok(cx.answer_in(&app, &info.project, page))
}

async fn show_content(
    State(app): State<App>,
    cx: Cx,
    Path((_, page)): Path<(String, String)>,
) -> WebResult<Html> {
    Ok(render_page(&cx, &load(&app, &cx, page).await?))
}

async fn show_cards(
    State(app): State<App>,
    cx: Cx,
    Path((_, page)): Path<(String, String)>,
) -> WebResult<Html> {
    let page = call(&app, &cx, move |app, actor, ws| {
        wiki::get(app, actor, ws, &page, View::Outline)
    });
    Ok(render_cards(&cx, &page.await?))
}

// ---- Versions ----

/// What a version did, in its author's words if there are any.
pub(super) fn what(lang: Language, restored_from: Option<i64>, summary: Option<&str>) -> Html {
    html! {
        @if let Some(number) = restored_from { (say!(lang, wiki::restored_version, number = number)) }
        @if restored_from.is_some() && summary.is_some() { ": " }
        @if let Some(summary) = summary { (summary) }
    }
}

struct History {
    info: PageInfo,
    ancestors: Vec<PageRef>,
    versions: Page<VersionInfo>,
}

async fn load_versions(
    app: &App,
    cx: &Cx,
    page: String,
    request: PageRequest,
) -> WebResult<History> {
    call(app, cx, move |app, actor, ws| {
        let info = wiki::get(app, actor, ws, &page, View::Outline)?.info;
        Ok(History {
            ancestors: wiki::ancestors(app, actor, ws, &info.id)?,
            versions: wiki::versions(app, actor, ws, &info.id, &request)?,
            info,
        })
    })
    .await
}

fn render_versions(cx: &Cx, history: &History) -> Html {
    let url = page_url(cx.slug(), &history.info.slug);
    let current = history.info.version;
    let versions = &history.versions;
    let addresses: Vec<[String; 3]> = versions
        .items
        .iter()
        .map(|VersionInfo { version, .. }| {
            [
                format!("{url}/versions/{version}"),
                format!("{url}/diff?to={version}"),
                format!("{url}/diff?from={version}&to={current}"),
            ]
        })
        .collect();
    let items: Vec<VersionItem> = versions
        .items
        .iter()
        .zip(&addresses)
        .map(|(version, [href, diff, since])| VersionItem {
            number: version.version,
            href,
            current: version.version == current,
            diff: (version.version > 1).then_some(diff),
            since: (version.version != current).then_some(since),
            what: what(cx.lang, version.restored_from, version.summary.as_deref()),
            by: author(cx.slug(), &version.author),
            at: version.created_at,
        })
        .collect();
    html! {
        (version_list(cx.lang, &items))
        (older(cx.lang, &format!("{url}/versions"), versions))
    }
}

async fn versions(
    State(app): State<App>,
    cx: Cx,
    Path((_, page)): Path<(String, String)>,
    Query(request): Query<PageRequest>,
) -> WebResult<Response> {
    let lang = cx.lang;
    let newest = request.cursor.is_none();
    let history = load_versions(&app, &cx, page, request).await?;
    let info = &history.info;
    let mut ancestors = history.ancestors.clone();
    ancestors.push(info.into());
    let list = render_versions(&cx, &history);
    let content = html! {
        (path_row(lang, way(&cx, info, &ancestors), newest))
        h1.page-heading { (say!(lang, wiki::versions)) }
        @if newest {
            @let url = format!("{}/versions/list", page_url(cx.slug(), &info.id));
            (live_region(&url, &["page"], list))
        } @else {
            (list)
            p.older { a href={ (page_url(cx.slug(), &info.slug)) "/versions" } { (back_to_latest(lang)) } }
        }
    };
    let title = say!(lang, wiki::versions_of, title = info.title);
    let page = frame(
        &app,
        &cx,
        &info.project,
        &title,
        Here::Page(&info.id),
        content,
    )
    .await?;
    Ok(cx.answer_in(&app, &info.project, page))
}

async fn versions_list(
    State(app): State<App>,
    cx: Cx,
    Path((_, page)): Path<(String, String)>,
) -> WebResult<Html> {
    let history = load_versions(&app, &cx, page, PageRequest::default()).await?;
    Ok(render_versions(&cx, &history))
}

async fn version(
    State(app): State<App>,
    cx: Cx,
    Path((_, page, version)): Path<(String, String, String)>,
) -> WebResult<Response> {
    let lang = cx.lang;
    let number: i64 = version.parse().map_err(|_| Error::NotFound("version"))?;
    let (info, mut ancestors, version, body) = call(&app, &cx, move |app, actor, ws| {
        let info = wiki::get(app, actor, ws, &page, View::Outline)?.info;
        let ancestors = wiki::ancestors(app, actor, ws, &info.id)?;
        let version = wiki::version(app, actor, ws, &info.id, number)?;
        let body = render_body(lang, app, actor, ws, "", &version.body)?;
        Ok((info, ancestors, version.info, body))
    })
    .await?;
    let url = page_url(cx.slug(), &info.slug);
    ancestors.push((&info).into());
    let content = html! {
        (path_row(lang, way(&cx, &info, &ancestors), false))
        h1.page-heading { (version.title) }
        section.page-meta aria-label=(say!(lang, wiki::about_this_page)) {
            (byline(lang, &author(cx.slug(), &version.author), say_html!(lang, wiki::saved_version, number = number), version.created_at))
            a href={ (url) "/versions" } { (say!(lang, wiki::all_versions)) }
            @if number > 1 { a href={ (url) "/diff?to=" (number) } { (say!(lang, wiki::what_changed)) } }
        }
        div.sheet.page-text {
            @if number != info.version {
                p.notice {
                    @let since = format!("{url}/diff?from={number}&to={}", info.version);
                    (say_html!(
                        lang, wiki::old_version;
                        current: |text| html! { a href=(url) { (text) } },
                        since: |text| html! { a href=(since) { (text) } }
                    ))
                }
            }
            (body)
        }
    };
    let content = html! { div.page { (content) } };
    let title = say!(
        lang,
        wiki::title_with_version,
        title = version.title,
        number = number
    );
    let page = frame(
        &app,
        &cx,
        &info.project,
        &title,
        Here::Page(&info.id),
        content,
    )
    .await?;
    Ok(cx.answer_in(&app, &info.project, page))
}

#[derive(Deserialize)]
struct Range {
    from: Option<i64>,
    to: Option<i64>,
}

async fn compare(
    State(app): State<App>,
    cx: Cx,
    Path((_, page)): Path<(String, String)>,
    Query(Range { from, to }): Query<Range>,
) -> WebResult<Response> {
    let lang = cx.lang;
    let (info, mut ancestors, found, changes) = call(&app, &cx, move |app, actor, ws| {
        let info = wiki::get(app, actor, ws, &page, View::Outline)?.info;
        let ancestors = wiki::ancestors(app, actor, ws, &info.id)?;
        let found = wiki::compare(app, actor, ws, &info.id, from, to)?;
        let changes = diff::diff(lang, found.old_body(), &found.to.body);
        Ok((info, ancestors, found, changes))
    })
    .await?;
    let url = page_url(cx.slug(), &info.slug);
    ancestors.push((&info).into());
    let new = &found.to.info;
    let old = found.from.as_ref().map(|version| &version.info);
    let from = old.map_or(0, |version| version.version);
    let to = new.version;
    // Only between neighbours does stepping through the history make sense.
    let step = from + 1 == to;
    let heading = match (step, from) {
        (true, 1..) => say!(lang, wiki::changes_in_version, to = to),
        (_, 0) => say!(lang, wiki::changes_up_to_version, to = to),
        _ => say!(lang, wiki::changes_between_versions, from = from, to = to),
    };
    let content = html! {
        (path_row(lang, way(&cx, &info, &ancestors), false))
        h1.page-heading { (heading) }
        div.page-meta {
            (byline(lang, &author(cx.slug(), &new.author), say_html!(lang, wiki::saved_version, number = html! { a href={ (url) "/versions/" (to) } { (to) } }), new.created_at))
            a href={ (url) "/versions" } { (say!(lang, wiki::all_versions)) }
            @if step && to > 1 { a href={ (url) "/diff?to=" (to - 1) } { (say!(lang, wiki::previous_change)) } }
            @if step && to < found.current { a href={ (url) "/diff?to=" (to + 1) } { (say!(lang, wiki::next_change)) } }
        }
        @if step && (new.summary.is_some() || new.restored_from.is_some()) { p.page-meta { (what(lang, new.restored_from, new.summary.as_deref())) } }
        @if let Some(old) = old.filter(|old| old.title != new.title) {
            p.retitled {
                (say_html!(lang, wiki::title_changed, from = old.title, to = new.title))
            }
        }
        (changes)
    };
    let title = format!("{heading} · {}", info.title);
    let page = frame(
        &app,
        &cx,
        &info.project,
        &title,
        Here::Page(&info.id),
        content,
    )
    .await?;
    Ok(cx.answer_in(&app, &info.project, page))
}

// ---- In the feed and the search ----

/// This module's events in the activity feed, continuing "<name> …". None if not its own.
pub fn describe(lang: Language, ws: &str, event: &Event) -> Option<Html> {
    if event.subject.kind != "page" {
        return None;
    }
    let payload = &event.payload;
    let text = |key: &str| payload[key].as_str().unwrap_or("?");
    let em = |key: &str| html! { em { (text(key)) } };
    let url = page_url(ws, &event.subject.id);
    let page = html! { a href=(url) { (text("title")) } };
    let number = payload["version"].as_i64().unwrap_or(1);
    let diff = |text| html! { a href={ (url) "/diff?to=" (number) } { (text) } };
    // Why, which ends the sentence about a version.
    let why = html! { @if let Some(summary) = payload["summary"].as_str() { ": " (summary) } };
    let below = payload["descendants"].as_i64().unwrap_or(0);
    Some(match event.verb.as_str() {
        "created" => match payload["parent"]["title"].as_str() {
            Some(parent) => say_html!(
                lang,
                activity::created_page_under,
                page = page,
                parent = parent
            ),
            None if payload["place"] == "loose" => {
                say_html!(lang, activity::created_loose_page, page = page)
            }
            None => say_html!(lang, activity::created_page, page = page),
        },
        "edited" if payload["previous_title"].is_string() => html! {
            (say_html!(lang, activity::retitled_page, before = em("previous_title"), page = page, number = number; diff: diff)) (why)
        },
        "edited" => html! {
            (say_html!(lang, activity::edited_page, page = page, number = number; diff: diff)) (why)
        },
        "restored" => {
            let old = payload["restored_from"].as_i64().unwrap_or(0);
            html! {
                (say_html!(lang, activity::restored_page, old = old, page = page, number = number; diff: diff)) (why)
            }
        }
        "renamed" => say_html!(
            lang,
            activity::changed_address_from_to,
            page = page,
            from = em("from"),
            to = em("to")
        ),
        "labeled" => {
            let labels: Vec<&str> = payload["to"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|label| label.as_str())
                .collect();
            // Commas are for who does not see where one ends.
            let names = html! {
                @for (at, text) in labels.iter().enumerate() {
                    @if at > 0 { span.unseen { "," } " " }
                    (label(text))
                }
            };
            if labels.is_empty() {
                say_html!(lang, activity::removed_labels, page = page)
            } else {
                say_html!(lang, activity::labelled_with, page = page, names = names)
            }
        }
        "moved" => {
            let (from, to) = (&payload["from"], &payload["to"]);
            let same_parent = from["parent"]["id"] == to["parent"]["id"];
            let name =
                |place: &serde_json::Value| place["project"].as_str().unwrap_or("?").to_owned();
            if from["project"] != to["project"] {
                let (from, there) = (html! { em { (name(from)) } }, html! { em { (name(to)) } });
                match to["parent"]["title"].as_str() {
                    Some(parent) => say_html!(
                        lang,
                        activity::moved_page_to_project_under,
                        page = page,
                        from = from,
                        to = there,
                        parent = parent
                    ),
                    None => say_html!(
                        lang,
                        activity::moved_page_to_project,
                        page = page,
                        from = from,
                        to = there
                    ),
                }
            } else if to["place"] == "loose" {
                say_html!(lang, activity::moved_out_of_tree, page = page)
            } else if from["place"] == to["place"] && same_parent {
                say_html!(lang, activity::reordered_in_tree, page = page)
            } else if let Some(parent) = to["parent"]["title"].as_str() {
                say_html!(lang, activity::moved_to, page = page, parent = parent)
            } else {
                say_html!(lang, activity::moved_to_top_tree, page = page)
            }
        }
        "archived" if below > 0 => {
            say_html!(lang, activity::archived_pages, page = page, count = below)
        }
        "archived" => say_html!(lang, activity::archived_page, page = page),
        "unarchived" if below > 0 => {
            say_html!(lang, activity::unarchived_pages, page = page, count = below)
        }
        "unarchived" => say_html!(lang, activity::unarchived_page, page = page),
        "file_attached" if let Some(count) = activity::file_count(event) => {
            say_html!(
                lang,
                activity::attached_files_to_page,
                count = count,
                page = page
            )
        }
        "file_attached" => say_html!(
            lang,
            activity::attached_to_page,
            file = em("file"),
            page = page
        ),
        "file_removed" => say_html!(
            lang,
            activity::removed_file_from_page,
            file = em("file"),
            page = page
        ),
        _ => return None,
    })
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(lang: Language, ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "page").then(|| (say!(lang, wiki::found_page), page_url(ws, id)))
}
