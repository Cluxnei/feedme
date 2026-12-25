#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==13.0.0", "playwright==1.61.0"]
# ///
"""Takes the READMEs' still pictures, docs/images/{en,pt-br,es}/, of the workspace that seed-demo.py makes.

    uv run scripts/readme-images.py [path/to/feedme]

The binary is one that cargo built, or target/release/feedme: the server runs under libfaketime, so that not
everything happened "now", and a static one, as the released ones are, does not obey it. The animations beside
them come from scripts/video/. Needs Debian's `faketime`, and `playwright install chromium`, once:
scripts/video/README.md.
"""

import importlib.util
import os
import re
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.request
from io import BytesIO
from pathlib import Path

from PIL import Image
from playwright.sync_api import sync_playwright

sys.dont_write_bytecode = True

ROOT = Path(__file__).resolve().parent.parent
FEEDME = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/release/feedme").resolve()
PASSWORD = "only for these pictures"
FAKETIME = "/usr/lib/x86_64-linux-gnu/faketime/libfaketimeMT.so.1"

# The first card is the one that seed-demo.py makes first: claimed, with a description, pages and comments.
STORIES = {
    "en": ("en", "bookshop", "Bookshop", "Hide the button where Apple Pay is not available, instead of showing an error."),
    "pt-br": ("pt-BR", "livraria", "Livraria", "Se o Pix estiver fora do ar, esconda a opção em vez de mostrar um erro."),
    "es": ("es", "libreria", "Librería", "Si Apple Pay no está disponible, oculta el botón en lugar de mostrar un error."),
}


def seed(at):
    """Runs seed-demo.py, with the time of each of its requests: a day of planning, then an hour of work."""
    spec = importlib.util.spec_from_file_location("seed_demo", ROOT / "scripts/seed-demo.py")
    demo = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(demo)
    # Minutes ago. The work begins with the first card, which is the one in the picture: its pages, claim and comments.
    planning = iter(range(1500, 180, -20))
    working = iter([61, 60, 58, 47, 31, *range(30, 8, -1)])
    request, now, started = demo.Client.__call__, [1500], []

    def timed(client, method, path, *rest, **more):
        if method == "PUT":
            started.append(path)
        # What only reads does not take time. With no times left, the last one goes on.
        if method != "GET":
            now[0] = next(working if started else planning, now[0])
            at(now[0])
        return request(client, method, path, *rest, **more)

    demo.Client.__call__ = timed
    demo.main()


def take(folder, chromium, home):
    language, workspace, name, comment = STORIES[folder]
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        listen = f"127.0.0.1:{s.getsockname()[1]}"
    url = f"http://{listen}"
    env = {k: v for k, v in os.environ.items() if not k.startswith("FEEDME_")}
    env |= {"HOME": str(home), "FEEDME_DB": str(home / "feedme.db")}

    clock = home / "clock"
    faked = env | {"LD_PRELOAD": FAKETIME, "FAKETIME_TIMESTAMP_FILE": str(clock), "FAKETIME_NO_CACHE": "1", "FAKETIME_DONT_FAKE_MONOTONIC": "1"}

    def at(minutes_ago):
        """The server's clock. libfaketime reads the file at every call."""
        clock.with_suffix(".new").write_text(f"-{minutes_ago * 60}\n")
        clock.with_suffix(".new").rename(clock)

    def admin(*arguments, stdin=None):
        return subprocess.run([FEEDME, "admin", *arguments], env=faked, input=stdin, text=True, check=True, stdout=subprocess.PIPE).stdout

    at(1520)
    admin("init", "--username", "ana", "--display-name", "Ana Lima", "--workspace", workspace, "--workspace-name", name,
          "--language", language, stdin=PASSWORD + "\n")  # fmt: skip
    db = sqlite3.connect(home / "platform.db")
    [created] = db.execute("SELECT created_at FROM users").fetchone()
    db.close()
    if time.time() - created / 1000 < 1500 * 60:
        raise SystemExit(f"{FEEDME} does not obey libfaketime: is it a static binary?")
    made = admin("create-agent", "--workspace", workspace, "--name", "maestro", "--role", "admin", "--as", "ana")
    server = subprocess.Popen([FEEDME, "serve", "--listen", listen], env=faked, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                urllib.request.urlopen(url + "/healthz")
                break
            except OSError:
                time.sleep(0.1)
        os.environ |= {"FEEDME_URL": url, "FEEDME_TOKEN": re.search(r"fdm_\S+", made)[0]}
        sys.argv = ["seed-demo.py", "--language", language]
        seed(at)
        at(6)

        def picture(page, shot, path):
            assert page.goto(f"{url}/w/{workspace}/{path}").ok, path
            for theme in ("light", "dark"):
                page.emulate_media(color_scheme=theme)
                image = Image.open(BytesIO(page.screenshot())).convert("RGB")
                file = ROOT / f"docs/images/{folder}/{shot}-{theme}.webp"
                file.parent.mkdir(exist_ok=True)
                image.save(file, quality=82, method=6)
                print(f"{file.stat().st_size:>7}  {file.relative_to(ROOT)}")

        wide = chromium.new_context(viewport={"width": 1100, "height": 814}, device_scale_factor=1500 / 1100, locale=language)
        page = wide.new_page()
        page.goto(url + "/login")
        page.fill("[name=username]", "ana")
        page.fill("[name=password]", PASSWORD)
        page.click("button.primary")
        page.wait_for_url("**/w/**")
        key = f"{workspace[:3].upper()}-1"
        page.goto(f"{url}/w/{workspace}/cards/{key}")
        page.fill("textarea[name=body]", comment)
        page.click(".comment-form button.primary")
        page.wait_for_selector(f"article.comment:has-text('{comment}')")
        # As tall as it takes to show the person's comment, the last one, which the READMEs' `alt` names.
        box = page.locator("article.comment").last.bounding_box()
        bottom = box["y"] + box["height"] + page.evaluate("scrollY")
        page.set_viewport_size({"width": 1100, "height": round(bottom) + 12})
        at(0)
        picture(page, "card", f"cards/{key}")
        phone = chromium.new_context(
            viewport={"width": 390, "height": 640}, device_scale_factor=2, locale=language, storage_state=wide.storage_state()
        )
        picture(phone.new_page(), "board-phone", "board")
    finally:
        server.terminate()
        server.wait()


if __name__ == "__main__":
    with sync_playwright() as playwright:
        chromium = playwright.chromium.launch(args=["--font-render-hinting=none"])
        for folder in STORIES:
            with tempfile.TemporaryDirectory() as home:
                take(folder, chromium, Path(home))
        chromium.close()
