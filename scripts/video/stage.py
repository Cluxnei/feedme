"""What is filmed: a virtual display with real terminals, a real browser and a real mouse, and a feedme
server of its own, in a temporary directory. compose.py lays the windows out afterwards, so where they
are on the display does not matter."""

import json
import math
import os
import random
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

# Only for this import: scripts/texts.py would hide the films' own texts/.
sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import demo_language  # noqa: E402
sys.path.pop(0)

ROOT = Path(__file__).resolve().parent.parent.parent
PASSWORD = "only for this recording"
FPS = 30

TERMINAL = {
    "light": {"background": "#ffffff", "foreground": "#1d1a16", "color3": "#c43d07", "color1": "#c43d07"},
    "dark": {"background": "#231f1b", "foreground": "#fffaf5", "color3": "#ff8a5c", "color1": "#ff8a5c"},
}


class Clock:
    """The story's time. On a busy machine it runs `slow` times slower than the wall's: everything is played and
    filmed that much slower, and the film has its normal pace."""

    slow = 1
    began = time.time()

    def time(self, wall=None):
        return self.began + ((wall or time.time()) - self.began) / self.slow

    def sleep(self, seconds):
        time.sleep(max(0, seconds) * self.slow)


clock = Clock()


def wait_for(what, condition, seconds=15):
    end = time.monotonic() + seconds * clock.slow
    while time.monotonic() < end:
        if found := condition():
            return found
        time.sleep(0.05)
    raise TimeoutError(what)


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Stage:
    """A context: everything it starts ends with it."""

    def __init__(self, feedme, language, theme, work):
        self.feedme, self.language, self.theme, self.work = Path(feedme), language, theme, Path(work)
        self.home = Path(tempfile.mkdtemp(prefix="feedme-video-"))
        self.processes, self.tokens, self.terminals, self.keys = [], {}, {}, {}
        self.random = random.Random(7)  # The same pauses in every take.
        self.mouse_at = (0, 0)
        self.display = self.typist = None

    def __enter__(self):
        return self

    def __exit__(self, *_):
        subprocess.run(["tmux", "-S", self.home / "tmux", "kill-server"], capture_output=True)
        for process in reversed(self.processes):
            process.terminate()
            try:
                process.wait(10)
            except subprocess.TimeoutExpired:
                process.kill()
        shutil.rmtree(self.home, ignore_errors=True)

    def start(self, *command, **options):
        process = subprocess.Popen([str(part) for part in command], **options)
        self.processes.append(process)
        return process

    # ---- The server and what is in it ----

    def env(self, **more):
        kept = ("PATH", "LANG", "TMPDIR", "XDG_RUNTIME_DIR")
        env = {name: os.environ[name] for name in kept if name in os.environ}
        env["PATH"] = f"{self.feedme.parent}:{env['PATH']}"
        return env | {"HOME": str(self.home), "LC_ALL": "C.UTF-8"} | more

    def admin(self, *arguments, stdin=None):
        env = self.env(FEEDME_DB=str(self.home / "feedme.db"))
        run = subprocess.run([self.feedme, "admin", *arguments], env=env, input=stdin, text=True, capture_output=True)
        if run.returncode:
            raise SystemExit(f"feedme admin {arguments[0]}: {run.stderr}")
        return run.stdout

    def serve(self, workspace, name):
        """A workspace with a few cards, and the agents of the films that begin at work."""
        self.found(workspace, name)
        printed = self.admin("create-agent", "--workspace", workspace, "--name", "lead", "--role", "admin", "--as", "ana")
        self.tokens["lead"] = re.search(r"fdm_\S+", printed)[0]
        self.run_server(free_port())
        self.seed()

    def serve_new(self, workspace, name):
        """An empty workspace, at the address that the README's quickstart has. It is read on the film."""
        self.found(workspace, name)
        with socket.socket() as s:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            s.bind(("127.0.0.1", 3000))  # Fails if something else answers there.
        self.run_server(3000, "localhost")
        return f"/w/{workspace}/board"

    def found(self, workspace, name):
        self.workspace = workspace
        self.admin("init", "--username", "ana", "--display-name", "Ana Lima", "--workspace", workspace,
                   "--workspace-name", name, "--language", self.language, stdin=PASSWORD + "\n")  # fmt: skip

    def run_server(self, port, host="127.0.0.1"):
        self.url = f"http://{host}:{port}"
        self.start(self.feedme, "serve", "--listen", f"127.0.0.1:{port}",
                   env=self.env(FEEDME_DB=str(self.home / "feedme.db")),
                   stdout=subprocess.DEVNULL, stderr=(self.work / "server.log").open("w"))  # fmt: skip

        def up():
            try:
                return urllib.request.urlopen(self.url + "/healthz")
            except OSError:
                return None

        wait_for("the server", up)

    def seed(self):
        """What the films that begin at work have on the board."""
        seed = [sys.executable, ROOT / "scripts/seed-demo.py", "--small", "--language", self.language]
        env = self.env(FEEDME_URL=self.url, FEEDME_TOKEN=self.tokens["lead"])
        subprocess.run(seed, env=env, check=True, stdout=subprocess.DEVNULL)
        for agent in ("api-agent", "web-agent"):
            self.tokens[agent] = self.cli("lead", "token", "create", agent).strip().splitlines()[-1]

    def cli(self, agent, *arguments):
        """What happens off camera. On camera, commands are typed in a terminal."""
        env = self.env(FEEDME_URL=self.url, FEEDME_TOKEN=self.tokens[agent])
        run = subprocess.run([self.feedme, *arguments], env=env, text=True, capture_output=True)
        if run.returncode:
            raise SystemExit(f"{agent}: feedme {' '.join(arguments)}: {run.stderr}")
        return run.stdout

    def json(self, agent, *arguments):
        return json.loads(self.cli(agent, *arguments, "--json"))

    # ---- The display ----

    def open_display(self, width, height):
        read, write = os.pipe()
        self.size = (width, height)
        self.start("Xvfb", "-displayfd", write, "-screen", "0", f"{width}x{height}x24", "-nolisten", "tcp",
                   pass_fds=[write], stderr=subprocess.DEVNULL)  # fmt: skip
        os.close(write)
        with os.fdopen(read) as numbers:
            self.display = ":" + numbers.readline().strip()

    def x_env(self, **more):
        return self.env(DISPLAY=self.display, **more)

    def xdo(self, *arguments):
        command = ["xdotool", *(str(argument) for argument in arguments)]
        return subprocess.run(command, env=self.x_env(), check=True, capture_output=True, text=True).stdout

    # ---- Terminals: xterm on a tmux session, which is how the script types and reads ----

    def tmux(self, *arguments):
        command = ["tmux", "-S", self.home / "tmux", "-f", "/dev/null", *arguments]
        return subprocess.run(command, env=self.x_env(), check=True, capture_output=True, text=True).stdout

    def open_terminal(self, agent, x, y, width, height, font):
        """`font` is the height of a line's letters in pixels. Returns the rectangle it got."""
        colours = [part for name, value in TERMINAL[self.theme].items() for part in ("-xrm", f"XTerm*{name}: {value}")]
        directory = self.home / agent
        directory.mkdir()
        # In a file, not in the environment: tmux gives every session that of the first.
        # An agent without a token signs in on the film. What `login` prints has the name of the file it writes.
        token = self.tokens.get(agent)
        signed_in = f"FEEDME_URL={self.url} FEEDME_TOKEN={token}" if token else "FEEDME_CONFIG=.config/feedme/config.json"
        (directory / "rc").write_text(
            f"export {signed_in}\n"
            "PS1='\\[\\e[33m\\]$\\[\\e[0m\\] '\nunset HISTFILE\n")  # fmt: skip
        shell = ["tmux", "-S", str(self.home / "tmux"), "-f", "/dev/null", "new-session", "-s", agent, "-c", str(directory),
                 "bash", "--noprofile", "--rcfile", str(directory / "rc"), ";", "set", "-g", "status", "off"]  # fmt: skip
        # A cell of DejaVu Sans Mono is 0.602 of the font's size wide and 1.164 high.
        columns, rows = int(width / math.ceil(font * 0.602)), int(height / math.ceil(font * 1.18))
        title = f"feedme-video-{agent}"
        self.start("xterm", "-T", title, "-fa", f"DejaVu Sans Mono:pixelsize={font}", "-b", "0", "-bw", "0", "+sb",
                   "-geometry", f"{columns}x{rows}+{x}+{y}", *colours, "-xrm", "XTerm*allowTitleOps: false", "-e", *shell,
                   env=self.x_env(), stderr=subprocess.DEVNULL)  # fmt: skip
        window = wait_for(title, lambda: self.window(title))
        wait_for(f"{agent}'s prompt", lambda: self.prompted(agent))
        shape = dict(line.split("=") for line in self.xdo("getwindowgeometry", "--shell", window).split())
        rectangle = (int(shape["X"]), int(shape["Y"]), int(shape["WIDTH"]), int(shape["HEIGHT"]))
        self.terminals[agent] = {"rectangle": rectangle, "columns": columns, "rows": rows}
        return rectangle

    def window(self, title):
        try:
            return self.xdo("search", "--name", f"^{title}$").split()[0]
        except (subprocess.CalledProcessError, IndexError):
            return None

    def screen(self, agent):
        return self.tmux("capture-pane", "-p", "-t", agent).rstrip().splitlines()

    def prompted(self, agent):
        try:
            return (self.screen(agent) or [""])[-1] == "$"
        except subprocess.CalledProcessError:
            return False

    def clear(self, *agents):
        for agent in agents:
            self.tmux("send-keys", "-t", agent, "C-l")

    def keys_to(self, *lines):
        """Commands to tmux over one connection: starting it for every letter would be too slow to type."""
        if not self.typist:
            anyone = next(iter(self.terminals))
            self.typist = self.start(
                "tmux", "-S", self.home / "tmux", "-C", "attach", "-f", "no-output,ignore-size", "-t", anyone,
                env=self.x_env(), stdin=subprocess.PIPE, stdout=subprocess.DEVNULL, text=True, bufsize=1,
            )  # fmt: skip
        self.typist.stdin.write(" ; ".join(lines) + "\n")

    def type_in(self, commands, pause=0.45, typed=None, seconds=1.8):
        """Types {agent: command} at the same time, calls `typed`, and presses Enter in all of them at once.

        It takes `seconds` at most, whatever the length."""
        start, at = clock.time(), 0
        # What is long goes faster.
        beat = min(0.045, seconds / max(map(len, commands.values())))
        for column in range(max(map(len, commands.values()))):
            for agent, command in commands.items():
                if column < len(command):
                    # As a number, there is nothing to quote.
                    self.keys_to(f"send-keys -t {agent} -H " + " ".join(f"{byte:x}" for byte in command[column].encode()))
            at += beat * (0.7 + self.random.random() * 0.6)
            clock.sleep(start + at - clock.time())
        if typed:
            typed()
        clock.sleep(pause)
        self.keys_to(*(f"send-keys -t {agent} Enter" for agent in commands))
        clock.sleep(0.15)
        for agent in commands:
            wait_for(f"{agent}'s command", lambda agent=agent: self.prompted(agent))

    # ---- The browser ----

    def open_browser(self, playwright, path, width, height, scale):
        """`width` and `height` are the page's, in pixels of the display, at the display's left edge."""
        # A window is never narrower than 500, so a phone's width takes the page's own zoom, of 125 %.
        narrow = width / scale < 500
        if narrow:
            scale /= 1.25
        browser = playwright.chromium.launch(
            headless=False,
            ignore_default_args=["--enable-automation"],
            env=self.x_env(XCURSOR_THEME="DMZ-White", XCURSOR_SIZE=str(round(20 * scale)),
                           **demo_language.browser_env(self.language)),
            args=["--window-position=0,0", f"--window-size={math.ceil(width / scale)},{math.ceil(height / scale) + 160}",
                  f"--force-device-scale-factor={scale}", "--hide-scrollbars", "--disable-infobars", "--test-type"],
        )  # fmt: skip
        context = browser.new_context(no_viewport=True, locale=self.language, color_scheme=self.theme)
        # Its only dictionary is English, which underlines every word in Portuguese.
        context.add_init_script("addEventListener('DOMContentLoaded', () => { document.documentElement.spellcheck = false; })")
        # In a scene that is played slower, it would blink faster than anybody's.
        context.add_init_script("addEventListener('DOMContentLoaded', () => document.documentElement.style.setProperty('caret-animation', 'manual'))")
        page = context.new_page()
        self.follow(page)
        page.goto(self.url + "/login")
        page.fill("[name=username]", "ana")
        page.fill("[name=password]", PASSWORD)
        page.click("button.primary")
        page.wait_for_url("**/w/**")
        self.go(path)
        self.browser_window = wait_for("the browser's window", lambda: self.xdo("search", "--onlyvisible", "--class", "chrom").split())[-1]
        self.xdo("windowfocus", "--sync", self.browser_window)
        if narrow:
            self.xdo("key", "--delay", 200, "ctrl+plus", "ctrl+plus")
            time.sleep(3)  # Until the bubble that says so is gone.
        self.scale = scale = page.evaluate("devicePixelRatio")
        # Where the page is on the display: ask it where it saw the mouse.
        page.evaluate("addEventListener('mousemove', e => window.seen = [e.clientX, e.clientY])")
        self.xdo("mousemove", 100, height // 2 + 60)
        wait_for("the mouse", lambda: page.evaluate("window.seen"))
        self.xdo("mousemove", 120, height // 2 + 80)
        time.sleep(0.3)
        seen = page.evaluate("window.seen")
        self.origin = (round(120 - seen[0] * scale), round(height // 2 + 80 - seen[1] * scale))
        self.mouse_at = (120, height // 2 + 80)
        self.move(width * 0.94, height * 0.94)  # Off the text.
        shown = page.evaluate("[innerWidth, innerHeight]")
        if shown[0] * scale < width - scale or shown[1] * scale < height - scale:
            raise SystemExit(f"the page is {shown} at {scale}, smaller than {width}x{height}")
        return (*self.origin, width, height)

    def follow(self, page):
        """This is the page that is seen from now on."""
        self.page = page
        page.set_default_timeout(8000 * clock.slow)
        session = page.context.new_cdp_session(page)
        session.send("Animation.enable")
        session.send("Animation.setPlaybackRate", {"playbackRate": 1 / clock.slow})

    def click_to_new_tab(self, target):
        """A link that opens in a tab of its own, which the browser shows in the place of this one."""
        with self.page.context.expect_page() as opened:
            self.click(target)
        self.follow(opened.value)

    def go(self, path):
        """Off camera. On camera, links are clicked."""
        self.page.goto(self.url + path)
        self.settled()

    def settled(self):
        self.page.wait_for_selector("html[data-stream=on]")

    def sees(self, target, count=1):
        wait_for(f"{count} of {target}", lambda: self.page.locator(target).count() == count, 8)

    def box(self, target):
        """An element's rectangle on the page, in pixels of the display."""
        locator = self.page.locator(target).first if isinstance(target, str) else target.first
        box = locator.bounding_box()
        if not box:
            raise SystemExit(f"{target} is not on the page")
        return tuple(box[side] * self.scale for side in ("x", "y", "width", "height"))

    # ---- The mouse and the keyboard, as a person has them ----

    def move(self, x, y, seconds=None):
        """To a point of the page, along a slight curve, slow at both ends."""
        x, y = self.origin[0] + x, self.origin[1] + y
        x0, y0 = self.mouse_at
        distance = math.hypot(x - x0, y - y0)
        if distance < 2:
            return
        seconds = seconds or min(1.1, 0.45 + distance / (1500 * self.scale / 1.25))
        steps, path = max(2, int(seconds * 60)), []
        for step in range(1, steps + 1):
            t = step / steps
            eased = t * t * t * (t * (6 * t - 15) + 10)
            bend = math.sin(math.pi * eased) * 0.06
            path += ["mousemove", round(x0 + (x - x0) * eased - (y - y0) * bend), round(y0 + (y - y0) * eased + (x - x0) * bend)]
            path += ["sleep", f"{seconds * clock.slow / steps:.4f}"]
        self.xdo(*path)
        self.mouse_at = (x, y)

    def leave(self):
        """Puts the mouse where nobody sees it."""
        self.mouse_at = (self.size[0] - 1, self.size[1] - 1)
        self.xdo("mousemove", *self.mouse_at)

    def bring(self, target):
        """Turns the wheel until the target is well inside the page."""
        for _ in range(40):
            _, y, _, height = self.box(target)
            shown = self.page.evaluate("innerHeight") * self.scale
            if y < shown * 0.12:
                button = 4
            elif y + height > shown * 0.86:
                button = 5
            else:
                break
            before = self.page.evaluate("scrollY")
            self.xdo("click", button)
            clock.sleep(0.16)
            # On a busy machine the page takes a while to move.
            end = time.monotonic() + 1
            while (now := self.page.evaluate("scrollY")) == before and time.monotonic() < end:
                time.sleep(0.05)
            if now == before:
                break  # The end of the page.
        clock.sleep(0.15)

    def settle(self, target, under):
        """Scrolls smoothly until the target is right under a bar. A turn of the wheel is too much for that."""
        (_, y, _, _), (_, bar_y, _, bar_h) = self.box(target), self.box(under)
        start, way = self.page.evaluate("scrollY"), (y - bar_y - bar_h) / self.scale - 10
        for step in range(1, 19):
            t = step / 18
            self.page.evaluate("top => scrollTo(0, top)", start + way * t * t * (3 - 2 * t))
            clock.sleep(0.03)

    def point(self, target, across=0.5):
        self.bring(target)
        x, y, width, height = self.box(target)
        self.move(x + width * across, y + height / 2)

    def click(self, target, across=0.5):
        self.point(target, across)
        clock.sleep(0.25)
        # The bar at the top stays over what scrolls: a click on it would do something else.
        at = [(place - origin) / self.scale for place, origin in zip(self.mouse_at, self.origin)]
        if not self.page.locator(target).first.evaluate("(e, [x, y]) => e.contains(document.elementFromPoint(x, y))", at):
            raise RuntimeError(f"something covers {target}")
        self.xdo("click", 1)

    def type(self, text):
        """Into the field that has the focus."""
        for word in re.findall(r"\S+\s*", text):
            self.xdo("type", "--clearmodifiers", "--delay", 45 * clock.slow, "--", word)
            clock.sleep(0.03 + self.random.random() * 0.06)
        typed = self.page.evaluate("document.activeElement.value")
        if typed != text:
            raise RuntimeError(f"the display's keyboard typed {typed!r} for {text!r}")

    # ---- The camera ----

    def picture(self, path):
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "x11grab", "-i", self.display, "-frames:v", "1", path], env=self.x_env())

    def record(self, path, top):
        """Starts filming the display, from `top` down. Returns when it did, on the clock of `time.time`."""
        width, height = self.size
        log = self.work / "x11grab.log"
        self.camera = self.start(
            "ffmpeg", "-hide_banner", "-y", "-f", "x11grab", "-framerate", f"{FPS}/{clock.slow}", "-video_size", f"{width}x{height - top}",
            "-draw_mouse", 1, "-grab_y", top, "-thread_queue_size", 32, "-i", self.display, "-c:v", "qtrle", "-g", 300, "-fps_mode", "cfr", path,
            env=self.x_env(), stdin=subprocess.PIPE, stderr=log.open("w"),
        )  # fmt: skip
        started = wait_for("the recording", lambda: re.search(r"start: ([\d.]+)", log.read_text()))
        wait_for("the first frame", lambda: "Press [q]" in log.read_text())
        return clock.time(float(started[1]))

    def cut(self):
        """Stops filming. Returns the part of the frames that came late, and were filled in with the one before."""
        self.camera.communicate(b"q", timeout=60)
        last = (self.work / "x11grab.log").read_text().replace("\r", "\n").strip().splitlines()
        progress = [line for line in last if line.startswith("frame=")][-1]
        late = int((re.search(r"dup=\s*(\d+)", progress) or [0, 0])[1])
        frames = int(re.search(r"frame=\s*(\d+)", progress)[1])
        return late / frames
