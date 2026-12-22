use maud::{Html, html};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::Sample;

/// Renders markdown written by anyone, agents included, as safe HTML.
///
/// Raw HTML shows as text. An image becomes a link to it: loading it would let whoever wrote the
/// text learn who reads it. The result is sanitized all the same.
pub fn markdown(source: &str) -> Html {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let events = Parser::new_ext(source, options).map(|event| match event {
        Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
        Event::Start(Tag::Image {
            link_type,
            dest_url,
            title,
            id,
        }) => Event::Start(Tag::Link {
            link_type,
            dest_url,
            title,
            id,
        }),
        Event::End(TagEnd::Image) => Event::End(TagEnd::Link),
        other => other,
    });
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events);
    let clean = ammonia::Builder::default()
        .add_tags(["input"])
        .add_tag_attributes("input", ["checked", "disabled"])
        .add_tag_attribute_values("input", "type", ["checkbox"])
        .rm_tags(["img"])
        .link_rel(Some("noopener noreferrer nofollow"))
        .clean(&html)
        .to_string();
    html! { div.markdown { (Html::from_already_escaped(clean)) } }
}

const SAMPLE: &str = "\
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

pub fn samples() -> Vec<Sample> {
    vec![("Markdown", markdown(SAMPLE))]
}

#[cfg(test)]
mod tests {
    use super::markdown;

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
}
