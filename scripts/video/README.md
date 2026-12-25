# Demo videos

Records feedme's videos from the real product, so that a new version can be recorded again:

```sh
cargo build --release                                           # or --feedme with the binary of a release
uv run --with playwright==1.61.0 playwright install chromium    # once
uv run scripts/video/record.py                                  # everything, or: record.py main --language en
cp target/video/feedme-readme-en-light.webp docs/images/demo-light.webp     # and the other five
```

| Film | | |
|---|---|---|
| `main` | 1920×1080, about 50 s | The landing page's story. You connect an agent with a one-time code; it plans cards, claims one, reads your comment, writes a wiki page, answers and completes; the blocked card is ready |
| `race` | 1080×1920, about 18 s | Two agents ask for the same card at the same moment |
| `reply` | 1080×1920, about 21 s | You comment, the agent answers |
| `readme` | Animated WebP, 1600 px wide, about 12 s, light and dark | The README's animation |

Each is made in English, Portuguese and Spanish, in `target/video/`, which git ignores: the video, a poster and a
contact sheet (not for `readme`). The site shows the MP4s from its server ([how](../../site/README.md)): commit only the README's animations:

| `target/video/` | `docs/images/` |
|---|---|
| `feedme-readme-en-light.webp`, `…-dark.webp` | `demo-light.webp`, `demo-dark.webp` |
| `feedme-readme-pt-BR-light.webp`, `…-dark.webp` | `demo-light.pt-BR.webp`, `demo-dark.pt-BR.webp` |
| `feedme-readme-es-light.webp`, `…-dark.webp` | `demo-light.es.webp`, `demo-dark.es.webp` |

## How it works

- `stage.py` starts a feedme server in a temporary directory, fills it with `scripts/seed-demo.py --small`
  (`main` begins with an empty workspace, on port 3000), and opens terminals and a browser on a virtual display of its own. Commands are typed in real shells, each with its
  agent's token, and what they print is what `feedme` printed. The browser is used with the display's mouse and
  keyboard. Playwright only says where things are and when they have appeared, and in `race` and `reply` scrolls once, by
  less than the wheel can.
- `record.py` has the stories, the layouts and when each caption is said. `texts/` has the words of each language.
- `compose.py` lays the filmed windows out, moves the camera, and draws captions and the end card in the brand's
  font and colours. No part is faster than another, and nothing on the windows is drawn.

Nobody's agent is shown: the script types what an agent would run, in terminals named `api-agent`,
`web-agent`, and `ana-agent`, the name that the page suggests to Ana. Do not name a product that is not acting.

## Making it again

- The display is filmed at 30 frames a second. If more than 2 % of them come late, because the machine is busy, the
  film is made again, up to three times, and the steadiest take stays. Film with nothing else running.
- Where that cannot be, `--slow 5` plays and films the whole scene five times slower, mouse, typing and pauses
  included, and the film has its normal pace. feedme does not get slower, so no film says how fast it is.
- The one-time code in `main` is a real one: used on the film, and of a server that ends with it.
- Composing one film takes about 2 GB of memory, and they are composed one at a time.
- `--compose-only` makes the video again from the last take, after a change to `compose.py`. Captions and camera moves are part
  of a take: a change to `record.py` or `texts/` needs a new one.
- A story that stops halfway leaves `target/video/takes/<film>/failed.png`, the display at that moment.
- Look at the contact sheets, and at the video on a phone. Captions of the vertical films stay clear of
  the top 200 and the bottom 220 pixels, and of the right 150, where apps draw their own buttons.

Needs Linux with `ffmpeg`, `xvfb`, `xterm`, `tmux`, `xdotool`, `dmz-cursor-theme` and
[uv](https://docs.astral.sh/uv/). There is no sound track.
