//! Connecting an agent: a text to copy, a choice between ways to do something, the texts that connect
//! each client, and the wait for the first call.

use maud::{Html, html};

use super::brand::{State, symbol};
use super::{PRODUCT, Sample, Who, avatar, relative_time};
use crate::Language;
use crate::texts::{say, say_html};
use crate::time::Timestamp;

/// Without the name of the script, which is each system's own.
const INSTALL: &str = "https://github.com/Cluxnei/feedme/releases/latest/download";

/// A text to take elsewhere, whole. A click selects it; the button needs the script, which shows it.
pub fn copyable(lang: Language, label: &str, text: &str) -> Html {
    html! {
        div.copy {
            pre tabindex="0" role="group" aria-label=(label) { (text) }
            button type="button" data-done=(say!(lang, connect::copied)) {
                (say!(lang, connect::copy))
            }
        }
    }
}

/// Over the columns of a workspace without cards: where they come from, and the next step. `project` is the slug of the
/// one that has none, if there are several.
pub fn first_cards(lang: Language, connected: bool, connect: &str, project: Option<&str>) -> Html {
    html! {
        section.first {
            (symbol(State::Hungry))
            h2 { (say!(lang, connect::your_agents_create_cards)) }
            @if connected {
                p { (say!(lang, connect::agent_connected_ask_for_first)) }
                (copyable(lang, say!(lang, connect::what_to_ask), say!(lang, connect::ask_for_first_cards)))
                @if let Some(project) = project { p { (which_project(lang, project)) } }
                p.hint { (say!(lang, connect::they_show_up_here_as)) }
            } @else {
                p { (say!(lang, connect::they_write_work_down_here)) }
                p { a.button href=(connect) { (say!(lang, connect::connect_agent)) } }
            }
        }
    }
}

/// For a person to tell an agent. Not in what they copy, which has nothing that people wrote, as a slug may be.
pub fn which_project(lang: Language, slug: &str) -> Html {
    say_html!(
        lang,
        connect::say_which_project,
        project = html! { code { (slug) } }
    )
}

/// Up to four ways to do something, one shown at a time. Radio buttons, so that it needs no script; the
/// script keeps what was chosen for the next page with a choice of this `name`.
pub fn choice(name: &str, label: &str, options: &[(&str, &str, Html)]) -> Html {
    html! {
        fieldset.choice.bare {
            legend { (label) }
            div.picks {
                @for (at, (value, words, _)) in options.iter().enumerate() {
                    label { input type="radio" name=(name) value=(value) checked[at == 0]; (words) }
                }
            }
            div.ways { @for (_, _, way) in options { div { (way) } } }
        }
    }
}

/// How an agent reaches this instance.
pub struct Access<'a> {
    /// The instance's address, without a slash at the end.
    pub url: &'a str,
    /// It is plain http, to another machine.
    pub exposed: bool,
    pub token: &'a str,
    pub code: &'a str,
    /// The workspace has more than one project in use, and an agent has to say which.
    pub several_projects: bool,
}

/// What to do with a token and a code, for each client.
///
/// The token is only in what people run or save themselves. What goes into a conversation has the
/// code, and nothing that anybody wrote: not even the names of the agent and of the workspace.
pub fn ways(lang: Language, access: &Access) -> Html {
    let Access { url, token, .. } = access;
    let claude = format!(
        "claude mcp add --transport http {PRODUCT} {url}/mcp --header \"Authorization: Bearer {token}\""
    );
    let codex = format!(
        "[mcp_servers.{PRODUCT}]\nurl = \"{url}/mcp\"\nhttp_headers = {{ Authorization = \"Bearer {token}\" }}"
    );
    let json = format!(
        r#"{{
  "mcpServers": {{
    "{PRODUCT}": {{
      "url": "{url}/mcp",
      "headers": {{ "Authorization": "Bearer {token}" }}
    }}
  }}
}}"#
    );
    let clients = [
        (
            "claude",
            "Claude Code",
            html! {
                p { (say!(lang, connect::run_this_in_terminal_in)) }
                (copyable(lang, "Claude Code", &claude))
                p.hint { (say_html!(lang, connect::then_start_claude, scope = html! { code.whole { "--scope user" } })) }
            },
        ),
        (
            "codex",
            "Codex",
            html! {
                p { (say_html!(lang, connect::add_this_to_end_codex)) }
                (copyable(lang, "Codex", &codex))
                p.hint { (say_html!(lang, connect::then_start_codex_codex_exec)) }
            },
        ),
        (
            "cursor",
            "Cursor",
            html! {
                p { (say_html!(lang, connect::save_this_as_cursor_mcp)) }
                (copyable(lang, "Cursor", &json))
                p.hint { (say!(lang, connect::then_turn_server_on_in)) }
            },
        ),
        (
            "other",
            say!(lang, connect::another),
            html! {
                p { (say!(lang, connect::any_client_that_speaks_mcp)) }
                (copyable(lang, say!(lang, connect::address), &format!("{url}/mcp")))
                (copyable(lang, say!(lang, connect::header), &format!("Authorization: Bearer {token}")))
                // In a tab of its own, or the token would be lost: it is only on this page.
                p.hint { a href="https://github.com/Cluxnei/feedme/blob/main/docs/mcp.md" target="_blank" rel="noopener" {
                    (say!(lang, connect::gemini_cli_and_clients_that))
                } }
            },
        ),
    ];
    let mcp = html! {
        p.hint { strong { (say!(lang, connect::do_this_yourself_do_not)) } " " (say!(lang, connect::has_token_which_would_stay)) " " (say!(lang, connect::code_first_ends_this_token)) }
        (choice("client", say!(lang, connect::your_agent), &clients))
    };
    let paste = html! {
        p { (say!(lang, connect::paste_this_into_your_agents)) }
        (copyable(lang, say!(lang, connect::instructions), &instructions(lang, access)))
        p.hint { (say!(lang, connect::has_code_instead_token_code)) " " (say!(lang, connect::using_it_ends_unused_token)) }
    };
    html! {
        @if access.exposed {
            p.error { (say!(lang, connect::this_address_plain_http_anyone)) }
        }
        (choice("way", say!(lang, connect::how_to_connect), &[
            ("paste", say!(lang, connect::give_to_your_agent), paste),
            ("mcp", say!(lang, connect::set_up_mcp_yourself), mcp),
        ]))
    }
}

