mod code;
mod math;
mod rich;

use maud::{Html, html};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Tag, TagEnd, TextMergeStream};

use super::{Sample, layout::RICH};
use crate::Language;
use crate::service::attachments::SCHEME;
use crate::service::board::mentions::keys_in;
use crate::service::wiki::formulas::escaped;
use crate::service::wiki::text::{OPTIONS, page_and_heading, slugify};
use crate::texts::say;

/// Renders markdown written by anyone, agents included, as safe HTML.
///
/// Raw HTML shows as text. An image becomes a link to it: loading it would let whoever wrote the
/// text learn who reads it. Only an attached file is shown in place, by `markdown_of_workspace`. The
/// result is sanitized all the same.
pub fn markdown(lang: Language, source: &str) -> Html {
    let text = Source {
        lang,
        source,
        options: OPTIONS - Options::ENABLE_WIKILINKS,
        ids: "",
    };
    render(text, "", |_| None, |_| None, None)
}

/// Where a `[[name]]` leads.
pub struct PageLink {
    pub href: String,
    pub title: String,
}

/// The start of a link to a page that is not there.
fn missing_link(lang: Language) -> String {
    let link = html! { span.missing title=(say!(lang, wiki::no_such_page)) {} }.into_string();
    link.trim_end_matches("</span>").to_owned()
}

/// `markdown` with `[[name]]` and `[[name|text]]` as links to the pages that `page` finds. Without
/// a text, a link says the page's title. One to a page that does not exist is marked.
pub fn markdown_with_pages(
    lang: Language,
    source: &str,
    page: impl Fn(&str) -> Option<PageLink>,
) -> Html {
    let missing = &missing_link(lang);
    render(Source::new(lang, source, ""), missing, page, |_| None, None)
}

/// Where an `attachment:ID` leads.
pub struct FileLink {
    pub href: String,
    pub name: String,
    pub size: String,
    /// The width and height of one that can be shown.
    pub image: Option<(u32, u32)>,
}

/// Where a card's key leads.
pub struct CitedCard {
    pub href: String,
    /// The key, the title and the state, on hover and for screen readers.
    pub label: String,
    pub done: bool,
}

/// `markdown_with_pages`, with the keys of the cards that `card` finds as links to them, and the attached files that `file` finds by id. `![text](attachment:ID)`
/// shows an image, which opens larger; any other link to a file says its name and size. All of them
/// are under `base`, and an image from anywhere else is never shown. `ids` goes before the addresses
/// of its headings and footnotes, where a page has more than one text.
pub fn markdown_of_workspace(
    lang: Language,
    source: &str,
    ids: &str,
    page: impl Fn(&str) -> Option<PageLink>,
    card: impl Fn(&str) -> Option<CitedCard>,
    base: &str,
    file: impl Fn(&str) -> Option<FileLink>,
) -> Html {
    let missing_page = &missing_link(lang);
    let missing = say!(lang, common::this_file_does_not_exist);
    let files = Files {
        base,
        missing,
        find: &file,
    };
    render(
        Source::new(lang, source, ids),
        missing_page,
        page,
        card,
        Some(files),
    )
}

struct Files<'a> {
    base: &'a str,
    /// Said of a link to one that is not there.
    missing: &'a str,
    find: &'a dyn Fn(&str) -> Option<FileLink>,
}

impl Files<'_> {
    /// `text` is what the link says, or the image's description. No link inside of another.
    fn show(&self, id: &str, text: &str, as_image: bool, in_link: bool) -> Html {
        let Some(file) = (self.find)(id) else {
            let text = if text.is_empty() { id } else { text };
            return html! { span.missing title=(self.missing) { (text) } };
        };
        let text = if text.is_empty() { &file.name } else { text };
        match file.image.filter(|_| as_image) {
            Some((width, height)) => {
                let image = html! {
                    img src=(file.href) alt=(text) width=(width) height=(height) loading="lazy";
                };
                html! {
                    @if in_link { (image) }
                    @else { a href=(file.href) data-image=(file.name) { (image) } }
                }
            }
            None => html! {
                @if in_link { (text) } @else { a href=(file.href) { (text) } }
                " (" @if text != file.name { (file.name) ", " } (file.size) ")"
            },
        }
    }
}

/// What `render` starts from.
struct Source<'a> {
    lang: Language,
    source: &'a str,
    options: Options,
    /// Goes before the addresses in it.
    ids: &'a str,
}

impl<'a> Source<'a> {
    fn new(lang: Language, source: &'a str, ids: &'a str) -> Self {
        Self {
            lang,
            source,
            options: OPTIONS,
            ids,
        }
    }
}

/// What formulas are made of.
const MATH: [&str; 26] = [
    "math",
    "mrow",
    "mi",
    "mo",
    "mn",
    "ms",
    "mtext",
    "mspace",
    "mfrac",
    "msqrt",
    "mroot",
    "mstyle",
    "merror",
    "mpadded",
    "mphantom",
    "msub",
    "msup",
    "msubsup",
    "munder",
    "mover",
    "munderover",
    "mmultiscripts",
    "mprescripts",
    "mtable",
    "mtr",
    "mtd",
];

const MATH_ATTRIBUTES: [&str; 25] = [
    "accent",
    "accentunder",
    "columnspan",
    "depth",
    "display",
    "displaystyle",
    "fence",
    "form",
    "height",
    "largeop",
    "linethickness",
    "lspace",
    "mathvariant",
    "maxsize",
    "minsize",
    "movablelimits",
    "rowspan",
    "rspace",
    "scriptlevel",
    "separator",
    "stretchy",
    "symmetric",
    "voffset",
    "width",
    "xmlns",
];

