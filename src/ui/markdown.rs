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
    // What closes each open link. A `[[name]]` may close as something else.
    let mut open = Vec::new();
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
                    open.push(end);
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
                events.push(Event::Start(link(dest_url, title)));
                open.push(Event::End(TagEnd::Link));
            }
            Event::End(TagEnd::Link | TagEnd::Image) => events.extend(open.pop()),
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
    pulldown_cmark::html::push_html(&mut html, events.into_iter());
    let base = files.map(|files| files.base.to_owned());
    let clean = ammonia::Builder::default()
        .add_tags(["input"])
        .add_tag_attributes("input", ["checked", "disabled"])
        .add_tag_attribute_values("input", "type", ["checkbox"])
        .add_allowed_classes("span", ["missing"])
        .add_tag_attributes("img", ["loading"])
        .add_tag_attributes("a", ["data-image", "aria-label"])
        .add_allowed_classes("a", ["cited", "done"])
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
