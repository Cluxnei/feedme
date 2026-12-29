//! Who is looking at the page, and the forms they can post.

use std::collections::HashMap;

use axum::RequestPartsExt;
use axum::extract::{FromRequest, FromRequestParts, Path, RawForm, Request};
use axum::http::header;
use axum::http::request::Parts;
use axum::response::{AppendHeaders, IntoResponse, Redirect, Response};
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::SameSite;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use maud::{Html, html};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};

use super::login::{self, DEVICE_COOKIE};
use super::{WebError, WebResult, activity, projects};
use crate::http::client_address;
use crate::page::PageRequest;
use crate::service::board::boards;
use crate::service::projects::{self as all_projects, ProjectRef};
use crate::service::users::{self, User};
use crate::service::{Access, Actor, auth, auth::Credential, events, workspaces};
use crate::texts::say;
use crate::ui::layout::{Document, document};
use crate::ui::live_region;
use crate::ui::shell::{Nav, Projects, Shell, navigation};
use crate::{App, Error, Language};

pub const COOKIE: &str = "feedme_session";

/// The project that something was opened in last, in a workspace with several, by its id. What is of no project, such as
/// the activity, leads back to it.
const PROJECT_COOKIE: &str = "feedme_project";

/// The CSRF token of a browser, derived from a cookie only it and we know.
pub fn csrf_token(cookie: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(format!("csrf:{cookie}")))
}

/// Parses a posted form after checking its `csrf` field against the browser's cookie.
pub fn parse_form<T: DeserializeOwned>(body: &[u8], cookie: &str) -> Result<T, Error> {
    #[derive(Deserialize)]
    struct Csrf {
        csrf: String,
    }
    let invalid = |error: serde_urlencoded::de::Error| Error::BadRequest(error.to_string());
    let Csrf { csrf } = serde_urlencoded::from_bytes(body).map_err(invalid)?;
    if csrf != csrf_token(cookie) {
        return Err(Error::Forbidden("invalid CSRF token".into()));
    }
    serde_urlencoded::from_bytes(body).map_err(invalid)
}

/// A logged-in person.
pub struct Session {
    pub actor: Actor,
    pub user: User,
    pub credential: Credential,
    pub csrf: String,
}

impl FromRequestParts<App> for Session {
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> WebResult<Self> {
        let here = parts.uri.path_and_query().map_or("/", |path| path.as_str());
        let login = || WebError::Login(here.to_owned());
        let client = client_address(app, &parts.headers, &parts.extensions);
        let jar = CookieJar::from_headers(&parts.headers);
        let secret = jar.get(COOKIE).ok_or_else(login)?.value().to_owned();
        let device = jar
            .get(DEVICE_COOKIE)
            .map(|cookie| cookie.value().to_owned());
        Self::open(app, secret, Some((client, device)))
            .await
            .map_err(|error| match error {
                Error::Unauthenticated => login(),
                other => other.into(),
            })
    }
}

impl Session {
    /// The session that a cookie's secret opens. `from` is the address of a request that comes in
    /// with it, and its browser's device, for `auth::admit_from`; None for the one that has just logged in.
    pub(super) async fn open(
        app: &App,
        secret: String,
        from: Option<(String, Option<String>)>,
    ) -> Result<Self, Error> {
        let csrf = csrf_token(&secret);
        let credential = Credential::Session(secret);
        let found = {
            let credential = credential.clone();
            app.call(move |app| {
                let actor = match &from {
                    Some((client, device)) => {
                        auth::admit_from(app, &credential, client, device.as_deref())?
                    }
                    None => auth::authenticate(app, &credential)?,
                };
                let user = users::current(app, &actor)?.ok_or(Error::Unauthenticated)?;
                Ok((actor, user))
            })
        };
        let (actor, user) = found.await?;
        Ok(Self {
            actor,
            user,
            credential,
            csrf,
        })
    }
}

/// The context of a page under `/w/{ws}`: a session with access to that workspace. A handler that
/// takes one cannot be reached by anybody else.
pub struct Cx {
    pub lang: Language,
    pub session: Session,
    pub access: Access,
    /// The workspaces to switch to, as (slug, name).
    workspaces: Vec<(String, String)>,
    /// All of the workspace, archived ones too, in their order. There always is one.
    projects: Vec<ProjectRef>,
    /// The one in the address, `/w/{ws}/p/{project}/…`.
    asked: Option<ProjectRef>,
    /// `PROJECT_COOKIE`.
    last: Option<String>,
    /// The newest event when the page began to render: its live updates start there.
    since: i64,
    /// The address asked for.
    here: String,
}

impl FromRequestParts<App> for Cx {
    type Rejection = WebError;

