# Site

The landing page and the guides. Static, in English at `/` and in Brazilian Portuguese at `/pt-br/`. Nothing here is part of the product's build.

```sh
python3 site/build.py --check               # into site/dist, standard library only; fails over budget
python3 -m http.server -d site/dist 8080
```

| | |
|---|---|
| `en.html`, `pt-br.html` | The text. Install commands are only in each one's quickstart |
| `guides/` | The guides' text, `name.language.html`, and the page around it, `shell.language.html` |
| `404.html` | For any address that does not exist, in both languages |
| `style.css`, `guide.css`, `replay.js` | Styles of every page, of the guides, and the home page's replay, which works without the script |
| `build.py` | Puts it together, with the sitemap, `robots.txt`, `llms.txt` and structured data. `BASE_URL` is the only place with the site's address, and `PAGES` the only one with titles and descriptions |
| `capture.py`, `capture_guides.py`, `captured/` | The product's interface and CLI output, taken from a running feedme |
| `self-host/` | The two files that the self-hosting guide shows |
| `og.py`, `og/` | The image of each page when its link is shared |
| `fonts/heading.woff2` | Schibsted Grotesk Bold with only the characters that headings use |

The budget is 30 KB for a page's HTML, CSS, JS and font, and 3 KB for JS, gzipped.

When the product's look or the CLI's output changes, take the interface again:

```sh
cargo build && uv run site/capture.py && python3 site/capture_guides.py && python3 site/build.py --check
```

**A guide** is worth reading by someone who never installs feedme, and shows only what was run. To add one: a line in
`PAGES`, its text in both languages, and `uv run site/og.py`, which a changed title also needs. In the text,
`{{page:name}}` is the address of another guide, `{{run:name}}` what `capture_guides.py` recorded, and `{{file:path}}`
a file of this folder. Say when it was checked, and move `changed` when what it says changes. What the comparison
says of other projects comes from their own documentation: check it again before moving its date.

To add characters to the headings' font:

```sh
uvx --from 'fonttools[woff]' fonttools varLib.instancer assets/brand/fonts/SchibstedGrotesk.ttf wght=700 -o /tmp/bold.ttf
uvx --from 'fonttools[woff]' pyftsubset /tmp/bold.ttf --flavor=woff2 --no-hinting --layout-features=kern \
  --output-file=site/fonts/heading.woff2 \
  --text="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789áàâãçéêíóôõúÀÁÉÊÓ .,:;?!’'-()"
```

**Publishing** is the "Landing page" workflow, run by hand, once Pages is enabled with GitHub Actions as its
source. `robots.txt` only counts at the root of a host, so on `github.io` submit the sitemap by hand.
