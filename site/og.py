#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = [
#   "fonttools==4.69.1",
#   "pillow==13.0.0",
#   "resvg-py==0.5.0",
#   "skia-pathops==0.9.2",
#   "uharfbuzz==0.57.0",
# ]
# ///
"""Draws the image that a shared link to each page shows, into site/og/, from the titles in build.py.

    uv run site/og.py

The brand's own hero, from assets/brand/build.py, with the page's title where the tagline goes.
"""

import importlib.util
from pathlib import Path

HERE = Path(__file__).resolve().parent


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


site = load("site_build", HERE / "build.py")
brand = load("brand_build", HERE.parent / "assets/brand/build.py")

SUMMARY = {
    "en": brand.SUMMARY,
    "pt-br": "Board e wiki de código aberto, no seu servidor, operados por MCP e CLI.",
    "es": "Tablero y wiki de código abierto, en tu servidor, operados por MCP y CLI.",
}
# The home page's own promise, as its first heading says it.
TAGLINE = {
    "en": "Plug in your AI agent. Work as a team, on your own.",
    "pt-br": "Plugue seu agente de IA. Trabalhe em time, sozinho.",
    "es": "Conecta tu agente de IA. Trabaja en equipo, por tu cuenta.",
}

(HERE / "og").mkdir(exist_ok=True)
for name, page in site.PAGES.items():
    for lang in site.LANGUAGES:
        brand.SUMMARY = SUMMARY[lang]
        brand.TAGLINE = TAGLINE[lang] if name == "home" else page[lang]["title"]
        image = brand.png(brand.hero(brand.ON_ORANGE, 1280, 640, 80, 320, (168, 46, 30)), 1280, 640)
        # Few colours, all flat: a palette is a third of the size, with nothing to see.
        path = HERE / f"og/{name}.{lang}.png"
        image.convert("RGB").quantize(64).save(path, optimize=True)
        print(f"{path.stat().st_size:>7}  {path.name}")
