use maud::{Html, html};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd, TextMergeStream};

use super::Sample;
use crate::Language;
use crate::service::attachments::SCHEME;
use crate::service::board::mentions::keys_in;
use crate::service::wiki::text::OPTIONS;

/// Renders markdown written by anyone, agents included, as safe HTML.
///
/// Raw HTML shows as text. An image becomes a link to it: loading it would let whoever wrote the
/// text learn who reads it. Only an attached file is shown in place, by `markdown_of_workspace`. The
/// result is sanitized all the same.
pub fn markdown(source: &str) -> Html {
    render(
        source,
        OPTIONS - Options::ENABLE_WIKILINKS,
        "",
        |_| None,
        |_| None,
        None,
    )
}

/// Where a `[[name]]` leads.
pub struct PageLink {
    pub href: String,
    pub title: String,
}

/// `markdown` with `[[name]]` and `[[name|text]]` as links to the pages that `page` finds. Without
/// a text, a link says the page's title. One to a page that does not exist is marked.
pub fn markdown_with_pages(
    lang: Language,
    source: &str,
    page: impl Fn(&str) -> Option<PageLink>,
) -> Html {
    let missing = lang.pick(
        r#"<span class="missing" title="This page does not exist">"#,
        r#"<span class="missing" title="Esta página não existe">"#,
    );
    render(source, OPTIONS, missing, page, |_| None, None)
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
/// are under `base`, and an image from anywhere else is never shown.
pub fn markdown_of_workspace(
    lang: Language,
    source: &str,
    page: impl Fn(&str) -> Option<PageLink>,
    card: impl Fn(&str) -> Option<CitedCard>,
    base: &str,
    file: impl Fn(&str) -> Option<FileLink>,
) -> Html {
    let missing_page = lang.pick(
        r#"<span class="missing" title="This page does not exist">"#,
        r#"<span class="missing" title="Esta página não existe">"#,
    );
    let missing = lang.pick("This file does not exist", "Este arquivo não existe");
    let files = Files {
        base,
        missing,
        find: &file,
    };
    render(source, OPTIONS, missing_page, page, card, Some(files))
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

/// `missing` opens what marks a link to a page that does not exist.
fn render(
    source: &str,
    options: Options,
    missing: &str,
    page: impl Fn(&str) -> Option<PageLink>,
    card: impl Fn(&str) -> Option<CitedCard>,
    files: Option<Files>,
) -> Html {
    let mut events = Vec::new();
    // The open links and images.
    let mut open: Vec<Open> = Vec::new();
    let mut in_code = false;
    // Whole pieces of text, or a key could be in two.
    let mut parser = TextMergeStream::new(Parser::new_ext(source, options));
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
            Event::Html(text) | Event::InlineHtml(text) => events.push(Event::Text(text)),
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
                let (start, end, title) = match page(&name) {
                    Some(PageLink { href, title }) => {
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
            Event::Text(text) if open.is_empty() && !in_code => cite(text, &card, &mut events),
            Event::Start(Tag::CodeBlock(_)) | Event::End(TagEnd::CodeBlock) => {
                in_code = !in_code;
                events.push(event);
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
    let clean = ammonia::Builder::default()
        .add_tags(["input"])
        .add_tag_attributes("input", ["checked", "disabled"])
        .add_tag_attribute_values("input", "type", ["checkbox"])
        .add_allowed_classes("span", ["missing"])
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
    html! { div.markdown { (Html::from_already_escaped(clean)) } }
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
            Event::Text(part) | Event::Code(part) | Event::InlineHtml(part) => text += &part,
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

> The token is shown once.

```sh
docker run -v feedme:/data -p 3000:3000 feedme
```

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

> O token aparece uma única vez.

```sh
docker run -v feedme:/data -p 3000:3000 feedme
```

| Papel | Pode |
|---|---|
| leitor | ler |
| membro | ler e mudar conteúdo |
";

pub fn samples(lang: Language) -> Vec<Sample> {
    let page = |name: &str| {
        (name == "auth").then(|| PageLink {
            href: "#".into(),
            title: lang.pick("Authentication", "Autenticação").into(),
        })
    };
    let links = lang.pick(
        "See [[auth]], [[auth|how to log in]] and [[limits]].",
        "Veja [[auth]], [[auth|como entrar]] e [[limites]].",
    );
    let card = |key: &str| {
        let (done, state) = match key {
            "FM-12" => (false, lang.pick("In progress", "Em andamento")),
            "FM-9" => (true, lang.pick("Done", "Feito")),
            _ => return None,
        };
        let title = lang.pick("Limit login attempts", "Limitar tentativas de login");
        Some(CitedCard {
            href: "#".into(),
            label: format!("{key} {title} — {state}"),
            done,
        })
    };
    let cards = lang.pick(
        "Goes on from FM-9, and waits for FM-12. There is no FM-99.",
        "Continua o FM-9 e espera o FM-12. Não existe FM-99.",
    );
    vec![
        ("Markdown", markdown(lang.pick(SAMPLE, SAMPLE_PORTUGUESE))),
        (
            lang.pick("Links between pages", "Links entre páginas"),
            markdown_with_pages(lang, links, page),
        ),
        (
            lang.pick("Cards in a text", "Cards em um texto"),
            markdown_of_workspace(lang, cards, page, card, "", |_| None),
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
            let html = markdown(source).into_string();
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
            let html = markdown(source).into_string();
            assert!(!html.contains("<a"), "{source}: {html}");
        }
        // Not twice.
        let html = markdown("[https://a.example](https://b.example)").into_string();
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
            let html = markdown(source).into_string();
            let link = format!(
                r#"<p><a href="{address}" rel="noopener noreferrer nofollow">{text}</a></p>"#
            );
            assert!(html.contains(&link), "{source}: {html}");
        }
    }

    #[test]
    fn a_table_keeps_its_alignment() {
        let html = markdown("| a | b | c |\n|:--|:-:|--:|\n| 1 | 2 | 3 |").into_string();
        for cell in [
            r#"<th align="center">b"#,
            r#"<td align="left">1"#,
            r#"<td align="right">3"#,
        ] {
            assert!(html.contains(cell), "{cell} in {html}");
        }
        assert!(!html.contains("style"), "{html}");
        let html = markdown("` style=\"text-align: left\">`").into_string();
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
        // Elsewhere, there are no pages to link to.
        assert!(markdown("[[a]]").into_string().contains("[[a]]"));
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
        markdown_of_workspace(English, source, |_| None, card, "/w/casa/files/", file).into_string()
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
        assert!(!markdown("CAS-4").into_string().contains("<a"));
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
            !markdown("![a](attachment:shot)")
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
}
