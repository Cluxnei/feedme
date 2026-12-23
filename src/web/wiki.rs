//! The wiki's pages, all read-only: the tree beside a page, its versions, and the loose pages.
//!
//! Addresses shown to people use slugs. Live regions and links from events use ids, which stay.

use axum::extract::{Path, Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum::{Router, routing::get};
use maud::{Html, html};
use serde::Deserialize;

use super::activity::{author, back_to_latest};
use super::{Cx, WebResult, activity, board, files};
use crate::http::segment;
use crate::page::{Page, PageRequest};
use crate::service::Actor;
use crate::service::attachments;
use crate::service::board::cards::Link;
use crate::service::board::mentions;
use crate::service::events::Event;
use crate::service::wiki::text::link_names;
use crate::service::wiki::{
    self, Content, Filter, PageInfo, PageRef, PageView, Place, TreeNode, VersionInfo, View,
};
use crate::ui::files::file_size;
use crate::ui::markdown::{CitedCard, FileLink, PageLink, markdown_of_workspace};
use crate::ui::shell::{Nav, page_header};
use crate::ui::tree::{Node, tree};
use crate::ui::wiki::{PageItem, VersionItem, breadcrumb, byline, page_list, version_list};
use crate::ui::{diff, empty_state, live_region, tag};
use crate::{App, Error, Language, Result};

pub fn router() -> Router<App> {
    Router::new()
        .route("/w/{ws}/wiki", get(home))
        .route("/w/{ws}/wiki/recent", get(home_recent))
        .route("/w/{ws}/wiki/tree", get(side_tree))
        .route("/w/{ws}/pages", get(loose))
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
    Home,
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
        @if nodes.is_empty() { p.muted { (cx.lang.pick("No pages in the tree.", "Nenhuma página na árvore.")) } } @else { (tree(cx.lang, &nodes)) }
    }
}

async fn side_tree(
    State(app): State<App>,
    cx: Cx,
    Query(Current { current }): Query<Current>,
) -> WebResult<Html> {
    let pages = call(&app, &cx, wiki::tree).await?;
    let here = current.as_deref().map_or(Here::Home, Here::Page);
    Ok(render_tree(&cx, &pages, here))
}

fn recent_changes(lang: Language) -> &'static str {
    lang.pick("Recent changes", "Mudanças recentes")
}

/// The pages outside the tree.
fn loose_pages(lang: Language) -> &'static str {
    lang.pick("Loose pages", "Páginas soltas")
}

/// A page of the wiki: `content` with the tree beside it. On a narrow screen the tree opens over
/// the content, except at the wiki's home, where it comes first.
async fn frame(app: &App, cx: &Cx, title: &str, here: Here<'_>, content: Html) -> WebResult<Html> {
    let lang = cx.lang;
    let pages = call(app, cx, wiki::tree).await?;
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
                button.wiki-open type="button" popovertarget="wiki-side" { (lang.pick("Pages", "Páginas")) }
            }
            div.wiki-side #wiki-side popover {
                ul.wiki-places {
                    li { a href=(cx.path("wiki")) aria-current=[current(Here::Home)] { (recent_changes(lang)) } }
                    li { a href=(cx.path("pages")) aria-current=[current(Here::Loose)] { (loose_pages(lang)) } }
                }
                (live_region(
                    &cx.path(&format!("wiki/tree{query}")),
                    &["page"],
                    render_tree(cx, &pages, here),
                ))
            }
            div.wiki-main { (content) }
        }
    };
    Ok(cx.page(title, Nav::Wiki, content))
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

async fn load_recent(app: &App, cx: &Cx) -> WebResult<Html> {
    let recent = call(app, cx, |app, actor, ws| {
        let request = PageRequest {
            limit: Some(20),
            cursor: None,
        };
        wiki::list(app, actor, ws, &Filter::default(), &request)
    })
    .await?;
    Ok(if recent.items.is_empty() {
        empty_state(
            cx.lang
                .pick("The wiki is still empty", "A wiki ainda está vazia"),
            html! {
                (cx.lang.pick(
                    "The pages that agents write appear here, as a tree.",
                    "As páginas que os agentes escreverem aparecem aqui, em árvore.",
                ))
            },
        )
    } else {
        html! { h2.wiki-heading { (recent_changes(cx.lang)) } (render_list(cx, &recent.items)) }
    })
}

