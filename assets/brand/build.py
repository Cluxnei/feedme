#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = [
#   "fonttools[woff]==4.69.1",
#   "pillow==13.0.0",
#   "resvg-py==0.5.0",
#   "skia-pathops==0.9.2",
#   "uharfbuzz==0.57.0",
# ]
# ///
"""Regenerates every file in assets/brand, and the web UI's font, from the constants below.

    uv run assets/brand/build.py

Renaming the product is a change to NAME. Everything else follows.
"""

import io
from html import escape
from math import ceil, floor
from pathlib import Path

import pathops
import resvg_py
import uharfbuzz as hb
from fontTools import subset
from fontTools.otlLib.optimize.gpos import compact
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer
from PIL import Image

NAME = "feedme"
TAGLINE = "Agents run the workspace. You follow along."
SUMMARY = "Open-source, self-hosted board and wiki, driven over MCP and a CLI."

ORANGE, INK, CREAM = "#ff5b1f", "#1d1a16", "#fffaf5"
# `brand` is the orange as a ground and as the symbol's body, with ink on it; `accent` is the orange as text.
# `body` and `card` are the two parts of the symbol.
LIGHT = {"bg": "#fffaf5", "text": "#1d1a16", "line": "#eaded2", "accent": "#c43d07", "brand": "#ff5b1f"}
DARK = {"bg": "#191613", "text": "#fffaf5", "line": "#3b352f", "accent": "#ff8a5c", "brand": "#ff5b1f"}
LIGHT |= {"body": ORANGE, "card": INK}
DARK |= {"body": ORANGE, "card": CREAM}
# On the orange, for where the brand speaks alone.
ON_ORANGE = {"bg": ORANGE, "text": INK, "line": ORANGE, "body": INK, "card": CREAM}
THEMES = {"light": LIGHT, "dark": DARK, "orange": ON_ORANGE}
IDLE = "#b9aea2"

# Symbol, 35 by 32: an agent, which is square, with a round eye, the human who follows, biting a card.
# The eye and the mouth are holes.
WIDTH, HEIGHT = 35, 32
EYE = "M12.1 8A2.9 2.9 0 1 0 17.9 8A2.9 2.9 0 1 0 12.1 8Z"
BITING = "M7 0H25A7 7 0 0 1 32 7V13H20A4 4 0 0 0 16 17V22A4 4 0 0 0 20 26H31.93A7 7 0 0 1 25 32H7A7 7 0 0 1 0 25V7A7 7 0 0 1 7 0Z" + EYE
SHUT = "M7 0H25A7 7 0 0 1 32 7V18H18.25A1.25 1.25 0 0 0 18.25 20.5H32V25A7 7 0 0 1 25 32H7A7 7 0 0 1 0 25V7A7 7 0 0 1 7 0Z" + EYE


def card_at(x):
    """The card, 16 by 7, with corners of 2, as a path: build.rs reads the outlines of these files."""
    return f"M{x + 2} 16H{x + 14}A2 2 0 0 1 {x + 16} 18V21A2 2 0 0 1 {x + 14} 23H{x + 2}A2 2 0 0 1 {x} 21V18A2 2 0 0 1 {x + 2} 16Z"


# In the mouth, and still outside of it.
CARD, SERVED = card_at(19), card_at(36)
HUNGRY_WIDTH = 54

HERE = Path(__file__).resolve().parent
FONT = HERE / "fonts/SchibstedGrotesk.ttf"
FACE = hb.Face(FONT.read_bytes())

# What assets/font.woff2 has: the letters of the UI's languages in the Latin script, and of their neighbours. The font
# lacks most of Vietnamese (`:lang(vi)` in 10-base.css) and every other script: the reader's system has those.
UI_CHARACTERS = (
    "".join(map(chr, (*range(0x20, 0x7F), *range(0xA0, 0x100))))
    + "ĂăĄąĆćČčĎďĘęĚěĞğİıŁłŃńŇňŐőŒœŘřŚśŞşŠšŤťŮůŰűŸŹźŻżŽžȘșȚț"
    + "\u1e9e–—‘’‚“”„†‡•…‹›€™−≤≥"
)


def num(value):
    return f"{value:.2f}".rstrip("0").rstrip(".")


