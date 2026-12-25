use maud::{Html, html};

use super::{PRODUCT, Sample};
use crate::Language;
use crate::texts::say;

/// The view box, and each part's class and outline.
type Drawing = (&'static str, &'static [(&'static str, &'static str)]);

// From the files of assets/brand, each with its name.
include!(concat!(env!("OUT_DIR"), "/brand.rs"));

/// What the symbol, an agent with a card in its mouth, says about the place it is in. docs/brand.md has when to use each.
#[derive(Clone, Copy)]
pub enum State {
    /// No card yet.
    Hungry,
    Working,
    Satisfied,
    /// There is nothing here.
    Idle,
}

/// The symbol and the name, in the page's colours: the name is read out as text would be. Where a style makes it
/// narrower, the symbol is what stays.
pub fn lockup() -> Html {
    let (view_box, parts) = LOCKUP_LIGHT;
    html! {
        svg.lockup viewBox=(view_box) preserveAspectRatio="xMinYMid slice" role="img" aria-label=(PRODUCT) {
            @for (part, outline) in parts { path class=(part) fill-rule="evenodd" d=(outline) {} }
        }
    }
}

/// The name alone, for beside the symbol where that is large.
pub fn wordmark() -> Html {
    let (view_box, parts) = WORDMARK_LIGHT;
    html! {
        svg.wordmark viewBox=(view_box) role="img" aria-label=(PRODUCT) {
            @for (part, outline) in parts { path class=(part) fill-rule="evenodd" d=(outline) {} }
        }
    }
}

/// The symbol alone. The words beside it say all, so it says nothing to a screen reader.
pub fn symbol(state: State) -> Html {
    let (class, (view_box, parts)) = match state {
        State::Hungry => ("symbol", SYMBOL_HUNGRY_LIGHT),
        State::Working => ("symbol", SYMBOL_LIGHT),
        State::Satisfied => ("symbol", SYMBOL_SATISFIED),
        State::Idle => ("symbol idle", SYMBOL_IDLE),
    };
    html! {
        svg class=(class) viewBox=(view_box) aria-hidden="true" {
            @for (part, outline) in parts { path class=(part) fill-rule="evenodd" d=(outline) {} }
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let states = [State::Hungry, State::Working, State::Satisfied, State::Idle];
    vec![(
        say!(lang, design::symbol),
        html! { div.row.top { (lockup()) @for state in states { (symbol(state)) } } },
    )]
}