    async fn from_request_parts(parts: &mut Parts, app: &App) -> WebResult<Self> {
        let Ok(lang) = Language::from_request_parts(parts, app).await;
        let here = parts.uri.path_and_query().map(ToString::to_string);
        let session = Session::from_request_parts(parts, app).await?;
        let Path(mut path) = parts
            .extract::<Path<HashMap<String, String>>>()
            .await
            .map_err(|_| Error::NotFound("page"))?;
        let slug = path.remove("ws").ok_or(Error::NotFound("page"))?;
        let mut cx = Self::open(app, lang, session, slug, here.unwrap_or_default()).await?;
        if let Some(project) = path.remove("project") {
            cx.asked = Some(cx.project(&project)?.clone());
        }
        let jar = CookieJar::from_headers(&parts.headers);
        cx.last = jar
            .get(PROJECT_COOKIE)
            .map(|cookie| cookie.value().to_owned());
        Ok(cx)
    }
}

impl Cx {
    /// For a page of the workspace `slug` that is at `here`.
    pub(super) async fn open(
        app: &App,
        lang: Language,
        session: Session,
        slug: String,
        here: String,
    ) -> Result<Self, Error> {
        let actor = session.actor.clone();
        let (access, workspaces, projects, since) = app
            .call(move |app| {
                let since = events::latest_id(app, &actor, &slug)?;
                let access = workspaces::get(app, &actor, &slug)?;
                app.usage().visit(&access.workspace.id);
                let all = PageRequest {
                    limit: Some(100),
                    cursor: None,
                };
                let workspaces = workspaces::list(app, &actor, &all)?;
                let projects = all_projects::references(app, &actor, &slug)?;
                Ok((access, workspaces, projects, since))
            })
            .await?;
        Ok(Self {
            lang,
            here,
            session,
            access,
            workspaces: workspaces
                .items
                .into_iter()
                .map(|workspace| (workspace.slug, workspace.name))
                .collect(),
            projects,
            asked: None,
            last: None,
            since,
        })
    }

    pub fn slug(&self) -> &str {
        &self.access.workspace.slug
    }

    /// A path under this workspace: `cx.path("board")` is `/w/casa/board`.
    pub fn path(&self, rest: &str) -> String {
        format!("/w/{}/{rest}", self.slug())
    }

    // ---- Projects ----

    pub fn has_several(&self) -> bool {
        self.projects.len() > 1
    }

    /// By its id or slug, archived or not.
    pub fn project(&self, reference: &str) -> Result<&ProjectRef, Error> {
        let mut all = self.projects.iter();
        all.find(|project| project.id == reference || project.slug == reference)
            .ok_or(Error::NotFound("project"))
    }

    pub fn projects(&self) -> &[ProjectRef] {
        &self.projects
    }

    /// The project in the address. None in one from before there were several, which is good for ever.
    pub fn asked(&self) -> Option<&ProjectRef> {
        self.asked.as_ref()
    }

    /// The project in the address or, without one, the first that is in use.
    pub fn asked_or_first(&self) -> &ProjectRef {
        let mut all = self.projects.iter();
        let first = || all.find(|project| !project.archived);
        self.asked()
            .or_else(first)
            .unwrap_or_else(|| &self.projects[0])
    }

    /// Where the board, the wiki or the canvases of a project are, or what is under them. With one project, the address has no project.
    pub fn place(&self, project: &ProjectRef, rest: &str) -> String {
        match project.told() {
            None => self.path(rest),
            Some(slug) => self.path(&format!("p/{slug}/{rest}")),
        }
    }

    /// Whether the address asked for is `place` of this project: it names it, and by its slug.
    pub fn is_at(&self, project: &ProjectRef) -> bool {
        let slug = project.told();
        slug.is_none_or(|slug| self.here.starts_with(&self.path(&format!("p/{slug}/"))))
    }

    /// To a place of this project, from an address without one.
    pub fn to_place(&self, project: &ProjectRef, rest: &str) -> Response {
        // Not a permanent redirect: another project may be the first one, or have this slug.
        Redirect::temporary(&self.place(project, rest)).into_response()
    }

