#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==13.0.0", "playwright==1.61.0"]
# ///
"""Records feedme's demo videos from the real product. README.md has what it needs and what it makes."""

import argparse
import importlib
import pickle
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

sys.dont_write_bytecode = True

from playwright.sync_api import sync_playwright  # noqa: E402

from compose import FADE, Artist, Edit, Mp4, Webp, compose, contact_sheet  # noqa: E402
from stage import FPS, ROOT, Stage, clock  # noqa: E402

OUT = ROOT / "target/video"
STEADY = 0.02  # More frames than this coming late, on a busy machine, and the film is made again.
MAIN_AGENT = "ana-agent"  # The name that the page suggests to Ana.
TEXTS = {"en": "texts.en", "pt-BR": "texts.pt_br", "es": "texts.es"}


@dataclass
class Window:
    name: str
    frame: tuple  # On the finished frame, title included.
    title: str
    agent: bool
    bar: int
    inset: int = 0
    source: tuple = None  # On the display.

    @property
    def flush(self):
        return not self.inset

    @property
    def place(self):
        return (self.frame[0] + self.inset, self.frame[1] + self.bar + self.inset * 0.7)

    @property
    def inside(self):
        x, y, w, h = self.frame
        return (w - 2 * self.inset, h - self.bar - round(self.inset * 1.4))


@dataclass
class Layout:
    size: tuple
    view: tuple  # What the camera moves over. The caption stays put.
    caption: tuple
    caption_font: int
    font: int
    zoom: float  # Of the page: 1 is the browser's own 100 %.
    windows: list
    scale: float = 1  # Filmed at so many times the finished size, for the camera to come closer.
    caption_align: str = "center"
    radius: int = 14
    line: float = 1.5
    closest: float = 2
    display: tuple = None


def main_layout(text):
    return Layout(
        size=(1920, 1080), view=(0, 0, 1920, 948), caption=(60, 940, 1800, 132), caption_font=48, font=24, zoom=1.12, scale=1.75, closest=1.75,
        windows=[
            Window(MAIN_AGENT, (40, 36, 740, 884), MAIN_AGENT, True, 46, 18),
            Window("browser", (804, 36, 1076, 884), text.YOU, False, 46),
        ])  # fmt: skip


def race_layout(text):
    return Layout(
        size=(1080, 1920), view=(0, 0, 1080, 1920), caption=(72, 210, 850, 190), caption_font=62, font=28, zoom=1.9, caption_align="left",
        windows=[
            Window("api-agent", (48, 420, 984, 364), "api-agent", True, 64, 20),
            Window("web-agent", (48, 800, 984, 364), "web-agent", True, 64, 20),
            Window("browser", (48, 1180, 984, 512), text.YOU, False, 64),
        ], line=2, radius=20)  # fmt: skip


def reply_layout(text):
    return Layout(
        size=(1080, 1920), view=(0, 0, 1080, 1920), caption=(72, 210, 850, 190), caption_font=62, font=31, zoom=2.3, caption_align="left",
        windows=[
            Window("browser", (48, 420, 984, 920), text.YOU, False, 64),
            Window("api-agent", (48, 1356, 984, 336), "api-agent", True, 64, 20),
        ], line=2, radius=20)  # fmt: skip


def readme_layout(text):
    return Layout(
        size=(1600, 1190), view=(0, 0, 1600, 1190), caption=(32, 0, 1536, 100), caption_font=46, font=27, zoom=2,
        windows=[
            Window("browser", (32, 104, 1536, 652), text.YOU, False, 56),
            Window("api-agent", (32, 780, 756, 378), "api-agent", True, 56, 18),
            Window("web-agent", (812, 780, 756, 378), "web-agent", True, 56, 18),
        ], line=2, radius=16)  # fmt: skip