async fn home(State(app): State<App>, cx: Cx) -> WebResult<Html> {
    let recent = load_recent(&app, &cx).await?;
    let content = html! {
        (live_region(&cx.path("wiki/recent"), &["page"], recent))
    };
    frame(&app, &cx, "Wiki", Here::Home, content).await
}

async fn home_recent(State(app): State<App>, cx: Cx) -> WebResult<Html> {
    load_recent(&app, &cx).await
}

#[derive(Deserialize)]
struct Fragment {
    /// Only the list, for the live region.
    #[serde(default)]
    list: bool,
}

async fn loose(
    State(app): State<App>,
    cx: Cx,
    Query(request): Query<PageRequest>,
    Query(Fragment { list }): Query<Fragment>,
) -> WebResult<Html> {
    let lang = cx.lang;
    let newest = request.cursor.is_none();
    let pages = call(&app, &cx, move |app, actor, ws| {
        let filter = Filter {
            place: Some(Place::Loose),
            ..Filter::default()
        };
        wiki::list(app, actor, ws, &filter, &request)
    })
    .await?;
    let base = cx.path("pages");
    let content = html! {
        @if pages.items.is_empty() {
            (empty_state(
                lang.pick("No loose pages", "Nenhuma página solta"),
                html! {
                    (lang.pick(
                        "Reports and notes that are not in the tree appear here.",
                        "Relatórios e notas que não estão na árvore aparecem aqui.",
                    ))
                },
            ))
        } @else {
            (render_list(&cx, &pages.items))
            (older(lang, &base, &pages))
        }
    };
    if list {
        return Ok(content);
    }
    let content = html! {
        (page_header(lang, loose_pages(lang), newest))
        @if newest {
            (live_region(&format!("{base}?list=true"), &["page"], content))
        } @else {
            (content)
            p { a href=(base) { (back_to_latest(lang)) } }
        }
    };
    frame(&app, &cx, loose_pages(lang), Here::Loose, content).await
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
}

/// A text of the workspace as HTML, with its links to pages and cards and its images. Cards and comments use it too.
pub(super) fn render_body(
    lang: Language,
    app: &App,
    actor: &Actor,
    ws: &str,
    body: &str,
) -> Result<Html> {
    let pages = wiki::linked_pages(app, actor, ws, body)?;
    let mentioned = attachments::mentioned(app, actor, ws, body)?;
    let page = |name: &str| {
        link_names(name)
            .find_map(|name| pages.get(&name))
            .map(|page| PageLink {
                href: page_url(ws, &page.slug),
                title: page.title.clone(),
            })
    };
    let cited = mentions::cited_cards(app, actor, ws, body)?;
    let card = |key: &str| {
        cited.get(key).map(|card| {
            let archived = if card.archived {
                lang.pick(" (archived)", " (arquivado)")
            } else {
                ""
            };
            CitedCard {
                href: board::card_path(ws, key),
                label: format!("{key} {} — {}{archived}", card.title, card.column),
                done: card.done,
            }
        })
    };
    let base = files::files_url(ws);
    let file = |id: &str| {
        mentioned.get(id).map(|file| FileLink {
            href: format!("{base}{}", file.id),
            name: file.name.clone(),
            size: file_size(lang, file.size),
            image: file.width.zip(file.height),
        })
    };
    Ok(markdown_of_workspace(lang, body, page, card, &base, file))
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
        let body = match &page.content {
            Content::Body(body) => render_body(lang, app, actor, ws, body)?,
            _ => html! {},
        };
        Ok(Loaded {
            ancestors: wiki::ancestors(app, actor, ws, id)?,
            backlinks: wiki::backlinks(app, actor, ws, id, &request)?,
            page,
            body,
        })
    })
    .await
}

