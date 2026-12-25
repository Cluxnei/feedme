# Site

The landing page, the guides and the press kit: https://feedme.cluxnei.dev. Static, in English at `/`, in Brazilian
Portuguese at `/pt-br/` and in Spanish at `/es/`. Nothing here is part of the product's build.

```sh
python3 site/build.py --check               # into site/dist, standard library only; fails over budget
ln -s ../../target/video site/dist/media    # the videos, if you have them; every build removes the link
python3 -m http.server -d site/dist 8080
```

| | |
|---|---|
| `en.html`, `pt-br.html`, `es.html` | The text. Install commands are only in each one's quickstart |
| `guides/` | The guides' text, `name.language.html`, and the page around it, `shell.language.html` |
| `style.css`, `guide.css`, `press.css`, `replay.js` | Styles of every page, of the guides, of the press page, and the home page's replay, which works without the script |
| `build.py` | Puts it together, with the sitemap, `robots.txt`, `llms.txt` and structured data. `BASE_URL` is the only place with the site's address, and `PAGES` the only one with titles and descriptions |
| `capture.py`, `capture_guides.py`, `captured/` | The product's interface and CLI output, taken from a running feedme |
| `self-host/`, `handoff/` | The files that the guides on self-hosting and on handing work over show |
| `press.py`, `press/`, `posters/` | The press kit's PNGs, and light pictures of them and of the videos for the pages |
| `og.py`, `og/` | The image of each page when its link is shared |
| `fonts/heading.woff2` | Schibsted Grotesk Black with only the characters that headings use. What the home page shows of the product has a font of its own, `captured/app.woff2`, which `capture.py` makes with the characters that are there |

The budget is 30 KB for a page's HTML, CSS, JS and font, and 3 KB for JS, gzipped; and 32 KB for the poster of the
home page's video.

It shares its host with the app, whose addresses are a list in [feedme.conf](../deploy/nginx/feedme.conf): `build.py`
refuses a page with one of those names. The policy (CSP) for all pages is there too, so what it does not allow needs a
change on the server as well.

**The languages** are `LANGUAGES` in `build.py`, and every page is in all of them: the build stops at one that lacks its
words, its text, a heading or its image. `shows` is the language of the product in a page's pictures and terminals, and
`films` that of its videos. They are apart because the videos are on the server: a new language's pages have the English
ones, and say so, until the server has its own. The words that Spanish uses are in [brand.md](../docs/brand.md#spanish).

When the product's look or the CLI's output changes, take the interface again:

```sh
cargo build && uv run site/capture.py && python3 site/capture_guides.py && uv run site/press.py screenshots
python3 site/build.py --check
```

In this order, as `capture.py` empties `captured/`, where the guides' output is as well. Each of the three also takes the
path of a feedme to use, one that cargo built: a release's binary is static, and does not obey the story's clock. The
browser says some words of its own, as in the button that chooses a file, and has them in Portuguese and Spanish only
with Debian's `chromium-l10n`.

**The videos** are not in git. [record.py](../scripts/video/README.md) films them, and the server has them in `media/`,
under the names that `VIDEOS` in `build.py` gives them. After filming: their lengths in
`VIDEOS`, `uv run site/press.py posters target/video`, and the files on the server
([The site](../docs/operations.md#the-site)) before the site that names them. Browsers and Cloudflare keep a video for 30
days by its address, so each address ends in `?v=` and the first 8 characters of the file's SHA-256. `press.py posters`
writes these in `VIDEOS`, as `version`, and says which were old: run it on the very files that go to the server. After a
change of the brand, `uv run site/press.py logos`.

**A guide** is worth reading by someone who never installs feedme, and shows only what was run. To add one: a line in
`PAGES`, its text in every language, and `uv run site/og.py`, which a changed title also needs. In the text,
`{{page:name}}` is the address of another guide, `{{run:name}}` what `capture_guides.py` recorded, `{{file:path}}`
a file of this folder, and `{{skill:name}}` the text of one of the [skills](../skills), which is never copied here. Say when it was checked, and move `changed` when what it says changes. What the comparison
says of other projects comes from their own documentation: check it again before moving its date.

To add characters to the headings' font:

```sh
uvx --from 'fonttools[woff]' fonttools varLib.instancer assets/brand/fonts/SchibstedGrotesk.ttf wght=900 -o /tmp/black.ttf
uvx --from 'fonttools[woff]' pyftsubset /tmp/black.ttf --flavor=woff2 --no-hinting --layout-features=kern \
  --output-file=site/fonts/heading.woff2 \
  --text="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789áàâãçéêíñóôõúüÀÁÉÊÍÑÓÚ .,:;?!¿¡’'-()"
```

**Publishing** is part of a release, which builds `feedme-site.tar.gz` (`scripts/build-site.sh`), and then
`feedme-ctl site` on the server: [The site](../docs/operations.md#the-site). GitHub Pages, where the site was before,
only redirects: `build.py --moved`, and the workflow *Redirects from GitHub Pages*.