def outline(text, size, weight, x=0.0, y=0.0, tracking=0.0):
    """Shapes text and returns (path data, advance width, bounds), baseline-left at x, y."""
    font = hb.Font(FACE)
    font.set_variations({"wght": weight})
    buf = hb.Buffer()
    buf.add_str(text)
    buf.guess_segment_properties()
    hb.shape(font, buf)
    scale = size / FACE.upem
    path = pathops.Path()
    pen_x = x
    for info, pos in zip(buf.glyph_infos, buf.glyph_positions):
        origin = (pen_x + pos.x_offset * scale, y - pos.y_offset * scale)
        pen = TransformPen(path.getPen(), (scale, 0, 0, -scale, *origin))
        font.draw_glyph_with_pen(info.codepoint, pen)
        pen_x += pos.x_advance * scale + tracking * size
    path.simplify(fix_winding=True)
    svg = SVGPathPen(None, ntos=num)
    path.draw(svg)
    return svg.getCommands(), pen_x - tracking * size - x, path.bounds


def wordmark(size, x=0.0, y=0.0):
    return outline(NAME, size, 900, x, y, tracking=-0.03)


def fit(draw, size, limit):
    """Largest size up to `size` at which draw(size) is no wider than limit."""
    return min(size, size * limit / draw(size)[1])


def symbol(c, x=0, y=0, size=HEIGHT):
    """`size` is its height."""
    shapes = f'<path fill="{c["body"]}" fill-rule="evenodd" d="{BITING}"/>\n  <path fill="{c["card"]}" d="{CARD}"/>'
    if (x, y, size) == (0, 0, HEIGHT):
        return shapes
    shapes = shapes.replace("\n  ", "\n    ")
    return f'<g transform="translate({num(x)} {num(y)}) scale({num(size / HEIGHT)})">\n    {shapes}\n  </g>'


def svg(w, h, *body, title=NAME, origin=(0, 0)):
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{num(origin[0])} {num(origin[1])} {num(w)} {num(h)}" '
        f'width="{num(w)}" height="{num(h)}" role="img" aria-label="{escape(title)}">\n  '
        + "\n  ".join(body)
        + "\n</svg>\n"
    )


def png(source, width, height):
    data = resvg_py.svg_to_bytes(
        svg_string=source, width=width, height=height, skip_system_fonts=True
    )
    return Image.open(io.BytesIO(bytes(data))).convert("RGBA")


def write(name, content):
    path = HERE / name
    path.parent.mkdir(exist_ok=True)
    if isinstance(content, str):
        path.write_text(content, encoding="utf-8", newline="\n")
    else:
        content.save(path, optimize=True)
    print(f"{path.stat().st_size:>7}  {name}")


def signature(c, with_symbol):
    """The wordmark, with or without the symbol, on a canvas grown to hold whatever NAME draws."""
    # Its baseline is on the symbol's bottom edge, and its ascender as tall as the symbol.
    size = HEIGHT / -outline("d", 1, 900)[2][1]
    start = WIDTH + 7 if with_symbol else 0
    word, width, bounds = wordmark(size, start, HEIGHT)
    left, top = min(0, floor(bounds[0])), min(0, floor(bounds[1] + 0.05))
    right, bottom = max(start + width, ceil(bounds[2])), max(HEIGHT, ceil(bounds[3]))
    shapes = [symbol(c)] if with_symbol else []
    shapes.append(f'<path fill="{c["text"]}" d="{word}"/>')
    return svg(right - left, bottom - top, *shapes, origin=(left, top))


def wrap(text, size, weight, limit):
    """One line if it fits; otherwise a line per sentence, each broken between words as needed."""

    def fits(line):
        return outline(line, size, weight)[1] <= limit

    if fits(text):
        return [text]
    lines = []
    for sentence in text.replace(". ", ".\n").split("\n"):
        lines.append("")
        for word in sentence.split():
            candidate = f"{lines[-1]} {word}".strip()
            if lines[-1] and not fits(candidate):
                lines.append(word)
            else:
                lines[-1] = candidate
    return lines


