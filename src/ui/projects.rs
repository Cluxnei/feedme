//! The projects of a workspace with several: which one something is of, and a list narrowed to one.

use maud::{Html, html};

use super::Sample;
use crate::Language;
use crate::service::projects::ProjectRef;
use crate::texts::say;

/// Which project one thing of a list is of.
pub fn of_project(lang: Language, name: &str) -> Html {
    html! { span.of-project { span.unseen { (say!(lang, projects::project)) " " } (name) } }
}

/// A list of all projects, or of the one that is chosen. An archived one is there only while it is.
pub fn project_tabs(
    lang: Language,
    projects: &[ProjectRef],
    chosen: Option<&ProjectRef>,
    href: &dyn Fn(Option<&str>) -> String,
) -> Html {
    let is = |project: &ProjectRef| chosen.is_some_and(|chosen| chosen.id == project.id);
    html! {
        nav.tabs aria-label=(say!(lang, projects::projects)) {
            a href=(href(None)) aria-current=[chosen.is_none().then_some("page")] {
                (say!(lang, shell::all_projects))
            }
            @for project in projects.iter().filter(|project| !project.archived || is(project)) {
                a href=(href(Some(&project.slug))) aria-current=[is(project).then_some("page")] { (project.name) }
            }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let project = |slug: &str, name: &str| ProjectRef {
        id: slug.into(),
        slug: slug.into(),
        name: name.into(),
        alone: false,
        archived: false,
    };
    let projects = [
        project("home", say!(lang, design::home)),
        project("garden", say!(lang, design::garden)),
    ];
    vec![(
        say!(lang, design::projects_filter),
        html! { (project_tabs(lang, &projects, Some(&projects[1]), &|_| "#".into())) },
    )]
}
