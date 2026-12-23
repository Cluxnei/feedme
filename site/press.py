#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = [
#   "fonttools==4.69.1",
#   "pillow==13.0.0",
#   "playwright==1.61.0",
#   "resvg-py==0.5.0",
#   "skia-pathops==0.9.2",
#   "uharfbuzz==0.57.0",
# ]
# ///
"""Makes the pictures that site/build.py does not make itself, into site/press/ and site/posters/.

    uv run site/press.py logos                               # PNGs of assets/brand's SVGs
    uv run site/press.py screenshots [path/to/feedme]        # of the story that capture.py plays; or target/debug/feedme
    uv run site/press.py posters <folder with the videos>    # light ones, for the pages

The videos' folder is what scripts/video/record.py leaves in target/video. They are not in git: README.md.
"""

import importlib.util
import json
import os
import re
import sys
import tempfile
from concurrent.futures import ProcessPoolExecutor
from io import BytesIO
from pathlib import Path

from PIL import Image

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
PRESS = HERE / "press"
# Width of the PNG. The lockup and the wordmark are wider than they are high.
LOGOS = {"symbol": 1024, "lockup": 2048, "wordmark": 2048}
SHOTS = ("board", "card", "wiki")
WINDOW, SCALE = (1024, 640), 2.5  # 2560 by 1600, with little of it empty.


def report(path):
    print(f"{path.stat().st_size:>7}  {path.relative_to(HERE)}")


def logos():
    spec = importlib.util.spec_from_file_location("brand_build", HERE.parent / "assets/brand/build.py")
    brand = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(brand)
    for source in sorted((HERE.parent / "assets/brand").glob("*.svg")):
        width = LOGOS.get(source.stem.partition("-")[0])
        if not width:
            continue
        svg = source.read_text()
        w, h = (float(re.search(rf'\b{side}="([\d.]+)"', svg)[1]) for side in ("width", "height"))
        path = PRESS / f"feedme-{source.stem}.png"
        brand.png(svg, width, round(width * h / w)).save(path, optimize=True)
        report(path)


def shoot(lang):
    from playwright.sync_api import sync_playwright  # noqa: PLC0415

    sys.argv[1:] = sys.argv[2:]  # capture.py reads the binary's path there.
    sys.path.insert(0, str(HERE))
    import capture  # noqa: PLC0415

    class Shots(capture.Story):
        """The same story, kept only as pictures of where it ends."""

        def shoot(self, chromium, name, path, *_):
            step = json.loads((self.out / "step-3.json").read_text())
            card = re.search(r"[A-Z]+-\d+", step[0]["command"])[0]
            paths = {"board": f"{self.base}/board", "card": f"{self.base}/cards/{card}", "wiki": path}
            context = chromium.new_context(
                viewport={"width": WINDOW[0], "height": WINDOW[1]},
                device_scale_factor=SCALE,
                storage_state=self.browser.storage_state(),
                locale=self.text["language"],
            )
            page = context.new_page()
            for shot in SHOTS:
                assert page.goto(self.url + paths[shot]).ok, shot
                for theme in ("light", "dark"):
                    page.emulate_media(color_scheme=theme)
                    # Flat colours: a palette is a third of the size, with nothing to see.
                    image = Image.open(BytesIO(page.screenshot())).convert("RGB").quantize(192)
                    image.save(PRESS / f"feedme-{shot}-{theme}.{lang}.png", optimize=True)
                    report(PRESS / f"feedme-{shot}-{theme}.{lang}.png")
                    # What the press page itself shows.
                    small = image.convert("RGB").resize((800, 500), Image.LANCZOS)
                    small.save(HERE / f"posters/feedme-{shot}-{theme}.{lang}.webp", quality=70, method=6)

    with tempfile.TemporaryDirectory() as tmp, sync_playwright() as driver:
        capture.OUT = Path(tmp) / "captured"
        chromium = driver.chromium.launch(
            executable_path="/usr/bin/chromium", args=["--no-sandbox", "--disable-gpu"], timeout=90_000,
            env=os.environ | capture.demo_language.browser_env(capture.STORIES[lang]["language"]),
        )  # fmt: skip
        Shots(lang, Path(tmp)).play(chromium)


def screenshots():
    # Each in a process of its own, for Playwright and for `sys.argv`; one at a time, for the memory.
    with ProcessPoolExecutor(max_workers=1, max_tasks_per_child=1) as pool:
        list(pool.map(shoot, ("en", "pt-br", "es")))


def posters():
    found = sorted(Path(sys.argv[2]).glob("feedme-*-poster.png"))
    assert found, f"no posters in {sys.argv[2]}"
    for source in found:
        if source.stem.startswith("feedme-readme"):
            continue
        image = Image.open(source).convert("RGB")
        width = 1280 if image.width > image.height else 540
        path = HERE / f"posters/{source.stem.removesuffix('-poster')}.webp"
        image.resize((width, width * image.height // image.width), Image.LANCZOS).save(path, quality=60, method=6)
        report(path)


if __name__ == "__main__":
    PRESS.mkdir(exist_ok=True)
    (HERE / "posters").mkdir(exist_ok=True)
    {"logos": logos, "screenshots": screenshots, "posters": posters}[sys.argv[1]]()