def hero(c, w, h, pad, mark, sizes):
    """Text on the left, large symbol on the right: the README banner and social preview."""
    mark_x, mark_y = w - pad - mark * WIDTH / HEIGHT, (h - mark) / 2
    limit = mark_x - pad * 1.5
    word_size, tag_size, sum_size = sizes
    word_size = fit(wordmark, word_size, limit)

    # Set lines from the wordmark's baseline down, then shift the block so it ends on the symbol's base.
    lines, y = [], 0
    for text, size, weight, gap in (
        (TAGLINE, tag_size, 500, 1.7 * tag_size),
        (SUMMARY, sum_size, 400, 1.8 * sum_size),
    ):
        for i, line in enumerate(wrap(text, size, weight, limit)):
            y += size * 1.25 if i else gap
            lines.append((line, size, weight, y))
    base = mark_y + mark - y
    paths = [wordmark(word_size, pad - word_size * 0.02, base)[0]]
    paths += [outline(line, size, weight, pad, base + dy)[0] for line, size, weight, dy in lines]
    return svg(
        w,
        h,
        f'<path fill="{c["bg"]}" d="M0 0H{w}V{h}H0Z"/>',
        f'<path fill="none" stroke="{c["line"]}" stroke-width="2" d="M1 1H{w - 1}V{h - 1}H1Z"/>',
        symbol(c, mark_x, mark_y, mark),
        *(f'<path fill="{c["text"]}" d="{p}"/>' for p in paths),
        title=f"{NAME}. {TAGLINE}",
    )


def state(color, body, *more, width=WIDTH):
    return svg(width, HEIGHT, f'<path fill="{color}" fill-rule="evenodd" d="{body}"/>', *more)


def ui_font():
    """The font of the web UI: every weight from regular to bold, with the kerning, in one small file."""
    font = instancer.instantiateVariableFont(TTFont(FONT, recalcTimestamp=False), {"wght": (400, 700)})
    options = subset.Options(hinting=False, layout_features=["kern", "locl", "tnum"], name_IDs=[0, 1, 2, 13, 14])
    subsetter = subset.Subsetter(options)
    subsetter.populate(text=UI_CHARACTERS)
    subsetter.subset(font)
    compact(font, 9)
    font.flavor = "woff2"
    path = HERE.parent / "font.woff2"
    font.save(path)
    print(f"{path.stat().st_size:>7}  ../font.woff2")


def main():
    ui_font()
    for theme, c in THEMES.items():
        write(f"symbol-{theme}.svg", svg(WIDTH, HEIGHT, symbol(c)))
        write(f"lockup-{theme}.svg", signature(c, with_symbol=True))
        if theme == "orange":
            continue
        write(f"wordmark-{theme}.svg", signature(c, with_symbol=False))
        write(f"banner-{theme}.svg", hero(c, 1280, 320, 64, 192, (112, 34, 22)))
        served = f'<path fill="none" stroke="{c["card"]}" stroke-width="1.2" stroke-dasharray="2.4 1.8" d="{SERVED}"/>'
        write(f"symbol-hungry-{theme}.svg", state(ORANGE, BITING, served, width=HUNGRY_WIDTH))

    write("symbol-mono.svg", state("currentColor", BITING + CARD))
    # The working one is the symbol itself. These two are the same on every ground.
    write("symbol-satisfied.svg", state(ORANGE, SHUT))
    write("symbol-idle.svg", state(IDLE, SHUT))

    favicon = (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 {num((HEIGHT - WIDTH) / 2)} {WIDTH} {WIDTH}">\n'
        f'  <style>.c{{fill:{INK}}}@media(prefers-color-scheme:dark){{.c{{fill:{CREAM}}}}}</style>\n'
        f'  <path fill="{ORANGE}" fill-rule="evenodd" d="{BITING}"/>\n  <path class="c" d="{CARD}"/>\n</svg>\n'
    )
    assert len(favicon.encode()) < 1024, "favicon.svg must stay under 1 KB"
    write("favicon.svg", favicon)

    social = hero(ON_ORANGE, 1280, 640, 80, 320, (168, 46, 30))
    write("social-preview.png", png(social, 1280, 640).convert("RGB"))
    ground = f'<path fill="{ORANGE}" d="M0 0H512V512H0Z"/>'
    avatar = svg(512, 512, ground, symbol(ON_ORANGE, (512 - 280 * WIDTH / HEIGHT) / 2, 116, 280))
    write("avatar.png", png(avatar, 512, 512).convert("RGB"))


if __name__ == "__main__":
    main()
