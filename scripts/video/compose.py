"""Turns a take into a video: windows on a background, a camera that moves over them, captions, end card."""

import html
import math
import os
import subprocess
from concurrent.futures import ThreadPoolExecutor
from io import BytesIO
from itertools import islice
from pathlib import Path

from PIL import Image, ImageDraw

from stage import FPS, ROOT, TERMINAL

BRAND = ROOT / "assets/brand"
COLOURS = {
    "light": {"bg": "#fffaf5", "surface": "#ffffff", "text": "#1d1a16", "line": "#eaded2", "accent": "#c43d07", "brand": "#ff5b1f", "muted": "#6d6358"},
    "dark": {"bg": "#191613", "surface": "#231f1b", "text": "#fffaf5", "line": "#3b352f", "accent": "#ff8a5c", "brand": "#ff5b1f", "muted": "#a99e92"},
}
FADE = 0.3


def smooth(t):
    t = min(1, max(0, t))
    return t * t * t * (t * (6 * t - 15) + 10)


class Artist:
    """Draws what is not filmed, in the brand's font and colours, with a browser that nobody sees."""

    def __init__(self, playwright, theme):
        self.browser = playwright.chromium.launch()
        self.theme, self.colours = theme, COLOURS[theme]

    def draw(self, body, width, height, scale=1):
        variables = "".join(f"--{name}:{value};" for name, value in self.colours.items())
        # From a file, since a page without an address may not read the font.
        page_file = ROOT / f"target/video/artist-{os.getpid()}.html"
        page_file.write_text(
            f"<!doctype html><meta charset=utf-8><style>@font-face{{font-family:Brand;font-weight:400 900;"
            f"src:url('{(BRAND / 'fonts/SchibstedGrotesk.ttf').as_uri()}')}}:root{{{variables}}}"
            "*{box-sizing:border-box;margin:0}body{font-family:Brand;color:var(--text);text-wrap:balance}"
            f"body>*{{position:absolute}}</style>{body}"
        )
        page = self.browser.new_page(viewport={"width": width, "height": height}, device_scale_factor=scale)
        page.goto(page_file.as_uri())
        page.evaluate("document.fonts.ready")
        image = Image.open(BytesIO(page.screenshot(omit_background=True))).convert("RGBA")
        page.close()
        page_file.unlink()
        return image

    def stage(self, layout):
        """The background, with a frame and a title for every window. Agents are squares, people circles."""
        out = "<div style='inset:0;background:var(--bg)'></div>"
        for window in layout.windows:
            x, y, w, h = window.frame
            bar, radius = window.bar, layout.radius
            mark = f"width:{bar * 0.42}px;height:{bar * 0.42}px;" + (
                "background:var(--brand);border-radius:12%" if window.agent else "background:var(--text);border-radius:50%")
            fill = TERMINAL[self.theme]["background"] if window.agent else "var(--bg)"
            out += (
                f"<div style='left:{x}px;top:{y}px;width:{w}px;height:{h}px;background:{fill};border-radius:{radius}px;"
                f"box-shadow:0 0 0 {layout.line}px var(--line)'>"
                f"<div style='display:flex;align-items:center;gap:{bar * 0.25}px;height:{bar}px;padding:0 {bar * 0.35}px;"
                f"border-bottom:{layout.line}px solid var(--line);background:var(--surface);border-radius:{radius}px {radius}px 0 0;"
                f"font-size:{bar * 0.44}px;font-weight:600'>"
                f"<i style='{mark}'></i>{html.escape(window.title)}</div></div>"
            )
        return self.draw(out, *layout.size, layout.scale).convert("RGB")

    def caption(self, layout, text):
        x, y, w, h = layout.caption
        return self.draw(
            f"<div style='left:{x}px;top:{y}px;width:{w}px;height:{h}px;display:flex;align-items:center;"
            f"justify-content:{layout.caption_align};text-align:{layout.caption_align};line-height:1.18;letter-spacing:-.01em;"
            f"font-size:{layout.caption_font}px;font-weight:650'><span>{html.escape(text)}</span></div>", *layout.size)

    def end(self, layout, tagline):
        width, height = layout.size
        unit = min(width, height) / 1080
        symbol = (BRAND / f"symbol-{self.theme}.svg").read_text().replace('width="35" height="32"', f'width="{218.75 * unit}" height="{200 * unit}"')
        lines = "".join(f"<div>{html.escape(line)}</div>" for line in tagline)
        return self.draw(
            f"<div style='inset:0;background:var(--bg);display:grid;place-content:center;justify-items:center;text-align:center'>"
            f"{symbol}<div style='margin-top:{64 * unit}px;font-size:{(76 if width > height else 66) * unit}px;font-weight:700;line-height:1.2;letter-spacing:-.02em'>{lines}</div>"
            f"<div style='margin-top:{52 * unit}px;font-size:{44 * unit}px;font-weight:500;color:var(--accent)'>github.com/Cluxnei/feedme</div></div>",
            width, height).convert("RGB")