    /// `ui::live_region`, of a project's board or wiki, at what is under them. By the project's id, which stays when it is
    /// renamed.
    pub fn live_in(
        &self,
        project: &ProjectRef,
        rest: &str,
        on: &[&'static str],
        content: Html,
    ) -> Html {
        let url = match project.told() {
            None => self.path(rest),
            Some(_) => self.path(&format!("p/{}/{rest}", project.id)),
        };
        self.live(&url, on, content)
    }

    /// `ui::live_region`, of what also says whether its project is archived.
    pub fn live(&self, url: &str, on: &[&'static str], content: Html) -> Html {
        let mut on = on.to_vec();
        if self.has_several() {
            on.push("project");
        }
        live_region(url, &on, content)
    }

    /// The answer with something in a project, to which the pages of no project lead back from now on.
    pub fn answer_in(
        &self,
        app: &App,
        project: &ProjectRef,
        answer: impl IntoResponse,
    ) -> Response {
        if project.alone {
            return answer.into_response();
        }
        let path = format!("/w/{}", self.slug());
        let id = project.id.clone();
        let cookie = login::cookie(app, PROJECT_COOKIE, id, path, SameSite::Lax);
        let set = AppendHeaders([(header::SET_COOKIE, cookie.to_string())]);
        (set, answer).into_response()
    }

    /// For the bar, of a page of `view`. None with one project.
    fn bar<'a>(&'a self, view: &View<'a>) -> Option<Projects<'a>> {
        if !self.has_several() {
            return None;
        }
        let place = match view.nav {
            Some(Nav::Wiki) => "wiki",
            Some(Nav::Canvas) => "canvas",
            _ => "board",
        };
        let to = |project: &ProjectRef| match view.filter {
            Some(filter) => filter(Some(&project.slug)),
            None => self.place(project, place),
        };
        let last = || {
            let last = self.last.as_deref()?;
            let project = self.project(last).ok()?;
            (!project.archived).then_some(project)
        };
        let home = view
            .project
            .or_else(last)
            .unwrap_or_else(|| self.asked_or_first());
        Some(Projects {
            current: view.project.map(|project| project.name.as_str()),
            choices: self
                .projects
                .iter()
                .filter(|project| !project.archived)
                .map(|project| {
                    let here = view.project.is_some_and(|other| other.id == project.id);
                    (to(project), project.name.as_str(), here)
                })
                .collect(),
            all: view.filter.map(|filter| filter(None)),
            board: self.place(home, "board"),
            wiki: self.place(home, "wiki"),
            canvas: self.place(home, "canvas"),
        })
    }

    // ---- Pages ----

    /// The full page: the navigation around `content`, following the workspace's events.
    pub fn page(&self, title: &str, nav: impl Into<Option<Nav>>, content: Html) -> Html {
        self.show(&View::new(title, nav), content)
    }

    /// The same, of something in a project.
    pub fn page_in(&self, project: &ProjectRef, title: &str, nav: Nav, content: Html) -> Html {
        let view = View {
            project: Some(project),
            ..View::new(title, nav)
        };
        self.show(&view, content)
    }

    pub fn show(&self, view: &View, content: Html) -> Html {
        let workspace = &self.access.workspace;
        let mine = activity::path_of(self.slug(), &self.session.user.id);
        let projects_page = projects::path(self);
        let shell = Shell {
            lang: self.lang,
            workspace: (&workspace.slug, &workspace.name),
            workspaces: &self.workspaces,
            projects: self.bar(view),
            projects_page: &projects_page,
            may_manage: boards::may_manage(&self.access),
            user: &self.session.user.display_name,
            is_admin: self.session.user.is_admin,
            user_href: &mine,
            csrf: &self.session.csrf,
            current: view.nav,
            here: &self.here,
        };
        let project = view.project.filter(|project| !project.alone);
        let title = html_title(&[
            Some(view.title),
            project.map(|project| project.name.as_str()),
            Some(&workspace.name),
        ]);
        document(
            Document {
                events: Some(format!("{}?since={}", self.path("events"), self.since)),
                orange: true,
                ..Document::new(self.lang, &title)
            },
            html! {
                a.skip href={ "#" (view.skip) } { (say!(self.lang, shell::skip_to_content)) }
                div.app {
                    (navigation(&shell))
                    main #main { (content) }
                }
            },
        )
    }
}

fn html_title(parts: &[Option<&str>]) -> String {
    let parts: Vec<&str> = parts.iter().copied().flatten().collect();
    parts.join(" · ")
}

/// Of a page, for a project, by its slug, or for all of them.
type Address<'a> = dyn Fn(Option<&str>) -> String + 'a;

/// What a page is, for what is around it.
pub struct View<'a> {
    pub title: &'a str,
    /// None if it is no place of the navigation.
    pub nav: Option<Nav>,
    /// The id of what "Skip to content" leads to, where there is more to skip than the bar.
    pub skip: &'a str,
    /// What the page is in. None if it is of the whole workspace.
    pub project: Option<&'a ProjectRef>,
    /// The page's own, where it can be narrowed to a project.
    pub filter: Option<&'a Address<'a>>,
}

impl<'a> View<'a> {
    pub fn new(title: &'a str, nav: impl Into<Option<Nav>>) -> Self {
        Self {
            title,
            nav: nav.into(),
            skip: "main",
            project: None,
            filter: None,
        }
    }
}

/// A form posted by a logged-in person, its CSRF token checked. Take it last in a handler.
pub struct CsrfForm<T>(pub T);

impl<T: DeserializeOwned> FromRequest<App> for CsrfForm<T> {
    type Rejection = WebError;

    async fn from_request(request: Request, app: &App) -> WebResult<Self> {
        let jar = CookieJar::from_headers(request.headers());
        let cookie = jar.get(COOKIE).ok_or(Error::Unauthenticated)?;
        let RawForm(body) = RawForm::from_request(request, app)
            .await
            .map_err(|rejection| Error::BadRequest(rejection.body_text()))?;
        Ok(Self(parse_form(&body, cookie.value())?))
    }
}
