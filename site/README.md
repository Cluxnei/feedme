# Landing page

Static, in English at `/` and in Brazilian Portuguese at `/pt-br/`. Nothing here is part of the product's build.

```sh
python3 site/build.py --check               # into site/dist, standard library only; fails over budget
python3 -m http.server -d site/dist 8080
```

| | |
|---|---|
| `en.html`, `pt-br.html` | The text. Install commands are only in each one's quickstart |
| `style.css`, `replay.js` | The page's own. The replay works without the script |
| `build.py` | Puts it together. `BASE_URL` is the only place with the site's address |
| `capture.py`, `captured/` | The product's interface and CLI output, taken from a running feedme |
| `fonts/heading.woff2` | Schibsted Grotesk Bold with only the characters that headings use |

The budget is 30 KB for a page's HTML, CSS, JS and font, and 3 KB for JS, gzipped.

**Before launch**, check what `grep -rn VERIFY-V1 site/*.html` finds against v1, and take the interface again:

```sh
cargo build && uv run site/capture.py && python3 site/build.py --check
```

To add characters to the headings' font:

```sh
uvx --from 'fonttools[woff]' fonttools varLib.instancer assets/brand/fonts/SchibstedGrotesk.ttf wght=700 -o /tmp/bold.ttf
uvx --from 'fonttools[woff]' pyftsubset /tmp/bold.ttf --flavor=woff2 --no-hinting --layout-features=kern \
  --output-file=site/fonts/heading.woff2 \
  --text="ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789áàâãçéêíóôõúÀÁÉÊÓ .,:;?!’'-()"
```

**Publishing** is the "Landing page" workflow, run by hand, once Pages is enabled with GitHub Actions as its
source. `robots.txt` only counts at the root of a host, so on `github.io` submit the sitemap by hand.