class Edit:
    """What the camera and the captions do, on the clock of `time.time`."""

    def __init__(self, layout):
        self.layout, self.shots, self.captions = layout, [], []

    def look(self, at, rectangle=None, seconds=0.9, alone=None):
        """Moves the camera until `rectangle`, of the finished frame, fills the view. None is everything.

        With `alone`, a window's name, the others fade out on the way, so that none is cut by the frame."""
        self.shots.append((at, self.framed(rectangle, alone), seconds, alone))

    def framed(self, rectangle, alone=None):
        vx, vy, vw, vh = view = self.layout.view
        if rectangle is None:
            return view
        x, y, w, h = rectangle
        scale = min(vw / w, vh / h, self.layout.closest)
        w2, h2 = vw / scale, vh / scale
        if alone:  # In the middle, with the background around it, even past the edges.
            return (x + w / 2 - w2 / 2, y + h / 2 - h2 / 2, w2, h2)
        left = min(max(x + w / 2 - w2 / 2, vx), vx + vw - w2)
        top = min(max(y + h / 2 - h2 / 2, vy), vy + vh - h2)
        return (left, top, w2, h2)

    def camera(self, t):
        """Where it is, and how far each window has faded out."""
        now, faded = self.layout.view, {window.name: 0 for window in self.layout.windows}
        for at, target, seconds, alone in self.shots:
            if t <= at:
                break
            part = smooth((t - at) / seconds)
            now = tuple(a + (b - a) * part for a, b in zip(now, target))
            faded = {name: a + (bool(alone and name != alone) - a) * part for name, a in faded.items()}
        return now, faded


def compose(raw, filmed_at, edit, start, stop, artist, end, sink):
    """Hands every finished frame to `sink`, in order. `end` is (card, seconds), or None."""
    layout = edit.layout
    k = layout.scale
    width, height = layout.size
    stage = artist.stage(layout)
    masks = {}
    for window in layout.windows:
        _, _, w, h = window.source
        mask, radius = Image.new("L", (w, h), 0), int(layout.radius * k)
        ImageDraw.Draw(mask).rounded_rectangle((0, -radius - 1, w - 1, h - 1), radius, fill=255)
        masks[window.name] = mask if window.flush else None
    texts = {text: artist.caption(layout, text) for _, text in edit.captions if text}
    vx, vy, vw, vh = (round(v) for v in layout.view)

    display_w, display_h = layout.display
    size = display_w * display_h * 3
    reader = subprocess.Popen(
        ["ffmpeg", "-v", "quiet", "-threads", "2", "-i", raw, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], stdout=subprocess.PIPE, bufsize=size)

    def caption_at(t):
        shown = None
        for index, (at, text) in enumerate(edit.captions):
            if at <= t and text:
                until = edit.captions[index + 1][0] if index + 1 < len(edit.captions) else stop + 9
                if t < until:
                    shown = (text, round(min(smooth((t - at) / FADE), smooth((until - t) / FADE)), 2))
        return shown

    def paint(data, camera, caption):
        film = Image.frombuffer("RGB", (display_w, display_h), data)
        canvas = stage.copy()
        for window in layout.windows:
            x, y, w, h = window.source
            left, top = window.place
            canvas.paste(film.crop((x, y, x + w, y + h)), (round(left * k), round(top * k)), masks[window.name])
        (x, y, w, h), faded = camera
        for window in layout.windows:
            if faded[window.name]:
                left, top, across, down = window.frame
                around = tuple(round(v * k) for v in (left - 3, top - 3, left + across + 3, top + down + 3))
                there = canvas.crop(around)
                canvas.paste(Image.blend(there, Image.new("RGB", there.size, artist.colours["bg"]), faded[window.name]), around[:2])
        # The camera may look past the edges, where there is only background.
        out = max(0, math.ceil(-x * k), math.ceil(-y * k), math.ceil((x + w) * k) - canvas.width, math.ceil((y + h) * k) - canvas.height)
        if out:
            wider = Image.new("RGB", (canvas.width + 2 * out, canvas.height + 2 * out), artist.colours["bg"])
            wider.paste(canvas, (out, out))
            canvas, x, y = wider, x + out / k, y + out / k
        frame = Image.new("RGB", layout.size, artist.colours["bg"])
        box = (x * k, y * k, (x + w) * k, (y + h) * k)
        if box[2] - box[0] == vw and box[3] - box[1] == vh:
            frame.paste(canvas.crop(tuple(round(v) for v in box)), (vx, vy))
        else:
            frame.paste(canvas.resize((vw, vh), Image.Resampling.LANCZOS, box=box), (vx, vy))
        if caption:
            text, strength = caption
            image = texts[text]
            alpha = image.getchannel("A")
            frame.paste(image, (0, 0), alpha if strength >= 1 else alpha.point(lambda a: int(a * strength)))
        return frame

    def jobs():
        have, data = -1, b""
        for n in range(int((stop - start) * FPS)):
            t = start + n / FPS
            wanted = max(0, round((t - filmed_at) * FPS))
            while have < wanted:
                fresh = reader.stdout.read(size)
                if len(fresh) < size:
                    break
                data, have = fresh, have + 1
            if not data:
                raise SystemExit("nothing was filmed")
            yield data, edit.camera(t), caption_at(t)

    last = frame = None
    with ThreadPoolExecutor(4) as pool:
        source, previous = jobs(), None
        while batch := list(islice(source, 6)):
            painted = []
            for job in batch:
                # Most frames are like the one before.
                same = previous and job[1:] == previous[0][1:] and (job[0] is previous[0][0] or job[0] == previous[0][0])
                painted.append(previous[1] if same else pool.submit(paint, *job))
                previous = (job, painted[-1])
            for future in painted:
                frame = future.result()
                sink(frame)
                last = frame
    reader.stdout.close()
    reader.terminate()
    reader.wait()
    if end:
        card, seconds = end
        fade = int(0.6 * FPS)
        for n in range(1, fade + 1):
            sink(Image.blend(last, card, smooth(n / fade)))
        for _ in range(int(seconds * FPS) - fade):
            sink(card)