/// `missing` opens what marks a link to a page that does not exist.
fn render(
    text: Source,
    missing: &str,
    page: impl Fn(&str) -> Option<PageLink>,
    card: impl Fn(&str) -> Option<CitedCard>,
    files: Option<Files>,
) -> Html {
    let mut events = Vec::new();
    // The open links and images.
    let mut open: Vec<Open> = Vec::new();
    let read = escaped(text.source, text.options);
    // Whole pieces of text, or a key could be in two.
    let mut parser =
        TextMergeStream::new(rich::events(text.lang, &read.text, text.options, text.ids));
    while let Some(event) = parser.next() {
        if let Some(files) = &files
            && let Event::Start(tag @ (Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. })) =
                &event
            && let Some(id) = dest_url.strip_prefix(SCHEME)
        {
            let text = text_until_closed(&mut parser);
            let as_image = matches!(tag, Tag::Image { .. });
            let shown = files.show(id, &text, as_image, !open.is_empty());
            events.push(Event::InlineHtml(shown.into_string().into()));
            continue;
        }
        match event {
            Event::InlineMath(latex) => events.push(inline(math::formula(&latex, false))),
            Event::DisplayMath(latex) => events.push(inline(math::formula(&latex, true))),
            Event::Start(
                Tag::Link {
                    link_type: LinkType::WikiLink { has_pothole },
                    dest_url: name,
                    ..
                }
                | Tag::Image {
                    link_type: LinkType::WikiLink { has_pothole },
                    dest_url: name,
                    ..
                },
            ) => {
                let (slug, heading) = page_and_heading(&name);
                let (start, end, title) = match page(slug) {
                    Some(PageLink {
                        mut href,
                        mut title,
                    }) => {
                        if let Some(heading) = heading {
                            href += &format!("#{}", slugify(heading));
                            title += &format!(" #{heading}");
                        }
                        let start = Event::Start(link(href.into(), "".into()));
                        (start, Event::End(TagEnd::Link), title.into())
                    }
                    None => (
                        Event::InlineHtml(missing.into()),
                        Event::InlineHtml("</span>".into()),
                        name,
                    ),
                };
                events.push(start);
                if !has_pothole {
                    // Its text is only the name again.
                    while !matches!(parser.next(), None | Some(Event::End(_))) {}
                    events.extend([Event::Text(title), end]);
                } else {
                    open.push(Open {
                        end: Some(end),
                        content: events.len(),
                        address: "".into(),
                    });
                }
            }
            Event::Start(
                Tag::Link {
                    dest_url, title, ..
                }
                | Tag::Image {
                    dest_url, title, ..
                },
            ) => {
                // An image in a link is its description, and leads where the link does.
                let end = open.is_empty().then_some(Event::End(TagEnd::Link));
                if end.is_some() {
                    events.push(Event::Start(link(dest_url.clone(), title)));
                }
                open.push(Open {
                    end,
                    content: events.len(),
                    address: dest_url,
                });
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                let Some(Open {
                    end: Some(end),
                    content,
                    address,
                }) = open.pop()
                else {
                    continue;
                };
                // One that says nothing could not be seen.
                if !events[content..].iter().any(shows) {
                    events.push(Event::Text(address));
                }
                events.push(end);
            }
            // The same texts as in `mentions::cited`.
            Event::Text(text) if open.is_empty() => cite(text, &card, &mut events),
            Event::InlineHtml(html) if html.starts_with(rich::WRITTEN) => {
                events.push(Event::Text(html[1..].to_owned().into()));
            }
            other => events.push(other),
        }
    }
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, with_addresses(events).into_iter());
    // The policy forbids `style`. What people wrote is escaped, so these are the writer's own.
    for side in ["left", "center", "right"] {
        html = html.replace(
            &format!(r#" style="text-align: {side}">"#),
            &format!(r#" align="{side}">"#),
        );
    }
    // The marks of a list, the line of a quote and the order of columns are on the side of their language.
    for tag in ["ul", "ol", "blockquote", "table"] {
        html = html.replace(&format!("<{tag}"), &format!(r#"<{tag} dir="auto""#));
    }
    let base = files.map(|files| files.base.to_owned());
    let mut cleaner = ammonia::Builder::default();
    for tag in MATH {
        cleaner.add_tag_attributes(tag, MATH_ATTRIBUTES);
        cleaner.add_allowed_classes(tag, math::CLASSES);
    }
    for tag in ["h1", "h2", "h3", "h4", "h5", "h6"] {
        cleaner.add_tag_attributes(tag, ["id"]);
    }
    let clean = cleaner
        .add_tags(["input", "button"])
        .add_tag_attributes("details", ["id", "open"])
        .add_tags(["figure"])
        .add_tag_attributes("figure", ["data-failed", "data-larger", "data-name"])
        .add_allowed_classes("figure", ["diagram"])
        .add_tags(MATH)
        .add_tag_attributes("input", ["checked", "disabled"])
        .add_tag_attribute_values("input", "type", ["checkbox"])
        .add_tag_attribute_values("button", "type", ["button"])
        .add_tag_attribute_values("button", "aria-live", ["polite"])
        .add_tag_attributes("button", ["data-done"])
        .add_tag_attribute_values("pre", "tabindex", ["0"])
        .add_tag_attribute_values("span", "tabindex", ["0"])
        .add_tag_attribute_values("div", "dir", ["ltr"])
        .add_tag_attributes("a", ["aria-label", "name"])
        .add_allowed_classes(
            "span",
            [
                "missing", "math", "block", "c", "d", "f", "i", "k", "n", "s", "t",
            ],
        )
        .add_allowed_classes("code", ["broken"])
        .add_allowed_classes("a", ["anchor"])
        .add_allowed_classes("ol", ["footnotes"])
        .add_allowed_classes("p", ["alert-title"])
        .add_allowed_classes(
            "div",
            [
                "copy",
                "code",
                "long",
                "alert",
                "note",
                "tip",
                "important",
                "warning",
                "caution",
            ],
        )
        .add_tag_attributes("img", ["loading"])
        .add_tag_attributes("a", ["data-image", "aria-label"])
        .add_allowed_classes("a", ["cited", "done"])
        .add_tag_attributes("ul", ["dir"])
        .add_tag_attributes("ol", ["dir"])
        .add_tag_attributes("blockquote", ["dir"])
        .add_tag_attributes("table", ["dir"])
        .attribute_filter(move |tag, name, value| {
            // Whatever got here in whatever way, an image only comes from the workspace's own files.
            let ours = || base.as_ref().is_some_and(|base| value.starts_with(base));
            ((tag, name) != ("img", "src") || ours()).then(|| value.into())
        })
        .link_rel(Some("noopener noreferrer nofollow"))
        .clean(&html)
        .to_string();
    // Its stylesheet only comes along when there is something for it: most comments have nothing.
    let marks = [
        "class=\"copy",
        "class=\"math",
        "class=\"alert",
        "class=\"footnotes",
        "class=\"anchor",
    ];
    let rich = marks.iter().any(|mark| clean.contains(mark));
    html! {
        div.markdown dir="auto" {
            @if rich { link rel="stylesheet" href=(RICH); }
            (Html::from_already_escaped(clean))
        }
    }
}

fn inline(html: Html) -> Event<'static> {
    Event::InlineHtml(html.into_string().into())
}

/// A piece of text with the keys that `card` finds as links.
fn cite<'a>(
    text: CowStr<'a>,
    card: &impl Fn(&str) -> Option<CitedCard>,
    events: &mut Vec<Event<'a>>,
) {
    let mut told = 0;
    for at in keys_in(&text) {
        let key = &text[at.clone()];
        if let Some(CitedCard { href, label, done }) = card(key) {
            let link = html! {
                a class={ "cited" @if done { " done" } } href=(href) title=(label) aria-label=(label) { (key) }
            };
            events.push(Event::Text(text[told..at.start].to_owned().into()));
            events.push(Event::InlineHtml(link.into_string().into()));
            told = at.end;
        }
    }
    events.push(match told {
        0 => Event::Text(text),
        told => Event::Text(text[told..].to_owned().into()),
    });
}

/// A link or an image that was opened.
struct Open<'a> {
    /// What closes it: a `[[name]]` may close as something else, and an image in a link has nothing.
    end: Option<Event<'a>>,
    /// Where its content starts among the events.
    content: usize,
    address: CowStr<'a>,
}