/// For any agent that can run commands.
pub fn instructions(lang: Language, access: &Access) -> String {
    let Access { url, code, .. } = access;
    let allow = if access.exposed { " --allow-http" } else { "" };
    let unix = format!("curl -fsSL {INSTALL}/install.sh | sh");
    let windows = format!("irm {INSTALL}/install.ps1 | iex");
    let login = format!("feedme login --url {url}{allow} --code {code}");
    // What a translation says ends up in an agent's conversation: all that can be run comes from here, or is held to
    // the English by the build.
    let (of_project, projects) = match access.several_projects {
        true => (
            " --project PROJECT",
            say!(lang, connect::for_the_agent_projects),
        ),
        false => ("", ""),
    };
    let create = format!(
        "feedme card create \"{}\" --body \"{}\"{of_project}",
        say!(lang, connect::example_title),
        say!(lang, connect::example_text)
    );
    let whole = say!(
        lang,
        connect::for_the_agent,
        url = url,
        unix = unix,
        windows = windows,
        unix_path = "~/.local/bin/feedme",
        windows_path = r"& $env:LOCALAPPDATA\Programs\feedme\feedme.exe",
        login = login,
        unix_config = "~/.config/feedme/config.json",
        windows_config = r"$env:LOCALAPPDATA\feedme\config.json",
        create = create
    );
    match projects {
        "" => whole,
        projects => format!("{whole}\n\n{projects}"),
    }
}

/// Before the first call, with what may be wrong if it does not come.
pub fn waiting(lang: Language, agent: &str, url: &str) -> Html {
    html! {
        p.row.wait {
            (avatar(lang, Who::Agent(agent)))
            span { (say_html!(lang, connect::waiting_for_first_call_from, agent = agent)) }
        }
        details #why {
            summary { (say!(lang, connect::nothing_arrived)) }
            ul {
                li { (say!(lang, connect::client_was_already_open_most)) }
                li { (say!(lang, connect::code_was_used_or_more)) }
                li { (say_html!(lang, connect::cannot_reach_address, url = url)) }
            }
        }
    }
}

/// The first call came.
pub fn connected(lang: Language, agent: &str, at: Option<Timestamp>, board: &str) -> Html {
    html! {
        p.row.wait.done {
            (avatar(lang, Who::Agent(agent)))
            span { (say_html!(lang, connect::connected, agent = agent)) }
            @if let Some(at) = at { (relative_time(lang, at)) }
        }
        p { a.button href=(board) target="_blank" rel="noopener" { (say!(lang, connect::open_board)) } }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let access = Access {
        url: "https://feedme.example.com",
        exposed: false,
        token: "fdm_…",
        code: "fdc_…",
        several_projects: false,
    };
    vec![
        (
            say!(lang, design::ways_to_connect_agent),
            ways(lang, &access),
        ),
        (
            say!(lang, design::first_call),
            html! {
                div.panel { (waiting(lang, "codex-api", access.url)) }
                div.panel { (connected(lang, "codex-api", Some(Timestamp::now()), "#")) }
            },
        ),
        (
            say!(lang, design::board_without_cards),
            html! { (first_cards(lang, false, "#", None)) (first_cards(lang, true, "#", Some("site"))) },
        ),
    ]
}
