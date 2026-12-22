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
"""Regenerates every file in assets/brand from the constants below.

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
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
from PIL import Image

NAME = "feedme"
TAGLINE = "Agents run the workspace. You follow along."
SUMMARY = "Open-source, self-hosted board and wiki, driven over MCP and a CLI."

LIGHT = {"bg": "#faf9f6", "text": "#23221e", "line": "#e4e1d8", "accent": "#b8450f"}
DARK = {"bg": "#161614", "text": "#eceae3", "line": "#33322d", "accent": "#ff9a5c"}
THEMES = {"light": LIGHT, "dark": DARK}

# Symbol, on a 32-unit grid. All edges are even, so they land on whole pixels at 16 px.
# The square is the agent (accent), the circle the human (text colour), as in the product UI.
# The gap is the workspace they share.
SQUARE = "M0 12H8A12 12 0 0 0 20 24V32H0Z"
CIRCLE = "M8 12A12 12 0 1 1 20 24V12Z"

# The three concepts explored: (square part, round part).
CONCEPTS = {
    "overlap": (SQUARE, CIRCLE),
    "dock": (
        "M0 8H14A10 10 0 0 0 24 18V32H0Z",
        "M16 8A8 8 0 1 1 32 8A8 8 0 1 1 16 8Z",
    ),
    "columns": (
        "M2 2H14V30H2ZM18 2H30V14H18Z",
        "M18 24A6 6 0 1 1 30 24A6 6 0 1 1 18 24Z",
    ),
}

HERE = Path(__file__).resolve().parent
FACE = hb.Face((HERE / "fonts/SchibstedGrotesk.ttf").read_bytes())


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
    return outline(NAME, size, 700, x, y, tracking=-0.02)


def fit(draw, size, limit):
    """Largest size up to `size` at which draw(size) is no wider than limit."""
    return min(size, size * limit / draw(size)[1])


def symbol(c, x=0, y=0, size=32):
    shapes = f'<path fill="{c["accent"]}" d="{SQUARE}"/>\n  <path fill="{c["text"]}" d="{CIRCLE}"/>'
    if (x, y, size) == (0, 0, 32):
        return shapes
    shapes = shapes.replace("\n  ", "\n    ")
    return f'<g transform="translate({num(x)} {num(y)}) scale({num(size / 32)})">\n    {shapes}\n  </g>'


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
    # Baseline sits on the symbol's bottom edge; x-height meets the square's top edge.
    start = 44 if with_symbol else 0
    word, width, bounds = wordmark(38, start, 32)
    left, top = min(0, floor(bounds[0])), min(0, floor(bounds[1]))
    right, bottom = max(start + width, ceil(bounds[2])), max(32, ceil(bounds[3]))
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
    mark_x, mark_y = w - pad - mark, (h - mark) / 2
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


def concept_svg(name, agent, human):
    a, b = CONCEPTS[name]
    return svg(32, 32, f'<path fill="{agent}" d="{a}"/>', f'<path fill="{human}" d="{b}"/>', title=name)


def concept_sheet(name):
    """One concept at true 256, 32 and 16 px, plus the 16 px render magnified, on light and dark."""
    sheet = Image.new("RGB", (1040, 320))
    for i, c in enumerate((LIGHT, DARK)):
        panel = Image.new("RGB", (520, 320), c["bg"])
        source = concept_svg(name, c["accent"], c["text"])
        small = png(source, 16, 16)
        for image, at in (
            (png(source, 256, 256), (32, 32)),
            (png(source, 32, 32), (336, 32)),
            (small, (416, 40)),
            (small.resize((128, 128), Image.Resampling.NEAREST), (336, 160)),
        ):
            panel.paste(image, at, image)
        sheet.paste(panel, (i * 520, 0))
    return sheet


def main():
    for theme, c in THEMES.items():
        write(f"symbol-{theme}.svg", svg(32, 32, symbol(c)))
        write(f"lockup-{theme}.svg", signature(c, with_symbol=True))
        write(f"wordmark-{theme}.svg", signature(c, with_symbol=False))
        write(f"banner-{theme}.svg", hero(c, 1280, 320, 64, 192, (112, 34, 22)))

    write("symbol-mono.svg", svg(32, 32, f'<path fill="currentColor" d="{SQUARE}{CIRCLE}"/>'))

    favicon = (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">\n'
        f'  <style>.a{{fill:{LIGHT["accent"]}}}.h{{fill:{LIGHT["text"]}}}'
        f'@media(prefers-color-scheme:dark){{.a{{fill:{DARK["accent"]}}}.h{{fill:{DARK["text"]}}}}}</style>\n'
        f'  <path class="a" d="{SQUARE}"/>\n  <path class="h" d="{CIRCLE}"/>\n</svg>\n'
    )
    assert len(favicon.encode()) < 1024, "favicon.svg must stay under 1 KB"
    write("favicon.svg", favicon)

    social = hero(LIGHT, 1280, 640, 80, 352, (168, 46, 30))
    write("social-preview.png", png(social, 1280, 640).convert("RGB"))
    avatar = svg(512, 512, f'<path fill="{LIGHT["bg"]}" d="M0 0H512V512H0Z"/>', symbol(LIGHT, 112, 112, 288))
    write("avatar.png", png(avatar, 512, 512).convert("RGB"))

    for name in CONCEPTS:
        write(f"concepts/{name}.svg", concept_svg(name, LIGHT["accent"], LIGHT["text"]))
        write(f"concepts/{name}.png", concept_sheet(name))


if __name__ == "__main__":
    main()