class Mp4:
    """H.264 that every site and phone takes, without a sound track."""

    def __init__(self, path, size):
        self.path = Path(path)
        self.writer = subprocess.Popen(
            ["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "{}x{}".format(*size), "-r", str(FPS), "-i", "-",
             "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p,"
             "setparams=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv", "-c:v", "libx264", "-threads", "4", "-preset", "slow", "-crf", "23", "-tune", "animation", "-profile:v", "high",
             "-g", str(FPS * 2), "-movflags", "+faststart", str(path)], stdin=subprocess.PIPE)  # fmt: skip

    def __call__(self, frame):
        self.writer.stdin.write(frame.tobytes())

    def close(self):
        self.writer.stdin.close()
        if self.writer.wait():
            raise SystemExit(f"{self.path}: ffmpeg failed")


class Webp:
    """An animated WebP that loops: its last frames fade into the first."""

    def __init__(self, path, every=2, quality=80):
        self.path, self.every, self.quality, self.frames, self.count = Path(path), every, quality, [], 0

    def __call__(self, frame):
        if self.count % self.every == 0:
            if self.frames and (frame is self.frames[-1][0] or frame.tobytes() == self.frames[-1][0].tobytes()):
                self.frames[-1][1] += 1
            else:
                self.frames.append([frame, 1])
        self.count += 1

    def close(self):
        first, last = self.frames[0][0], self.frames[-1][0]
        self.frames += [[Image.blend(last, first, smooth(n / 7)), 1] for n in range(1, 7)]
        unit = 1000 * self.every / FPS
        images = [image for image, _ in self.frames]
        images[0].save(self.path, save_all=True, append_images=images[1:], duration=[round(n * unit) for _, n in self.frames],
                       loop=0, quality=self.quality, method=4, kmax=1000, kmin=999)  # fmt: skip


def contact_sheet(video, path, columns, every, width):
    """One frame every so many seconds, for a look at the whole video at once."""
    probe = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", video], capture_output=True, text=True)
    rows = -(-int(float(probe.stdout) / every + 1) // columns)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", video, "-vf",
                    f"fps=1/{every}:round=up,scale={width}:-2,tile={columns}x{rows}:padding=8:margin=8:color=0x888888",
                    "-frames:v", "1", path], check=True)  # fmt: skip