class Take:
    """One story being filmed: the stage, and the edit that is noted down on the way."""

    def __init__(self, stage, text, edit):
        self.stage, self.text, self.edit = stage, text, edit
        self.said = None

    def say(self, words):
        """The next caption, after the last one had time to be read."""
        if self.said:
            at, last = self.said
            clock.sleep(max(0, at + 1.0 + len(last) / 17 - clock.time()))
        self.said = (clock.time(), words)
        self.edit.captions.append(self.said)

    def hold(self, seconds):
        clock.sleep(seconds)

    def look(self):
        """The camera goes back to everything."""
        self.edit.look(clock.time())

    def look_at_page(self, target=None):
        """The camera goes to the browser, in all its width: to its top, or as far down as a target needs."""
        x, y, w, h = self.window("browser").frame
        _, _, across, down = self.edit.layout.view
        tall = (w + 24) * down / across
        top = y - 12
        if target:
            _, target_y, _, target_h = self.stage.box(target)
            bottom = self.window("browser").place[1] + (target_y + target_h) / self.edit.layout.scale + 40
            top = min(max(top, bottom - tall), y + h + 12 - tall)
        self.edit.look(clock.time(), (x - 12, top, w + 24, tall))

    def window(self, name):
        return next(window for window in self.edit.layout.windows if window.name == name)


# ---- The stories ----


def set_up(stage, text, full):
    """The story's two cards, one waiting for the other."""
    stage.serve(*text.WORKSPACE)
    # Terminals have no room for all that a card may have.
    more = ("--body", text.CARD_BODY, "--labels", text.CARD_LABEL, "--priority", "high") if full else ()
    first = stage.json("lead", "card", "create", text.CARD, *more, "--top")["key"]
    second = stage.json("lead", "card", "create", text.BLOCKED, "--labels", text.BLOCKED_LABEL, "--blocked-by", first,
                        "--after", first)["key"]  # fmt: skip
    stage.keys = {"first": first, "blocked": second}
    return f"/w/{stage.workspace}/board"


def card(key):
    return f".card:has(.key:text-is('{key}'))"


def main_film(take):
    stage, text, say, page = take.stage, take.text, take.text.MAIN, take.stage.page
    agent = MAIN_AGENT
    (stage.home / agent / text.FILE).write_text(text.PAGE_BODY + "\n")
    yield
    take.say(say["open"])
    take.hold(0.5)
    stage.click("main a.button[href$='/connect']")
    page.wait_for_selector("input[name=name]")
    take.hold(0.2)
    stage.click("main button.primary")
    page.wait_for_selector(".wait")

    take.say(say["code"])
    take.look_at_page(".copy pre")
    # With the first call in sight, so is the line with the code.
    stage.bring(".wait")
    take.look_at_page(".wait")
    stage.click(".copy button", 0.6)
    take.hold(1)
    login = re.search(r"feedme login .*", page.locator(".copy pre").first.inner_text())[0].strip()

    take.say(say["arrive"])
    take.look()
    stage.type_in({agent: login}, pause=0.4, seconds=1.2)
    page.wait_for_selector(".wait.done")
    take.hold(0.8)
    stage.click("main a.button[href$='/board']")
    page.wait_for_selector(".column")

    take.say(say["plan"])
    # The workspace is new, so the keys are known: the first letters of its name.
    first, blocked = (f"{text.WORKSPACE[0][:3].upper()}-{n}" for n in (1, 2))
    stage.type_in({agent: f'feedme card create "{text.CARD}" --body "{text.CARD_BODY}"'}, pause=0.2, seconds=1.7)
    stage.type_in({agent: f'feedme card create "{text.BLOCKED}" --blocked-by {first}'}, pause=0.2, seconds=1.4)
    stage.type_in({agent: f'feedme card create "{text.OTHER}"'}, pause=0.2, seconds=1)
    stage.sees(".card", 3)
    take.hold(0.5)

    take.say(say["claim"])
    stage.type_in({agent: "feedme card claim --next"}, pause=0.3)
    page.wait_for_selector(f".card.working:has(.key:text-is('{first}'))")
    take.hold(1.3)

    take.say(say["comment"])
    stage.click(card(first) + " .card-title", 0.4)
    page.wait_for_selector(".comment-form")
    take.look_at_page(".comment-form")
    stage.click(".comment-form textarea", 0.3)
    stage.type(text.QUESTION)
    take.hold(0.3)
    stage.click(".comment-form button.primary")
    page.wait_for_selector(".comment")
    take.hold(0.8)

    take.say(say["wiki"])
    take.look()
    stage.clear(agent)
    stage.type_in({agent: f"feedme card comments {first}"}, pause=0.3)
    take.hold(0.6)
    stage.type_in({agent: f'feedme page create "{text.PAGE}" --card {first} --body-file {text.FILE}'}, pause=0.3, seconds=1.4)
    page.wait_for_selector(f"main a[href$='/{text.SLUG}']")
    take.hold(0.4)
    take.say(say["answer"])
    stage.type_in({agent: f'feedme card comment {first} --body "{text.ANSWER}"'}, pause=0.3, seconds=1.4)
    stage.sees(".comment", 2)
    link = f".comment a[href$='/{text.SLUG}']"
    take.look_at_page(link)
    stage.click(link)
    page.wait_for_url(f"**/{text.SLUG}")
    take.look_at_page()
    take.hold(2.4)

    take.look()
    stage.click("nav a[href$='/board']")
    page.wait_for_selector(card(first))
    take.say(say["done"])
    stage.type_in({agent: f"feedme card done {first}"}, pause=0.4)
    page.wait_for_selector(f".column:nth-child(3) {card(first)}")
    take.hold(0.6)
    take.say(say["ready"])
    take.look_at_page()
    stage.point(card(blocked) + " .card-title")
    take.hold(2.4)


