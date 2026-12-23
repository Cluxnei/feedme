use maud::{Html, html};

use super::Sample;
use crate::Language;
use crate::texts::say;

// The outlines of assets/brand/symbol-light.svg: `SYMBOL_AGENT` and `SYMBOL_HUMAN`.
include!(concat!(env!("OUT_DIR"), "/brand.rs"));

/// The brand's symbol, in the page's colours. The name is always beside it, so it says nothing to a
/// screen reader.
pub fn symbol() -> Html {
    html! {
        svg.symbol viewBox="0 0 32 32" aria-hidden="true" {
            path.agent d=(SYMBOL_AGENT) {}
            path.human d=(SYMBOL_HUMAN) {}
        }
    }
}

pub fn samples(lang: Language) -> Vec<Sample> {
    vec![(say!(lang, design::symbol), symbol())]
}