/// The way to a page: down the tree, or from the loose pages.
fn way(cx: &Cx, info: &PageInfo, ancestors: &[PageRef]) -> Html {
    let mut steps = match info.place {
        Place::Wiki => vec![("Wiki", cx.path("wiki"))],
        Place::Loose => vec![(loose_pages(cx.lang), cx.path("pages"))],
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
    html! {
        (way(cx, info, &loaded.ancestors))
        (page_header(lang, &info.title, true))
        div.page-meta {
            (byline(lang, &author(cx.slug(), &info.author), html! { (lang.pick("created", "criou")) }, info.created_at))
            @if info.version > 1 {
                (byline(lang, &author(cx.slug(), &info.updated_by), html! { (lang.pick("edited", "mudou")) }, info.updated_at))
            }
            a href={ (url) "/versions" } {
                @if info.version == 1 { (lang.pick("1 version", "1 versão")) }
                @else { (info.version) (lang.pick(" versions", " versões")) }
            }
            @for label in &info.labels { (tag(label)) }
        }
        @if info.archived_at.is_some() {
            p.notice {
                (lang.pick(
                    "This page is archived: it is out of the tree and the search, and takes no changes.",
                    "Esta página está arquivada: saiu da árvore e da busca, e não recebe mudanças.",
                ))
            }
        }
        @if info.size == 0 { p.muted { (lang.pick("This page has no text yet.", "Esta página ainda não tem texto.")) } } @else { (loaded.body) }
        @if !loaded.page.attachments.is_empty() {
            section.around {
                h2 { (lang.pick("Files", "Arquivos")) }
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
            section.around {
                h2 { (lang.pick("Linked from", "Citada em")) }
                ul.inline {
                    @for page in &backlinks.items {
                        li { a href=(page_url(cx.slug(), &page.slug)) { (page.title) } }
                    }
                    @if backlinks.next_cursor.is_some() { li.muted { (lang.pick("and others", "e outras")) } }
                }
            }
        }
    }
}

/// The cards that somebody linked to the page, then those that its text mentions.
fn render_cards(cx: &Cx, page: &PageView) -> Html {
    let lang = cx.lang;
    let mentions = &page.mentions[..page.mentions.len().min(MENTIONS)];
    let section = |title: &str, cards: &[Link], more: bool| {
        html! {
            @if !cards.is_empty() {
                section.around {
                    h2 { (title) }
                    (board::card_links(lang, cx.slug(), cards))
                    @if more { p.muted { (lang.pick("and others", "e outros")) } }
                }
            }
        }
    };
    html! {
        (section(lang.pick("Cards", "Cards"), &page.cards, false))
        (section(lang.pick("Mentioned in the text", "Mencionados no texto"), mentions, mentions.len() < page.mentions.len()))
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
        (live_region(&url, &["page"], render_page(&cx, &loaded)))
        p.report { a href={ (cx.path("report")) "?page=" (info.slug) } { (cx.lang.pick("Report abuse", "Denunciar abuso")) } }
    };
    let page = frame(&app, &cx, &info.title, Here::Page(&info.id), content).await?;
    Ok(page.into_response())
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
fn what(lang: Language, version: &VersionInfo) -> Html {
    html! {
        @if let Some(number) = version.restored_from { (lang.pick("Restored version ", "Restaurou a versão ")) (number) }
        @if version.restored_from.is_some() && version.summary.is_some() { ": " }
        @if let Some(summary) = &version.summary { (summary) }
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
            diff: (version.version > 1).then_some(diff),
            since: (version.version != current).then_some(since),
            what: what(cx.lang, version),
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
) -> WebResult<Html> {
    let lang = cx.lang;
    let newest = request.cursor.is_none();
    let history = load_versions(&app, &cx, page, request).await?;
    let info = &history.info;
    let mut ancestors = history.ancestors.clone();
    ancestors.push(info.into());
    let list = render_versions(&cx, &history);
    let content = html! {
        (way(&cx, info, &ancestors))
        (page_header(lang, lang.pick("Versions", "Versões"), newest))
        @if newest {
            @let url = format!("{}/versions/list", page_url(cx.slug(), &info.id));
            (live_region(&url, &["page"], list))
        } @else {
            (list)
            p { a href={ (page_url(cx.slug(), &info.slug)) "/versions" } { (back_to_latest(lang)) } }
        }
    };
    let title = lang.pick(
        format!("Versions of {}", info.title),
        format!("Versões de {}", info.title),
    );
    frame(&app, &cx, &title, Here::Page(&info.id), content).await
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
) -> WebResult<Html> {
    let lang = cx.lang;
    let number: i64 = version.parse().map_err(|_| Error::NotFound("version"))?;
    let (info, mut ancestors, version, body) = call(&app, &cx, move |app, actor, ws| {
        let info = wiki::get(app, actor, ws, &page, View::Outline)?.info;
        let ancestors = wiki::ancestors(app, actor, ws, &info.id)?;
        let version = wiki::version(app, actor, ws, &info.id, number)?;
        let body = render_body(lang, app, actor, ws, &version.body)?;
        Ok((info, ancestors, version.info, body))
    })
    .await?;
    let url = page_url(cx.slug(), &info.slug);
    ancestors.push((&info).into());
    let content = html! {
        (way(&cx, &info, &ancestors))
        (page_header(lang, &version.title, false))
        div.page-meta {
            (byline(lang, &author(cx.slug(), &version.author), html! { (lang.pick("saved version ", "salvou a versão ")) (number) }, version.created_at))
            a href={ (url) "/versions" } { (lang.pick("All versions", "Todas as versões")) }
            @if number > 1 { a href={ (url) "/diff?to=" (number) } { (lang.pick("What changed", "O que mudou")) } }
        }
        @if number != info.version {
            p.notice {
                @let since = format!("{url}/diff?from={number}&to={}", info.version);
                (lang.pick(
                    html! {
                        "This is an old version. " a href=(url) { "See the current one" }
                        " or " a href=(since) { "compare with it" } "."
                    },
                    html! {
                        "Esta é uma versão antiga. " a href=(url) { "Ver a atual" }
                        " ou " a href=(since) { "comparar com ela" } "."
                    },
                ))
            }
        }
        (body)
    };
    let title = lang.pick(
        format!("{}, version {number}", version.title),
        format!("{}, versão {number}", version.title),
    );
    frame(&app, &cx, &title, Here::Page(&info.id), content).await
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
) -> WebResult<Html> {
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
        (true, 1..) => lang.pick(
            format!("What changed in version {to}"),
            format!("O que mudou na versão {to}"),
        ),
        (_, 0) => lang.pick(
            format!("Everything up to version {to}"),
            format!("Tudo até a versão {to}"),
        ),
        _ => lang.pick(
            format!("From version {from} to {to}"),
            format!("Da versão {from} à {to}"),
        ),
    };
    let content = html! {
        (way(&cx, &info, &ancestors))
        (page_header(lang, &heading, false))
        div.page-meta {
            (byline(lang, &author(cx.slug(), &new.author), html! { (lang.pick("saved version ", "salvou a versão ")) a href={ (url) "/versions/" (to) } { (to) } }, new.created_at))
            a href={ (url) "/versions" } { (lang.pick("All versions", "Todas as versões")) }
            @if step && to > 1 { a href={ (url) "/diff?to=" (to - 1) } { (lang.pick("Previous change", "Mudança anterior")) } }
            @if step && to < found.current { a href={ (url) "/diff?to=" (to + 1) } { (lang.pick("Next change", "Próxima mudança")) } }
        }
        @if step && (new.summary.is_some() || new.restored_from.is_some()) { p.page-meta { (what(lang, new)) } }
        @if let Some(old) = old.filter(|old| old.title != new.title) {
            p.retitled {
                (lang.pick(
                    html! { "The title changed from " em { (old.title) } " to " em { (new.title) } "." },
                    html! { "O título mudou de " em { (old.title) } " para " em { (new.title) } "." },
                ))
            }
        }
        (changes)
    };
    let title = format!("{heading} · {}", info.title);
    frame(&app, &cx, &title, Here::Page(&info.id), content).await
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
    // `(version 2): why`, which ends the sentence about a version.
    let version = html! {
        "(" a href={ (url) "/diff?to=" (number) } { (lang.pick("version ", "versão ")) (number) } ")"
        @if let Some(summary) = payload["summary"].as_str() { ": " (summary) }
    };
    let below = match payload["descendants"].as_i64().unwrap_or(0) {
        0 => html! {},
        1 => html! { (lang.pick(" and one page below it", " e uma página abaixo dela")) },
        n => lang.pick(
            html! { " and " (n) " pages below it" },
            html! { " e " (n) " páginas abaixo dela" },
        ),
    };
    Some(match event.verb.as_str() {
        "created" => match payload["parent"]["title"].as_str() {
            Some(parent) => lang.pick(
                html! { "created the page " (page) " in " em { (parent) } },
                html! { "criou a página " (page) " em " em { (parent) } },
            ),
            None if payload["place"] == "loose" => lang.pick(
                html! { "created the loose page " (page) },
                html! { "criou a página " (page) ", solta" },
            ),
            None => lang.pick(
                html! { "created the page " (page) },
                html! { "criou a página " (page) },
            ),
        },
        "edited" if payload["previous_title"].is_string() => lang.pick(
            html! { "edited the page " (em("previous_title")) ", now " (page) " " (version) },
            html! { "mudou a página " (em("previous_title")) ", agora " (page) " " (version) },
        ),
        "edited" => lang.pick(
            html! { "edited the page " (page) " " (version) },
            html! { "mudou a página " (page) " " (version) },
        ),
        "restored" => {
            let old = payload["restored_from"].as_i64().unwrap_or(0);
            lang.pick(
                html! { "restored version " (old) " of " (page) " " (version) },
                html! { "restaurou a versão " (old) " de " (page) " " (version) },
            )
        }
        "renamed" => lang.pick(
            html! { "changed the address of " (page) " from " (em("from")) " to " (em("to")) },
            html! { "mudou o endereço de " (page) " de " (em("from")) " para " (em("to")) },
        ),
        "labeled" => {
            let labels: Vec<&str> = payload["to"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|label| label.as_str())
                .collect();
            let names = html! { em { (labels.join(", ")) } };
            if labels.is_empty() {
                lang.pick(
                    html! { "removed the labels of " (page) },
                    html! { "tirou as etiquetas de " (page) },
                )
            } else {
                lang.pick(
                    html! { "labelled " (page) " with " (names) },
                    html! { "etiquetou " (page) " com " (names) },
                )
            }
        }
        "moved" => {
            let (from, to) = (&payload["from"], &payload["to"]);
            let same_parent = from["parent"]["id"] == to["parent"]["id"];
            if to["place"] == "loose" {
                lang.pick(
                    html! { "took " (page) " out of the tree" },
                    html! { "tirou " (page) " da árvore" },
                )
            } else if from["place"] == to["place"] && same_parent {
                lang.pick(
                    html! { "reordered " (page) " in the tree" },
                    html! { "mudou a ordem de " (page) " na árvore" },
                )
            } else if let Some(parent) = to["parent"]["title"].as_str() {
                lang.pick(
                    html! { "moved " (page) " to " em { (parent) } },
                    html! { "moveu " (page) " para " em { (parent) } },
                )
            } else {
                lang.pick(
                    html! { "moved " (page) " to the top of the tree" },
                    html! { "moveu " (page) " para o topo da árvore" },
                )
            }
        }
        "archived" => lang.pick(
            html! { "archived " (page) (below) },
            html! { "arquivou " (page) (below) },
        ),
        "unarchived" => lang.pick(
            html! { "unarchived " (page) (below) },
            html! { "desarquivou " (page) (below) },
        ),
        "file_attached" if let Some(count) = activity::file_count(event) => lang.pick(
            html! { "attached " (count) " files to the page " (page) },
            html! { "anexou " (count) " arquivos à página " (page) },
        ),
        "file_attached" => lang.pick(
            html! { "attached " (em("file")) " to the page " (page) },
            html! { "anexou " (em("file")) " à página " (page) },
        ),
        "file_removed" => lang.pick(
            html! { "removed the file " (em("file")) " from the page " (page) },
            html! { "removeu o arquivo " (em("file")) " da página " (page) },
        ),
        _ => return None,
    })
}

/// What this module's search results are called, and where they open. None if not its own.
pub fn link(lang: Language, ws: &str, kind: &str, id: &str) -> Option<(&'static str, String)> {
    (kind == "page").then(|| (lang.pick("page", "página"), page_url(ws, id)))
}