def race_film(take):
    stage, text, say = take.stage, take.text, take.text.RACE
    first = stage.keys["first"]
    both = ("api-agent", "web-agent")
    yield
    take.say(say["same"])
    take.hold(1.4)
    stage.type_in({agent: f"feedme card claim {first}" for agent in both}, pause=1)
    stage.page.wait_for_selector(".card.working")
    take.hold(0.5)
    take.say(say["one"])
    take.hold(3.4)
    holder = stage.json("lead", "card", "show", first)["claim"]["agent"]["name"]
    other = next(agent for agent in both if agent != holder)
    if f"claimed by {holder}" not in " ".join(stage.screen(other)):
        raise RuntimeError(f"{other} was not told that {holder} has the card")
    take.say(say["next"])
    take.hold(0.7)
    stage.clear(other)
    stage.type_in({other: "feedme card claim --next"}, pause=0.7)
    stage.sees(".card.working", 2)
    take.hold(1.2)
    take.say(say["board"])
    take.hold(3.4)


def reply_film(take):
    stage, text, say = take.stage, take.text, take.text.REPLY
    first, page = stage.keys["first"], stage.page
    yield
    take.say(say["work"])
    take.hold(2)
    take.say(say["comment"])
    stage.click(".comment-form textarea", 0.3)
    stage.type(text.QUESTION)
    take.hold(0.3)
    stage.click(".comment-form button.primary")
    page.wait_for_selector(".comment")
    take.hold(0.3)
    # The page stops with the heading behind its bar. Below it there is just room for the answer and the form.
    stage.settle(".card-section:has(.comment) > h2", under=".shell")
    take.hold(0.7)
    take.say(say["read"])
    stage.type_in({"api-agent": f"feedme card comments {first}"})
    take.hold(1.5)
    stage.clear("api-agent")
    take.say(say["answer"])
    stage.type_in({"api-agent": f'feedme card comment {first} --body "{text.SHORT_ANSWER}"'})
    stage.sees(".comment", 2)
    take.hold(3.4)


def readme_film(take):
    stage, text, say = take.stage, take.text, take.text.README
    first, blocked = stage.keys["first"], stage.keys["blocked"]
    yield
    take.say(say["claim"])
    take.hold(0.6)
    stage.type_in({"api-agent": "feedme card claim --next"}, pause=0.3)
    stage.type_in({"web-agent": "feedme card claim --next"}, pause=0.3)
    take.say(say["board"])
    take.hold(1.9)
    take.say(say["blocked"])
    stage.point(card(blocked) + " .card-title", 0.6)
    take.hold(0.9)
    stage.clear("api-agent")
    stage.type_in({"api-agent": f"feedme card done {first}"}, pause=0.3)
    take.say(say["ready"])
    take.hold(2.6)


