#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==13.0.0", "playwright==1.61.0"]
# ///
"""Takes the READMEs' still pictures, docs/images/{en,pt-br,es}/, of the workspace that seed-demo.py makes.

    uv run scripts/readme-images.py [path/to/feedme]

The binary is the release's that the READMEs name, or target/release/feedme. The animations beside them
come from scripts/video/. Needs `playwright install chromium`, once: scripts/video/README.md.
"""

import os
import re
import socket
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
import demo_language  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
FEEDME = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/release/feedme").resolve()
PASSWORD = "only for these pictures"

# The first card is the one that seed-demo.py makes first: claimed, with a description, pages and comments.
STORIES = {
    "en": ("en", "bookshop", "Bookshop", "Hide the button where Apple Pay is not available, instead of showing an error."),
    "pt-br": ("pt-BR", "livraria", "Livraria", "Se o Pix estiver fora do ar, esconda a opção em vez de mostrar um erro."),
    "es": ("es", "libreria", "Librería", "Si Apple Pay no está disponible, oculta el botón en lugar de mostrar un error."),
}


def take(folder, chromium, home):
    language, workspace, name, comment = STORIES[folder]
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        listen = f"127.0.0.1:{s.getsockname()[1]}"
    url = f"http://{listen}"
    env = {k: v for k, v in os.environ.items() if not k.startswith("FEEDME_")}
    env |= {"HOME": str(home), "FEEDME_DB": str(home / "feedme.db")}

    def admin(*arguments, stdin=None):
        return subprocess.run([FEEDME, "admin", *arguments], env=env, input=stdin, text=True, check=True, stdout=subprocess.PIPE).stdout

    admin("init", "--username", "ana", "--display-name", "Ana Lima", "--workspace", workspace, "--workspace-name", name,
          "--language", demo_language.founded_in(language), stdin=PASSWORD + "\n")  # fmt: skip
    demo_language.rename_in(home / "feedme.db", language)
    made = admin("create-agent", "--workspace", workspace, "--name", "maestro", "--role", "admin", "--as", "ana")
    server = subprocess.Popen([FEEDME, "serve", "--listen", listen], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(100):
            try:
                urllib.request.urlopen(url + "/healthz")
                break
            except OSError:
                time.sleep(0.1)
        seed_env = env | {"FEEDME_URL": url, "FEEDME_TOKEN": re.search(r"fdm_\S+", made)[0]}
        subprocess.run([sys.executable, ROOT / "scripts/seed-demo.py", "--language", language], env=seed_env, check=True)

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
        page.set_viewport_size({"width": 1100, "height": round(bottom) + 24})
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
        chromium = playwright.chromium.launch()
        for folder in STORIES:
            with tempfile.TemporaryDirectory() as home:
                take(folder, chromium, Path(home))
        chromium.close()
