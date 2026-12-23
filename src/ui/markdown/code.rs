//! The colours of code. No library's theme: a few classes, which the stylesheet gives the app's own colours.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use maud::{Html, html};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

/// Beyond them code is shown as it is: colours are no reason to keep a page waiting.
const MAX_BLOCK: usize = 40_000;
const MAX_LINE: usize = 2_000;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// The class of what is in each scope. The first that matches wins, from the innermost scope out.
static CLASSES: LazyLock<Vec<(Scope, &'static str)>> = LazyLock::new(|| {
    [
        ("comment", "c"),
        ("punctuation.section.interpolation", ""),
        ("punctuation.section.embedded", ""),
        ("meta.interpolation", ""),
        ("string", "s"),
        ("constant.character", "s"),
        ("constant", "n"),
        ("keyword.operator", ""),
        ("keyword", "k"),
        ("storage", "k"),
        ("entity.name.function", "f"),
        ("support.function", "f"),
        ("variable.function", "f"),
        ("entity.name.tag", "k"),
        ("entity.name", "t"),
        ("support.type.property-name", "t"),
        ("support.type", "t"),
        ("support.class", "t"),
        ("entity.other.attribute-name", "f"),
        ("markup.inserted", "i"),
        ("markup.deleted", "d"),
        ("markup.heading", "k"),
        ("meta.diff", "c"),
    ]
    .into_iter()
    .map(|(scope, class)| (Scope::new(scope).unwrap(), class))
    .collect()
});

/// All the time that the code of one text may take.
pub struct Budget(Instant);

impl Budget {
    pub fn new() -> Self {
        Self(Instant::now() + Duration::from_millis(500))
    }

    fn is_over(&self) -> bool {
        Instant::now() > self.0
    }
}

/// The language that a block says it is in: the first word after its fence.
fn syntax(info: &str) -> Option<&'static SyntaxReference> {
    let name = info.split([' ', ',', '{', ':']).next()?.to_lowercase();
    let name = match name.as_str() {
        "" | "text" | "txt" | "plain" | "plaintext" => return None,
        "shell" | "console" | "shell-session" | "zsh" => "sh",
        "golang" => "go",
        "jsonc" | "json5" => "json",
        "node" | "mjs" | "cjs" => "js",
        "jsx" => "tsx",
        "python3" => "py",
        "csharp" => "cs",
        "docker" => "dockerfile",
        "tf" | "hcl" => "terraform",
        "postgresql" | "sqlite" | "mysql" => "sql",
        name => name,
    };
    SYNTAXES.find_syntax_by_token(name)
}

/// The code with its colours, or as it is if its language is unknown.
pub fn highlight(info: &str, code: &str, budget: &Budget) -> Html {
    let plain = || html! { (code) };
    let Some(syntax) = syntax(info).filter(|_| code.len() <= MAX_BLOCK) else {
        return plain();
    };
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    // Pieces of the code, joined while their class is the same.
    let mut pieces: Vec<(&str, String)> = Vec::new();
    let mut push = |class, text: &str| match pieces.last_mut() {
        _ if text.is_empty() => {}
        Some((last, piece)) if *last == class => piece.push_str(text),
        _ => pieces.push((class, text.to_owned())),
    };
    for line in LinesWithEndings::from(code) {
        if budget.is_over() || line.len() > MAX_LINE {
            return plain();
        }
        let Ok(changes) = state.parse_line(line, &SYNTAXES) else {
            return plain();
        };
        let mut done = 0;
        for (at, change) in changes {
            push(class(&stack), &line[done..at]);
            done = at;
            if stack.apply(&change).is_err() {
                return plain();
            }
        }
        push(class(&stack), &line[done..]);
    }
    html! {
        @for (class, text) in &pieces {
            @if class.is_empty() || text.trim().is_empty() { (text) } @else { span class=(class) { (text) } }
        }
    }
}

fn class(stack: &ScopeStack) -> &'static str {
    let of = |scope: &Scope| {
        CLASSES
            .iter()
            .find(|(prefix, _)| prefix.is_prefix_of(*scope))
    };
    let found = stack.scopes.iter().rev().find_map(of);
    found.map_or("", |(_, class)| class)
}

#[cfg(test)]
pub fn knows(info: &str) -> bool {
    syntax(info).is_some()
}