# ---- Filming ----


@dataclass
class Film:
    layout: object
    story: object
    poster: tuple  # The poster frame: so many seconds after the caption of this number, -1 for the last.
    full: bool = True  # The card has a text, a label and a priority.
    crop: tuple = None  # Instead of all the page: its width, and the elements that are shown.
    end: float = 3.5  # Seconds of the end card.
    themes: tuple = ("light",)
    sheet: dict = field(default_factory=dict)


FIRST_TWO, ALL = ([f".column:nth-child({n})" for n in numbers] for numbers in ((1, 2), (1, 2, 3)))
FILMS = {
    "main": Film(main_layout, main_film, (-1, 3), end=4, sheet={"columns": 4, "every": 3, "width": 480}),
    "race": Film(race_layout, race_film, (1, 1.5), full=False, crop=(960, FIRST_TWO), end=3, sheet={"columns": 6, "every": 2, "width": 270}),
    "reply": Film(reply_layout, reply_film, (3, 4.6), end=3, sheet={"columns": 6, "every": 2, "width": 270}),
    "readme": Film(readme_layout, readme_film, (1, 1), full=False, crop=(972, ALL), end=0, themes=("light", "dark")),
}


def label_of(name, language, theme):
    return f"{name}-{language}" + (f"-{theme}" if len(FILMS[name].themes) > 1 else "")


