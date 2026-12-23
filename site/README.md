# Site

The landing page, the guides and the press kit: https://feedme.cluxnei.dev. Static, in English at `/` and in Brazilian Portuguese at `/pt-br/`. Nothing here is part of the product's build.

```sh
python3 site/build.py --check               # into site/dist, standard library only; fails over budget
ln -s ../../target/video site/dist/media    # the videos, if you have them; every build removes the link
python3 -m http.server -d site/dist 8080
```

| | |
|---|---|
| `en.html`, `pt-br.html` | The text. Install commands are only in each one's quickstart |
| `guides/` | The guides' text, `name.language.html`, and the page around it, `shell.language.html` |
| `style.css`, `guide.css`, `press.css`, `replay.js` | Styles of every page, of the guides, of the press page, and the home page's replay, which works without the script |
| `build.py` | Puts it together, with the sitemap, `robots.txt`, `llms.txt` and structured data. `BASE_URL` is the only place with the site's address, and `PAGES` the only one with titles and descriptions |
| `capture.py`, `capture_guides.py`, `captured/` | The product's interface and CLI output, taken from a running feedme |
| `self-host/`, `handoff/` | The files that the guides on self-hosting and on handing work over show |
| `press.py`, `press/`, `posters/` | The press kit's PNGs, and light pictures of them and of the videos for the pages |
| `og.py`, `og/` | The image of each page when its link is shared |
| `fonts/heading.woff2` | Schibsted Grotesk Bold with only the characters that headings use |

The budget is 30 KB for a page's HTML, CSS, JS and font, and 3 KB for JS, gzipped; and 32 KB for the poster of the
home page's video.

It shares its host with the app, whose addresses are a list in [feedme.conf](../deploy/nginx/feedme.conf): `build.py`
refuses a page with one of those names. The policy (CSP) for all pages is there too, so what it does not allow needs a
change on the server as well.

When the product's look or the CLI's output changes, take the interface again:

```sh
cargo build && uv run site/capture.py && python3 site/capture_guides.py && uv run site/press.py screenshots
python3 site/build.py --check
```

**The videos** are not in git. [record.py](../scripts/video/README.md) films them, and the server has them in `media/`,
under the names that `VIDEOS` in `build.py` gives them. After filming: `uv run site/press.py posters target/video`, their
lengths in `VIDEOS`, and the files on the server ([The site](../docs/operations.md#the-site)). After a change of the
brand, `uv run site/press.py logos`.

**A guide** is worth reading by someone who never installs feedme, and shows only what was run. To add one: a line in
`PAGES`, its text in both languages, and `uv run site/og.py`, which a changed title also needs. In the text,
`{{page:name}}` is the address of another guide, `{{run:name}}` what `capture_guides.py` recorded, `{{file:path}}`
a file of this folder, and `{{skill:name}}` the text of one of the [skills](../skills), which is never copied here. Say when it was checked, and move `changed` when what it says changes. What the comparison
says of other projects comes from their own documentation: check it again before moving its date.

To add characters to the headings' font:

```sh
uvx --from 'fonttools[woff]' fonttools varLib.instancer assets/brand/fonts/SchibstedGrotesk.ttf wght=700 -o /tmp/bold.ttf
uvx --from 'fonttools[woff]' pyftsubset /tmp/bold.ttf --flavor=woff2 --no-hinting --layout-features=kern \
  --output-file=site/fonts/heading.woff2 \
  --text="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789áàâãçéêíóôõúÀÁÉÊÓ .,:;?!’'-()"
```

**Publishing** is part of a release, which builds `feedme-site.tar.gz` (`scripts/build-site.sh`), and then
`feedme-ctl site` on the server: [The site](../docs/operations.md#the-site). GitHub Pages, where the site was before,
only redirects: `build.py --moved`, and the workflow *Redirects from GitHub Pages*.
