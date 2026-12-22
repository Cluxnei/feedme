use maud::{Html, html};
use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd};

use super::Sample;
use crate::Language;
use crate::service::wiki::text::OPTIONS;

/// Renders markdown written by anyone, agents included, as safe HTML.
///
/// Raw HTML shows as text. An image becomes a link to it: loading it would let whoever wrote the
/// text learn who reads it. The result is sanitized all the same.
pub fn markdown(source: &str) -> Html {
    render(source, OPTIONS - Options::ENABLE_WIKILINKS, "", |_| None)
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
    render(source, OPTIONS, missing, page)
}

/// `missing` opens what marks a link to a page that does not exist.
fn render(
    source: &str,
    options: Options,
    missing: &str,
    page: impl Fn(&str) -> Option<PageLink>,
) -> Html {
    let mut events = Vec::new();
    // What closes each open link. A `[[name]]` may close as something else.
    let mut open = Vec::new();
    let mut parser = Parser::new_ext(source, options);
    while let Some(event) = parser.next() {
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
            other => events.push(other),
        }
    }
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events.into_iter());
    let clean = ammonia::Builder::default()
        .add_tags(["input"])
        .add_tag_attributes("input", ["checked", "disabled"])
        .add_tag_attribute_values("input", "type", ["checkbox"])
        .add_allowed_classes("span", ["missing"])
        .rm_tags(["img"])
        .link_rel(Some("noopener noreferrer nofollow"))
        .clean(&html)
        .to_string();
    html! { div.markdown { (Html::from_already_escaped(clean)) } }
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
    vec![
        ("Markdown", markdown(lang.pick(SAMPLE, SAMPLE_PORTUGUESE))),
        (
            lang.pick("Links between pages", "Links entre páginas"),
            markdown_with_pages(lang, links, page),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::{PageLink, markdown, markdown_with_pages};
    use crate::Language::English;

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