/// Whether there is something to see of it.
fn shows(event: &Event) -> bool {
    match event {
        Event::Text(text) | Event::Code(text) | Event::InlineHtml(text) => !text.trim().is_empty(),
        _ => false,
    }
}

/// Makes links of the addresses that people paste as they are, outside of links and code.
fn with_addresses(events: Vec<Event>) -> Vec<Event> {
    let mut out = Vec::with_capacity(events.len());
    let mut inside = 0;
    let mut events = events.into_iter().peekable();
    while let Some(event) = events.next() {
        match &event {
            Event::Start(Tag::Link { .. } | Tag::CodeBlock(_)) => inside += 1,
            Event::End(TagEnd::Link | TagEnd::CodeBlock) => inside -= 1,
            Event::Text(first) if inside == 0 => {
                // The parser cuts a text wherever a mark could have been, as at each `_`.
                let mut text = first.to_string();
                while let Some(Event::Text(more)) = events.next_if(|e| matches!(e, Event::Text(_)))
                {
                    text += &more;
                }
                let mut rest = text.as_str();
                while let Some((at, address)) = first_address(rest) {
                    out.push(Event::Text(rest[..at].to_owned().into()));
                    let to: CowStr = address.to_owned().into();
                    out.push(Event::Start(link(to.clone(), "".into())));
                    out.extend([Event::Text(to), Event::End(TagEnd::Link)]);
                    rest = &rest[at + address.len()..];
                }
                out.push(Event::Text(rest.to_owned().into()));
                continue;
            }
            _ => {}
        }
        out.push(event);
    }
    out
}