def film(name, language, theme, feedme):
    """Films one video, and leaves the take and its edit in target/video/takes/."""
    recipe, text = FILMS[name], importlib.import_module(TEXTS[language])
    work = OUT / "takes" / label_of(name, language, theme)
    work.mkdir(parents=True, exist_ok=True)
    layout = recipe.layout(text)
    k = layout.scale
    windows = {window.name: window for window in layout.windows}
    raw = work / "take.mov"
    with Stage(feedme, language, theme, work) as stage, sync_playwright() as playwright:
        # The main film begins before there is anything.
        board = stage.serve_new(*text.WORKSPACE) if name == "main" else set_up(stage, text, recipe.full)
        width, height = (round(side * k) for side in windows["browser"].inside)
        zoom = layout.zoom * k
        agents = [window for window in layout.windows if window.agent]
        inside = [tuple(round(side * k) for side in window.inside) for window in agents]
        page_width = round(recipe.crop[0] * zoom) if recipe.crop else width
        top = round(200 * zoom)  # The browser's own bars, which are not shown.
        stage.open_display(-(-(page_width + 40 + max(w for w, _ in inside)) // 2) * 2, max(height + top, sum(h for _, h in inside) + 40) // 2 * 2)
        y = min(top, stage.size[1] - sum(h + 20 for _, h in inside))
        for window, (w, h) in zip(agents, inside):
            window.source = stage.open_terminal(window.name, page_width + 40, y, w, h, round(layout.font * k))
            y += h + 20
        path = board
        if name == "reply":
            stage.cli("api-agent", "card", "claim", stage.keys["first"])
            path = f"/w/{stage.workspace}/cards/{stage.keys['first']}"
        x, y, _, _ = stage.open_browser(playwright, path, page_width, height, zoom)
        if recipe.crop:
            stage.leave()
            boxes = [stage.box(target) for target in recipe.crop[1]]
            left, right = min(b[0] for b in boxes), max(b[0] + b[2] for b in boxes)
            x += round((left + right - width) / 2)
            y += round(min(b[1] for b in boxes) - 12 * zoom)
        windows["browser"].source = (x, y, width, height)
        stage.page.screenshot(path=work / "page.png")

        edit = Edit(layout)
        take = Take(stage, text, edit)
        story = recipe.story(take)
        next(story)
        # What is above every window, like the browser's own bars, is not filmed.
        above = min(window.source[1] for window in layout.windows) // 2 * 2
        for window in layout.windows:
            x, y, w, h = window.source
            window.source = (x, y - above, w, h)
        layout.display = (stage.size[0], stage.size[1] - above)
        filmed_at = stage.record(raw, above)
        clock.sleep(0.5)
        try:
            for _ in story:
                pass
        except Exception:
            stage.picture(work / "failed.png")
            raise
        # The first frame is what sites show before the video plays: it has its caption already.
        start, stop = edit.captions[0][0] + FADE, clock.time()
        clock.sleep(0.2)
        late = stage.cut()
    (work / "take.pickle").write_bytes(pickle.dumps((filmed_at, edit, start, stop)))
    return late


def finish(name, language, theme, _):
    """Makes the video, its poster and its contact sheet from the last take."""
    recipe, text, label = FILMS[name], importlib.import_module(TEXTS[language]), label_of(name, language, theme)
    raw = OUT / "takes" / label / "take.mov"
    filmed_at, edit, start, stop = pickle.loads(raw.with_name("take.pickle").read_bytes())
    size = edit.layout.size
    with sync_playwright() as playwright:
        artist = Artist(playwright, theme)
        if recipe.end:
            sink, ends = Mp4(OUT / f"feedme-{label}.mp4", size), (artist.end(edit.layout, text.TAGLINE), recipe.end)
        else:
            sink, ends = Webp(OUT / f"feedme-{label}.webp"), None
        frames = []
        caption, after = recipe.poster
        poster = int((edit.captions[caption][0] + after - start) * FPS)

        def tee(frame):
            if len(frames) <= poster:
                frames.append(None)
                if len(frames) == poster:
                    frame.save(OUT / f"feedme-{label}-poster.png")
            sink(frame)

        compose(raw, filmed_at, edit, start, stop, artist, ends, tee)
        sink.close()
        artist.browser.close()
    if recipe.end:
        contact_sheet(sink.path, OUT / f"feedme-{label}-sheet.png", **recipe.sheet)
    seconds = stop - start + recipe.end
    print(f"{sink.path.relative_to(ROOT)}  {seconds:.1f} s  {sink.path.stat().st_size / 1e6:.1f} MB", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("films", nargs="*", metavar="FILM", help=f"{', '.join(FILMS)} [default: all]")
    parser.add_argument("--language", choices=TEXTS, help="[default: all]")
    parser.add_argument("--theme", choices=("light", "dark"), help="of the README's [default: both]")
    parser.add_argument("--feedme", default=ROOT / "target/release/feedme", type=lambda path: Path(path).resolve())
    parser.add_argument("--slow", type=int, default=1, metavar="N", help="on a busy machine: play and film the scene N times slower")
    parser.add_argument("--film-only", action="store_true", help="keep the take, without making the video")
    parser.add_argument("--compose-only", action="store_true", help="make the video again from the last take")
    options = parser.parse_args()
    if options.slow < 1:
        parser.error("--slow takes 1, which is real time, or more")
    clock.slow = options.slow
    if unknown := set(options.films) - set(FILMS):
        parser.error(f"no such film: {', '.join(unknown)}")
    if not options.feedme.exists():
        parser.error(f"{options.feedme} is not there: cargo build --release")
    jobs = [
        (name, language, theme, options.feedme)
        for name in options.films or FILMS
        for language in ([options.language] if options.language else TEXTS)
        for theme in FILMS[name].themes
        if not (options.theme and len(FILMS[name].themes) > 1 and theme != options.theme)
    ]
    OUT.mkdir(parents=True, exist_ok=True)
    # One after the other, to film steadily.
    for job in jobs:
        steadiest, work = 1, OUT / "takes" / label_of(*job[:3])
        for take in range(1, 1 if options.compose_only else 4):
            late = film(*job)
            print(f"{label_of(*job[:3])}: take {take}, {late:.1%} of the frames came late", flush=True)
            if late < steadiest:
                steadiest = late
                for file in ("take.mov", "take.pickle"):
                    (work / file).replace(work / f"steadiest-{file}")
            if late <= STEADY:
                break
        for file in work.glob("steadiest-*"):
            file.replace(work / file.name.removeprefix("steadiest-"))
    if not options.film_only:
        for job in jobs:
            finish(*job)


if __name__ == "__main__":
    main()
