use std::time::Duration;

use maud::{Html, html};
use similar::{ChangeTag, TextDiff};

use super::Sample;
use crate::Language;

/// What changed between two versions of a text: changed lines with some context, and the changed
/// words within them marked.
pub fn diff(lang: Language, old: &str, new: &str) -> Html {
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(200))
        .diff_lines(old, new);
    let groups = diff.grouped_ops(3);
    html! {
        @if groups.is_empty() {
            p.muted { (lang.pick("The text did not change.", "O texto não mudou.")) }
        } @else {
            div.diff {
                table {
                    @for group in &groups {
                        tbody {
                            @for change in group.iter().flat_map(|op| diff.iter_inline_changes(op)) {
                                @let (class, sign) = match change.tag() {
                                    ChangeTag::Delete => ("del", "−"),
                                    ChangeTag::Insert => ("ins", "+"),
                                    ChangeTag::Equal => ("same", ""),
                                };
                                tr class=(class) {
                                    td.line { (line_number(change.old_index())) }
                                    td.line { (line_number(change.new_index())) }
                                    td.sign { (sign) }
                                    td {
                                        @for (changed, text) in change.iter_strings_lossy() {
                                            @if changed { mark { (text) } } @else { (text) }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn line_number(index: Option<usize>) -> String {
    index.map_or_else(String::new, |index| (index + 1).to_string())
}

pub fn samples(lang: Language) -> Vec<Sample> {
    let old = lang.pick(
        "# Events\n\nEvery change records an event.\nThe client reconnects in 10 seconds.\n\nSee also: Authentication.\n",
        "# Eventos\n\nCada mudança grava um evento.\nO cliente reconecta em 10 segundos.\n\nVeja também: Autenticação.\n",
    );
    let new = lang.pick(
        "# Events\n\nEvery change records an event in the same transaction.\nThe client reconnects by itself.\nNothing is lost on the way.\n\nSee also: Authentication.\n",
        "# Eventos\n\nCada mudança grava um evento na mesma transação.\nO cliente reconecta sozinho.\nNada se perde no caminho.\n\nVeja também: Autenticação.\n",
    );
    vec![(
        lang.pick("Difference between versions", "Diferença entre versões"),
        diff(lang, old, new),
    )]
}

#[cfg(test)]
mod tests {
    use super::diff;
    use crate::Language::English;

    #[test]
    fn marks_what_changed() {
        let html = diff(English, "a\nold <b>\n", "a\nnew <b>\n").into_string();
        assert!(html.contains("<mark>old</mark>"), "{html}");
        assert!(html.contains("<mark>new</mark>"), "{html}");
        assert!(!html.contains("<b>"));
        assert!(
            diff(English, "a", "a")
                .into_string()
                .contains("did not change")
        );
    }
}