/// The first `https://…` or `http://…`, and where it is. What ends a sentence is not part of it, nor is a
/// parenthesis that it did not open.
fn first_address(text: &str) -> Option<(usize, &str)> {
    let ends = |c: char| {
        c.is_whitespace()
            || c.is_control()
            || matches!(c, '<' | '>' | '"' | '`' | '|' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                         | '\u{2060}'..='\u{206f}' | '\u{feff}'
                         // Chinese and Japanese punctuation, which has no space before it.
                         | '\u{3000}'..='\u{303f}' | '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}')
    };
    text.match_indices("http").find_map(|(at, _)| {
        let rest = &text[at..];
        let scheme = ["https://", "http://"]
            .into_iter()
            .find(|scheme| rest.starts_with(scheme))?;
        // Before looking for its end, or a text of nothing but beginnings would be read once for each.
        if text[..at].ends_with(|c: char| c.is_ascii_alphanumeric())
            || !rest[scheme.len()..].starts_with(char::is_alphanumeric)
        {
            return None;
        }
        let mut address = &rest[..rest.find(ends).unwrap_or(rest.len())];
        let (mut opened, mut closed) = (address.matches('(').count(), address.matches(')').count());
        while let Some(last) = address.chars().next_back() {
            match last {
                ')' if closed > opened => closed -= 1,
                '(' => opened -= 1,
                '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '*' | '_' | '~' | '[' | ']' | '{'
                | '}' => {}
                _ => break,
            }
            address = &address[..address.len() - last.len_utf8()];
        }
        Some((at, address))
    })
}

/// The plain text of a link or an image that was just opened, up to its end.
fn text_until_closed<'a>(parser: &mut impl Iterator<Item = Event<'a>>) -> String {
    let (mut text, mut depth) = (String::new(), 1);
    for event in parser {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => depth -= 1,
            Event::Text(part) | Event::Code(part) | Event::InlineMath(part) => text += &part,
            Event::InlineHtml(part) => text += part.strip_prefix(rich::WRITTEN).unwrap_or(""),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            _ => {}
        }
        if depth == 0 {
            break;
        }
    }
    text
}

fn link<'a>(dest_url: CowStr<'a>, title: CowStr<'a>) -> Tag<'a> {
    Tag::Link {
        link_type: LinkType::Inline,
        dest_url,
        title,
        id: "".into(),
    }
}

const SAMPLE: &str = "\
## How to publish

