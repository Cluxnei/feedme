//! Formulas: LaTeX in, MathML out, which every browser draws by itself.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::LazyLock;
use std::thread;

use math_core::{LatexToMathML, MathCoreConfig, MathDisplay, MaxExpansions};
use maud::{Html, html};

const MAX: usize = 4_000;
/// What is inside of what else.
const MAX_DEPTH: usize = 60;

static CONVERTER: LazyLock<LatexToMathML> = LazyLock::new(|| {
    let config = MathCoreConfig {
        max_expansions: MaxExpansions(500),
        ..MathCoreConfig::default()
    };
    LatexToMathML::new(config, Vec::new()).expect("no macros of our own")
});

/// The formula, or its source with what is wrong with it.
pub fn formula(latex: &str, block: bool) -> Html {
    match convert(latex.trim(), block) {
        Ok(math) => html! { span.math.block[block] tabindex=[block.then_some("0")] { (math) } },
        Err(error) => html! { code.broken title=(error) { (latex) } },
    }
}

fn convert(latex: &str, block: bool) -> Result<Html, String> {
    if latex.len() > MAX {
        return Err("too long".into());
    }
    let display = if block {
        MathDisplay::Block
    } else {
        MathDisplay::Inline
    };
    let converted = with_room(latex, || CONVERTER.convert_with_local_state(latex, display));
    match converted {
        Ok(Ok(result)) if depth(&result.mathml) > MAX_DEPTH => Err("too deep".into()),
        // `markdown::render` cleans it, with the rest of the text.
        Ok(Ok(result)) => Ok(Html::from_already_escaped(with_classes(&result.mathml))),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err("not supported".into()),
    }
}

/// The parser calls itself for whatever is inside of something else, and one that ran out of stack would
/// take the server with it. What may go deep gets a thread with enough for the longest formula.
fn with_room<T: Send>(latex: &str, work: impl FnOnce() -> T + Send) -> thread::Result<T> {
    // A command may take the next one as its argument, so how deep it goes is only known by parsing.
    let most = latex.bytes().filter(|b| b"\\{[(^_&".contains(b)).count();
    if most <= MAX_DEPTH {
        return catch_unwind(AssertUnwindSafe(work));
    }
    thread::scope(|scope| {
        // Only what is used of it takes memory.
        let thread = thread::Builder::new().stack_size(256 << 20);
        thread
            .spawn_scoped(scope, work)
            .map_err(|error| Box::new(error) as _)?
            .join()
    })
}

/// How many elements are open at once.
fn depth(mathml: &str) -> usize {
    let (mut open, mut deepest) = (0_usize, 0);
    for tag in mathml.split('<').skip(1) {
        if tag.starts_with('/') {
            open = open.saturating_sub(1);
        } else if !tag.split('>').next().is_some_and(|tag| tag.ends_with('/')) {
            open += 1;
            deepest = deepest.max(open);
        }
    }
    deepest
}

/// The styles that formulas come with, as classes: the pages' policy refuses a `style`.
const STYLES: [(&str, &str); 9] = [
    ("text-align: left", "start"),
    ("text-align: right", "end"),
    ("padding-right: 0;", "joined"),
    ("padding-left: 0;", "flush"),
    ("padding-left:1em;", "apart"),
    ("border-top", "top"),
    ("border-bottom", "bottom"),
    ("border-left", "left"),
    ("border-right", "right"),
];

pub const CLASSES: [&str; 9] = [
    "start", "end", "joined", "flush", "apart", "top", "bottom", "left", "right",
];

fn with_classes(mathml: &str) -> String {
    let mut parts = mathml.split(" style=\"");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let (style, rest) = part.split_once('"').unwrap_or((part, ""));
        let classes: Vec<_> = STYLES
            .iter()
            .filter(|(start, _)| style.contains(start))
            .map(|(_, class)| *class)
            .collect();
        if !classes.is_empty() {
            out += &format!(" class=\"{}\"", classes.join(" "));
        }
        out += rest;
    }
    out
}