Run the server with `feedme serve` and a **volume** for the data. See the [documentation](https://example.com).

- [x] Small image
- [ ] Unprivileged user

> [!NOTE]
> The token is shown once.[^1]

[^1]: Then only its hash is kept.

```sh
# Keeps its data in a volume
docker run -v \"feedme:/data\" -p 3000:3000 feedme
```

It waits $2^n$ seconds after $n$ failures, and $\\sum_{i=0}^{n} 2^i = 2^{n+1} - 1$ in all.

| Role | Can |
|---|---|
| viewer | read |
| member | read and change content |
";

const SAMPLE_PORTUGUESE: &str = "\
## Como publicar

Rode o servidor com `feedme serve` e um **volume** para os dados. Veja a [documentação](https://example.com).

- [x] Imagem pequena
- [ ] Usuário sem privilégios

> [!NOTE]
> O token aparece uma única vez.[^1]

[^1]: Depois, só o hash dele é guardado.

```sh
# Guarda os dados em um volume
docker run -v \"feedme:/data\" -p 3000:3000 feedme
```

Espera $2^n$ segundos depois de $n$ falhas, e $\\sum_{i=0}^{n} 2^i = 2^{n+1} - 1$ ao todo.

| Papel | Pode |
|---|---|
| leitor | ler |
| membro | ler e mudar conteúdo |
";

pub fn samples(lang: Language) -> Vec<Sample> {
    let page = |name: &str| {
        (name == "auth").then(|| PageLink {
            href: "#".into(),
            title: say!(lang, design::authentication).into(),
        })
    };
    let links = say!(lang, design::see_auth_auth_how_to);
    let card = |key: &str| {
        let (done, state) = match key {
            "FM-12" => (false, say!(lang, design::in_progress)),
            "FM-9" => (true, say!(lang, design::done)),
            _ => return None,
        };
        let title = say!(lang, design::limit_login);
        Some(CitedCard {
            href: "#".into(),
            label: format!("{key} {title} — {state}"),
            done,
        })
    };
    let cards = say!(lang, design::goes_on_from_waits_for);
    vec![
        (
            "Markdown",
            markdown(
                lang,
                match lang {
                    Language::Portuguese => SAMPLE_PORTUGUESE,
                    _ => SAMPLE,
                },
            ),
        ),
        (
            say!(lang, design::links_between_pages),
            markdown_with_pages(lang, links, page),
        ),
        (
            say!(lang, design::cards_in_a_text),
            markdown_of_workspace(lang, cards, "", page, card, "", |_| None),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        CitedCard, FileLink, PageLink, markdown, markdown_of_workspace, markdown_with_pages,
    };
    use crate::Language::English;
    use crate::service::board::mentions::cited;

    #[test]
    fn is_sanitized() {
        let html = markdown(
            English,
            "x <script>alert(1)</script> <b onclick=x>b</b> [l](javascript:alert(1)) \
             ![pixel](https://evil.example/x.png)\n\n<input type=password>\n\n- [x] ok",
        )
        .into_string();
        for bad in ["<script", "<b", "<img", "href=\"javascript", "password>"] {
            assert!(!html.contains(bad), "{bad} in {html}");
        }
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("checkbox"));
        assert!(html.contains("href=\"https://evil.example/x.png\""));
    }

    #[test]
    fn an_address_is_a_link_without_marks() {
        for (source, address, after) in [
            (
                "https://a.example/x?q=1#y",
                "https://a.example/x?q=1#y",
                "</p>",
            ),
            ("See https://a.example/x.", "https://a.example/x", ".</p>"),
            ("(http://a.example/x), b", "http://a.example/x", "), b</p>"),
            (
                "https://a.example/Rust_(it)!",
                "https://a.example/Rust_(it)",
                "!</p>",
            ),
            (
                "https://a.example/a_b_c?!",
                "https://a.example/a_b_c",
                "?!</p>",
            ),
            (
                "**https://a.example**",
                "https://a.example",
                "</strong></p>",
            ),
            (
                "见https://a.example/x。然后",
                "https://a.example/x",
                "。然后</p>",
            ),
        ] {
            let html = markdown(English, source).into_string();
            let link = format!(
                r#"<a href="{address}" rel="noopener noreferrer nofollow">{address}</a>{after}"#
            );
            assert!(html.contains(&link), "{source}: {html}");
        }
        for source in [
            "`https://a.example`",
            "```\nhttps://a.example\n```",
            "xhttps://a.example",
            "https://",
            "https://.",
            "http and https",
        ] {
            let html = markdown(English, source).into_string();
            assert!(!html.contains("<a"), "{source}: {html}");
        }
        // Not twice.
        let html = markdown(English, "[https://a.example](https://b.example)").into_string();
        assert_eq!(html.matches("<a").count(), 1, "{html}");
    }

    #[test]
    fn a_link_can_be_seen_and_leads_where_it_says() {
        for (source, address, text) in [
            (
                "![](https://a.example/x.png)",
                "https://a.example/x.png",
                "https://a.example/x.png",
            ),
            (
                "[ ](https://a.example)",
                "https://a.example",
                " https://a.example",
            ),
            (
                "[![badge](https://a.example/x.svg)](https://b.example)",
                "https://b.example",
                "badge",
            ),
            (
                "[![](https://a.example/x.svg)](https://b.example)",
                "https://b.example",
                "https://b.example",
            ),
        ] {
            let html = markdown(English, source).into_string();
            let link = format!(
                r#"<p><a href="{address}" rel="noopener noreferrer nofollow">{text}</a></p>"#
            );
            assert!(html.contains(&link), "{source}: {html}");
        }
    }

    #[test]
    fn a_table_keeps_its_alignment() {
        let html = markdown(English, "| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |").into_string();
        for cell in [
            r#"<th align="center">b"#,
            r#"<td align="left">1"#,
            r#"<td align="right">3"#,
        ] {
            assert!(html.contains(cell), "{cell} in {html}");
        }
        assert!(!html.contains("style"), "{html}");
        let html = markdown(English, "` style=\"text-align: left\">`").into_string();
        assert!(html.contains("text-align"), "{html}");
    }

    fn with_pages(source: &str) -> String {
        let page = |name: &str| {
            (name == "a").then(|| PageLink {
                href: "/w/casa/pages/a".into(),
                title: "A <b>page</b>".into(),
            })
        };
        markdown_with_pages(English, source, page).into_string()
    }

    #[test]
    fn links_pages() {
        let link = |text| {
            format!(r#"<a href="/w/casa/pages/a" rel="noopener noreferrer nofollow">{text}</a>"#)
        };
        let html = with_pages("[[a]], [[a|the *A*]] and ![[a|x]]");
        for text in ["A &lt;b&gt;page&lt;/b&gt;", "the <em>A</em>", "x"] {
            assert!(html.contains(&link(text)), "{text} in {html}");
        }
        let html = with_pages("[[b]] [[b|text]] `[[a]]`\n\n```\n[[a]]\n```");
        assert_eq!(html.matches("class=\"missing\"").count(), 2, "{html}");
        assert_eq!(html.matches("[[a]]").count(), 2, "{html}");
        assert!(!html.contains("<a"), "{html}");
        let html = with_pages("[[a#The Costs]] [[a#costs|text]] [[b#x]]");
        for part in [
            r#""/w/casa/pages/a#the-costs""#,
            "&lt;/b&gt; #The Costs</a>",
            r#""/w/casa/pages/a#costs""#,
        ] {
            assert!(html.contains(part), "{part} in {html}");
        }
        assert_eq!(html.matches("class=\"missing\"").count(), 1, "{html}");
        // Elsewhere, there are no pages to link to.
        assert!(markdown(English, "[[a]]").into_string().contains("[[a]]"));
    }

    fn with_files(source: &str) -> String {
        let file = |id: &str| {
            let image = match id {
                "shot" => Some((800, 600)),
                "log" => None,
                _ => return None,
            };
            Some(FileLink {
                href: format!("/w/casa/files/{id}"),
                name: format!("{id} \"<b>.x"),
                size: "9 KB".into(),
                image,
            })
        };
        let card = |key: &str| {
            ["CAS-4", "CAS-5"].contains(&key).then(|| CitedCard {
                href: format!("/w/casa/cards/{key}"),
                label: format!("{key} \"<b>x"),
                done: key == "CAS-5",
            })
        };
        markdown_of_workspace(English, source, "", |_| None, card, "/w/casa/files/", file)
            .into_string()
    }

    #[test]
    fn links_the_keys_of_cards() {
        let html = with_files("**CAS-4**, CAS-5 and CAS-6: CAS\\-4");
        let link = |class, key| {
            format!(
                r#"<a class="{class}" href="/w/casa/cards/{key}" title="{key} &quot;&lt;b&gt;x" aria-label="{key} &quot;&lt;b&gt;x" rel="noopener noreferrer nofollow">{key}</a>"#
            )
        };
        let (open, done) = (link("cited", "CAS-4"), link("cited done", "CAS-5"));
        let expected = format!("<p><strong>{open}</strong>, {done} and CAS-6: {open}</p>");
        assert!(html.contains(&expected), "{html}");
        // What `mentions::cited` does not find is no link either.
        for source in [
            "`CAS-4` xCAS-4 https://x.y/CAS-4",
            "```\nCAS-4\n```\n\n    CAS-4",
            "[CAS-4](https://x.y) [**CAS-4**][a] ![CAS-4](https://x.y)\n\n[a]: https://x.y",
            "[[b|CAS-4]] [CAS-4](attachment:log) ![CAS-4](attachment:shot)",
            "<i title=\"CAS-4\">\n\n<div>\nCAS-4\n</div>",
        ] {
            assert_eq!(cited(source), [""; 0], "{source}");
            let html = with_files(source);
            assert!(!html.contains("/cards/"), "{html}");
        }
        assert!(!markdown(English, "CAS-4").into_string().contains("<a"));
        // Nobody else gives a link its look.
        assert!(!with_files("<a class=\"cited\" href=\"/x\">x</a>").contains("<a"));
    }

    #[test]
    fn shows_attached_images_and_links_other_files() {
        let html = with_files("![The *login*](attachment:shot)");
        for part in [
            r#"href="/w/casa/files/shot""#,
            r#"data-image="shot &quot;"#,
            r#"src="/w/casa/files/shot""#,
            r#"alt="The login""#,
            r#"width="800""#,
        ] {
            assert!(html.contains(part), "{part} in {html}");
        }
        for source in ["![The log](attachment:log)", "[The log](attachment:log)"] {
            let html = with_files(source);
            assert!(
                html.contains(">The log</a> (log \"&lt;b&gt;.x, 9 KB)"),
                "{html}"
            );
            assert!(!html.contains("<img"), "{html}");
        }
        // A link to an image is a link.
        assert!(!with_files("[a](attachment:shot)").contains("<img"));
        let html =
            with_files("![gone](attachment:other) [](attachment:more) `![](attachment:shot)`");
        assert_eq!(html.matches("class=\"missing\"").count(), 2, "{html}");
        assert!(!html.contains("<img"), "{html}");
        // Where there are no files, it is a link like any other, which leads nowhere.
        assert!(
            !markdown(English, "![a](attachment:shot)")
                .into_string()
                .contains("<img")
        );
    }

    #[test]
    fn images_from_elsewhere_are_never_shown() {
        for source in [
            "![a](https://evil.example/x.png)",
            "![a](/w/loja/files/shot)",
            "![a](/w/casa/files/shot)",
            "<img src=/w/casa/files/shot>",
            "![a](attachment:../../loja/files/shot)",
            "![<img src=https://evil.example/x.png>](attachment:nope)",
            "[![a](https://evil.example/x.png)](attachment:shot)",
        ] {
            let html = with_files(source);
            assert!(!html.contains("<img"), "{source}: {html}");
        }
        let html = with_files("![\" onerror=\"x](attachment:shot)");
        assert!(html.contains("alt=\"&quot; onerror=&quot;x\""), "{html}");
        let html = with_files("[![a](attachment:shot)](https://example.com)");
        assert_eq!(html.matches("<a ").count(), 1, "{html}");
        assert!(html.contains("<img"), "{html}");
    }

    #[test]
    fn links_to_pages_are_sanitized() {
        let html = with_pages(
            "[[javascript:alert(1)]] [[<script>x</script>]] [[\" onclick=x|<img src=x>]] \
             [[a|<script>y</script>]] [[a|![p](https://evil.example/x.png)]] \
             <span class=\"missing board\">z</span> [l](javascript:alert(1))",
        );
        for bad in [
            "<script",
            "<img",
            " onclick=x>",
            "href=\"javascript",
            "board\">z",
        ] {
            assert!(!html.contains(bad), "{bad} in {html}");
        }
        assert!(html.contains("&lt;script&gt;y"), "{html}");
    }

    fn html(source: &str) -> String {
        markdown(English, source).into_string()
    }

    #[test]
    fn code_has_colours_and_a_button() {
        let shown = html("```rust\nlet a = \"<b>\"; // no\n```");
        for part in [
            r#"<span class="k">let</span>"#,
            r#"<span class="s">"&lt;b&gt;"</span>"#,
            r#"<span class="c">// no"#,
            r#"data-done="Copied""#,
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        for name in [
            "sh",
            "bash",
            "js",
            "ts",
            "tsx",
            "jsx",
            "json",
            "yaml",
            "yml",
            "toml",
            "py",
            "python",
            "go",
            "java",
            "kotlin",
            "swift",
            "c",
            "cpp",
            "cs",
            "rb",
            "php",
            "sql",
            "html",
            "css",
            "scss",
            "xml",
            "diff",
            "dockerfile",
            "makefile",
            "nginx",
            "ini",
            "lua",
            "graphql",
            "vue",
            "svelte",
            "elixir",
        ] {
            assert!(super::code::knows(name), "{name}");
        }
        // One nobody knows, and one too long to colour, are shown as they are.
        assert!(html("```klingon\nlet <x>\n```").contains("<code>let &lt;x&gt;\n</code>"));
        let long = html(&format!("```rust\n{}\n```", "let a = 1; ".repeat(500)));
        assert!(!long.contains("class=\"k\""));
    }

    #[test]
    fn long_code_folds() {
        let code = |lines: usize| html(&format!("```\n{}```", "x\n".repeat(lines)));
        assert!(!code(45).contains("<details"));
        let long = code(46);
        assert!(long.contains("Show all 46 lines"), "{long}");
        assert_eq!(long.matches("x\n").count(), 46);
    }

    #[test]
    fn a_few_tags_are_html_and_only_bare() {
        let shown = html(
            "a<br>b<BR/> <kbd>Ctrl</kbd> H<sub>2</sub>O\n\n<details>\n<summary>More</summary>\n\n- **in**\n\n</details>\n\nafter",
        );
        for part in [
            "a<br>b<br> <kbd>Ctrl</kbd> H<sub>2</sub>O",
            "<summary>More</summary>",
            "<strong>in</strong>",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        assert!(shown.find("</details>") < shown.find("after"), "{shown}");
        let shown = html(
            "<kbd onclick=x>a</kbd> <details open>\n<u>b</u> `<br>`\n\n</div><details><summary>x",
        );
        for part in [
            "&lt;kbd onclick=x&gt;",
            "&lt;details open&gt;",
            "&lt;u&gt;",
            "<code>&lt;br&gt;",
            "&lt;/div&gt;",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        assert!(shown.ends_with("</details></div>"), "{shown}");
    }

    #[test]
    fn what_folds_keeps_its_id_when_the_text_changes() {
        let ids = |source: &str| -> Vec<String> {
            let shown = html(source);
            let ids = shown.split("<details").skip(1).map(|rest| {
                let id = rest.strip_prefix(" id=\"").expect("an id");
                id.split('"').next().unwrap().to_owned()
            });
            ids.collect()
        };
        let fold = |summary: &str, body: &str| {
            format!("<details>\n<summary>{summary}</summary>\n\n{body}\n\n</details>\n\n")
        };
        let steps = fold("Steps", &fold("More **here**", "One."));
        let before = ids(&steps);
        assert_eq!(before.len(), 2);
        assert_ne!(before[0], before[1]);
        // More in it, another in it, one that says something else before it, and others after it.
        let more = fold(
            "Steps",
            &format!(
                "{}{}",
                fold("First", "x"),
                fold("More **here**", "One. Two.")
            ),
        );
        let after = ids(&format!(
            "{}{more}{}Text",
            fold("New", "a"),
            fold("Steps", "b")
        ));
        assert_eq!((&after[1], &after[3]), (&before[0], &before[1]));
        assert_eq!(after[4], format!("{}:2", before[0]));
        // The same words are often under each heading: of a day, the newest first.
        let day = |name: &str| format!("## {name}\n\n{}", fold("Log", "x"));
        let old = ids(&day("Monday"));
        assert_eq!(
            ids(&format!("{}{}", day("Tuesday"), day("Monday")))[1],
            old[0]
        );
        let all: std::collections::HashSet<_> = after.iter().collect();
        assert_eq!(all.len(), after.len());
        // Written on one line, or without a summary.
        assert_eq!(
            ids("a <details><summary>b</summary>c</details> <DETAILS>d").len(),
            2
        );
    }

    #[test]
    fn formulas_are_drawn_and_money_is_not() {
        for source in ["$x^2$", "$$\\frac{a}{b}$$", "```math\n\\sqrt{x}\n```"] {
            assert!(html(source).contains("<math"), "{source}: {}", html(source));
        }
        for source in ["$5 and $10", "from $5-$10", "$HOME/bin:$PATH", "`$x$`"] {
            let shown = html(source);
            assert!(!shown.contains("<math"), "{source}: {shown}");
            assert!(
                shown.contains(source.trim_matches('`')),
                "{source}: {shown}"
            );
        }
        assert!(html(r"$\frac{a}$").contains("class=\"broken\""));
        assert!(
            html(r"$$\begin{aligned} a &= b \\ c &= d \end{aligned}$$").contains("class=\"end")
        );
        let cases = html(r"$$\begin{cases} 1 & x>0 \\ 0 & x \le 0 \end{cases}$$");
        assert_eq!(cases.matches("apart").count(), 2, "{cases}");
    }

    /// The table of what is money is in `service::wiki::formulas`.
    #[test]
    fn a_price_shows_as_it_was_written_with_its_marks() {
        let shown = html("Costs **$5** (**R$ 25**), see [it](https://e.example)");
        for part in [
            "<strong>$5</strong>",
            "<strong>R$ 25</strong>",
            "href=\"https://e.example",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        assert_eq!(html("De $5 a US$ 10").matches("De $5 a US$ 10").count(), 1);
        // A page's name is taken as it is.
        let shown = markdown_with_pages(English, "[[$5 (R$ 25)]] and $5 (R$ 25)", |_| None);
        assert!(!shown.into_string().contains('\\'));
    }

    #[test]
    fn a_price_in_a_heading_is_in_the_outline_as_it_was_written() {
        let source = "# De $5 a US$ 10\n\nx $1 (R$ 5)\n\n## Then **$5** (**R$ 25**)\n\ny";
        let outline = crate::service::wiki::text::outline(source);
        let headings: Vec<_> = outline.iter().map(|one| one.heading.as_str()).collect();
        assert_eq!(headings, ["De $5 a US$ 10", "Then $5 (R$ 25)"]);
        let (_, section) = crate::service::wiki::text::section(source, "then-5-r-25").unwrap();
        assert_eq!(section.trim(), "y");
        assert!(
            html(source).contains("id=\"then-5-r-25\""),
            "{}",
            html(source)
        );
    }

    #[test]
    fn a_formula_brings_nothing_of_its_own() {
        for source in [
            r"$\href{javascript:alert(1)}{x}$",
            r"$\url{javascript:alert(1)}$",
            r"$\text{<script>alert(1)</script><img src=x>}$",
            r#"$\class{viewer}{x} \style{color:red}{x} \includegraphics{https://evil.example/x.png}$"#,
            r"$\color{red}{x}$ $\colorbox{red}{x}$",
        ] {
            let shown = html(source);
            for bad in ["<script", "<img", "href=\"javascript", "style=", "viewer\""] {
                assert!(!shown.contains(bad), "{bad} in {shown}");
            }
        }
    }

    #[test]
    fn a_hostile_formula_ends() {
        let much = |piece: &str| format!("$$ {} $$", piece.repeat(3_900 / piece.len()));
        // On a thread with as little room as one that serves a request.
        let sources = [
            much("{"),
            much("\\sqrt"),
            much("\\frac"),
            much("x^{"),
            much("\\left("),
            much("\\sqrt "),
            much("\\hat x"),
            much("\\begin{matrix}"),
            much("\\text{"),
            much("\\mathbf "),
            much("\\frac1"),
            much("\\frac 1 "),
            much("\\sqrt[2]"),
            much("x_"),
            much("\\frac 1 "),
            much("\\sqrt[2]"),
            much("x_"),
            "$$\\def\\a{\\a\\a}\\a$$".into(),
            "$$\\newcommand\\a{xx}\\newcommand\\b{\\a\\a}\\newcommand\\c{\\b\\b}\\c$$".into(),
        ];
        let draw = move || sources.iter().map(|source| html(source).len()).max();
        let thread = std::thread::Builder::new().stack_size(2 << 20);
        assert!(thread.spawn(draw).unwrap().join().unwrap() < Some(2_000_000));
    }

    #[test]
    fn alerts_have_a_title() {
        let shown = html("> [!WARNING]\n> Mind *this*.\n\n> [!OTHER]\n> x");
        assert!(
            shown.contains(r#"<div class="alert warning"><p class="alert-title">Warning</p>"#),
            "{shown}"
        );
        assert!(shown.contains("[!OTHER]"), "{shown}");
        assert_eq!(shown.matches("<blockquote").count(), 1, "{shown}");
    }

    #[test]
    fn footnotes_go_last_and_lead_back() {
        let shown = html(
            "[^b]: Second **note**\n\nOne[^a], two[^b], one again[^a], none[^c].\n\n[^a]: First, see[^d]\n\n[^d]: Third",
        );
        for part in [
            r##"<sup><a name="fnref:1" href="#fn:1""##,
            r##"<li><a name="fn:2""##,
            "<strong>note</strong>",
            "[^c]",
            r##"href="#fnref:3" aria-label="Back to the text""##,
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        assert_eq!(shown.matches("fnref:1\"").count(), 2, "{shown}");
        assert!(shown.find("again") < shown.find("First, see"), "{shown}");
    }

    #[test]
    fn a_footnote_that_nothing_leads_to_is_not_lost() {
        let shown = html(
            "One[^a]\n\n[^a]: First, see[^b]\n\n[^b]: Second\n\n[^c]: Third, with[^d]\n\n[^d]: Fourth\n\n[^a]: Again\n\n[^e]: [^e]",
        );
        for part in [
            "<p>[^c]: Third, with<sup",
            "<p>[^a]: Again</p>",
            "<p>[^e]: [^e]</p>",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
        assert_eq!(shown.matches("name=\"fn:").count(), 3, "{shown}");
        assert_eq!(shown.matches("Fourth").count(), 1, "{shown}");
        let many: String = (0..5_000).map(|i| format!("[^{i}]: x\n\n")).collect();
        assert_eq!(html(&many).matches("]: x</p>").count(), 5_000);
    }

    #[test]
    fn headings_have_the_address_of_the_outline() {
        let source = "# Notas É\n\n> ## Notes\n\n## Notes\n\n## Notes\n\n## Costs $5\n\n\
                      [a](#notes-2) [b](#Notas-%C3%89) [c](#gone)";
        let shown =
            markdown_of_workspace(English, source, "x-", |_| None, |_| None, "/f/", |_| None)
                .into_string();
        for heading in crate::service::wiki::text::outline(source) {
            // Those that say the same have it as a name, since it is not theirs for long.
            let kind = if heading.anchor.starts_with("notes") {
                "name"
            } else {
                "id"
            };
            let id = format!("{kind}=\"x-{}\"", heading.anchor);
            assert_eq!(shown.matches(&id).count(), 1, "{id} in {shown}");
        }
        // The one in the quote takes what is left.
        assert!(shown.contains("name=\"x-notes-3\""), "{shown}");
        for part in [
            "<a href=\"#x-notes-2\"",
            "<a href=\"#x-notas-e\"",
            "<a href=\"#gone\"",
        ] {
            assert!(shown.contains(part), "{part} in {shown}");
        }
    }

    #[test]
    fn a_diagram_is_its_text_until_it_is_drawn() {
        let shown = html("```mermaid\nflowchart TD\n A[\"<b>\"] --> B\n```");
        assert!(shown.contains(r#"class="diagram""#), "{shown}");
        assert!(
            shown.contains("A[\"&lt;b&gt;\"] --&gt; B\n</code>"),
            "{shown}"
        );
        assert!(shown.contains("rich.css"), "{shown}");
        let large = html(&format!(
            "```mermaid\nflowchart TD\n{}```",
            "A --> B\n".repeat(3_000)
        ));
        assert!(!large.contains(r#"class="diagram""#) && large.contains("too large"));
    }
}
