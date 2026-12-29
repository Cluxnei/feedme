#!/usr/bin/env python3
"""Fills a workspace with everything that is hard to show: to look at the UI, never for a demo.

Each text of `TEXTS` becomes a card's description, a comment and a page, and the files go where a text
shows them and where none does. It arrives as it does in real life: agents write through MCP and the command
line, and a person comments in the web UI. Only Python's standard library is needed, and a new workspace on
a local server:

    export FEEDME_PASSWORD=…                          # Ana's, for the comments in the web UI
    cargo run -- admin init --username ana --workspace hard <<<"$FEEDME_PASSWORD"
    export FEEDME_TOKEN=$(cargo run -- admin create-agent --workspace hard --name maestro --role admin --as ana)
    cargo run -- serve &
    scripts/seed-hard.py                              # FEEDME_URL is http://localhost:3000 unless set

The last things it writes are more projects. With `--one-project` there are none, and nothing on any page says that there could be.

`--write` goes on after that, a change every second or so, to look at the UI while an agent is writing.
FEEDME_BIN is the command line to use [default: target/debug/feedme].
"""

import argparse
import base64
import concurrent.futures
import http.cookiejar
import io
import json
import os
import re
import struct
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BASE = os.environ.get("FEEDME_URL", "http://localhost:3000").rstrip("/")
BIN = os.environ.get("FEEDME_BIN", os.path.join(ROOT, "target", "debug", "feedme"))
ESC = "\x1b"
FENCE = "```"


# ---- Texts ----

def fenced(language, text):
    return f"{FENCE}{language}\n{text}\n{FENCE}\n"


LONG_LINE = "SELECT " + ", ".join(f"orders.column_number_{n} AS c{n}" for n in range(60)) + " FROM orders;"
LONG_WORD = "Donaudampfschifffahrtselektrizitätenhauptbetriebswerkbauunterbeamtengesellschaft" * 4
LONG_URL = "https://example.com/search?" + "&".join(f"filter_{n}=value-{n * 7919}" for n in range(40))
LOG = "\n".join(
    f"2026-12-21T09:{n // 60 % 60:02}:{n % 60:02}Z {'ERROR' if n % 97 == 0 else 'INFO '} worker={n % 8} job={n * 31} ms={n * 13 % 480}"
    for n in range(700)
)

TEXTS = {
    "Headings of every level": "\n\n".join(
        [f"{'#' * n} Level {n}\n\nText under level {n}." for n in range(1, 7)]
        + ["Setext one\n===", "Setext two\n---", "## `code` in a *heading* with a [link](https://example.com)",
           "## Same heading", "One.", "## Same heading", "Two.", "#", "## " + "A very long heading " * 12,
           "- ## In a list\n\n> ## In a quote", "#No space, so no heading"]
    ),
    "Lists, nested eight deep": (
        "".join(f"{'  ' * n}- Level {n + 1}, with enough words to need a second line on a narrow screen\n" for n in range(8))
        + "\nText between.\n\n" + "".join(f"{'   ' * n}1. Step {n + 1}\n" for n in range(6))
        + "\n1. Loose\n\n   With a paragraph.\n\n2. And code:\n\n   ```sh\n   make test\n   ```\n\n3. Last\n\n"
        + "9998. Starts high\n9999. Goes on\n10000. Five digits\n\n* Star\n+ Plus\n- Minus\n\n-\n- \n- after two empty"
    ),
    "A list of 300 items": "\n".join(f"{n}. Item {n}" for n in range(1, 301)),
    "Task lists": (
        "- [ ] Open\n- [x] Done\n- [X] Done, capital\n  - [ ] Nested open\n    - [x] Nested done\n- Plain item among them\n"
        "- [ ] Loose, with a paragraph\n\n  Its second paragraph.\n\n- [ ] With `code`, **bold** and a [link](https://example.com)\n"
        "- [ ] " + "Long enough to wrap onto more than one line at any width. " * 4 + "\n\n1. [ ] Numbered\n2. [x] Numbered, done\n\n"
        "* [ ]\n* [] not a task\n"
    ),
    "Tables wider than the screen": (
        "| " + " | ".join(f"Column {n}" for n in range(1, 21)) + " |\n" + "|---" * 20 + "|\n"
        + "\n".join("| " + " | ".join(f"value {r}.{n}" for n in range(1, 21)) + " |" for r in range(6))
        + "\n\n| Left | Centre | Right |\n|:---|:---:|---:|\n| a | b | 1 |\n| longer text | longer text | 1,000,000 |\n"
        + "\n| Code | Pipe | Link | Break |\n|---|---|---|---|\n| `a \\| b` | \\| | [x](https://example.com) | one<br>two |\n"
        + f"\n| Word | URL |\n|---|---|\n| {LONG_WORD} | {LONG_URL} |\n\n| Only a header |\n|---|\n"
        + "\n| What | Why |\n|---|---|\n| short | " + "A cell with a whole paragraph in it, as people do. " * 8 + "|\n"
    ),
    "Code in many languages": "\n".join([
        fenced("rust", "fn main() {\n    let x: Vec<&'static str> = vec![\"<b>\", \"&amp;\"];\n    println!(\"{x:?}\");\n}"),
        fenced("python", "def f(x: int) -> str:\n\treturn f\"{x:>10}\"  # a tab before"),
        fenced("html", "<!DOCTYPE html>\n<script>alert('not run')</script>\n<!-- comment -->"),
        fenced("json", json.dumps({"key": [1, 2, {"deep": None}], "text": "ação 日本"}, indent=2, ensure_ascii=False)),
        fenced("sql", LONG_LINE),
        fenced("yaml", "on:\n  push: &anchor\n    branches: [main]"),
        fenced("c++", "template <typename T> std::vector<std::map<T, int>> v;"),
        fenced("mermaid", "graph TD\n  A[Start] --> B{Choice}\n  B -->|yes| C\n  B -->|no| D"),
        fenced("", "no language, one line of " + "x" * 600),
        fenced("rust,ignore title=\"src/main.rs\"", "// an info string with more in it"),
        "~~~\ntildes with ``` inside\n~~~\n", "    indented code\n      keeps its spaces\n",
        "````md\n```js\nnested fences\n```\n````\n", f"Inline: `{'a' * 200}`, `` a ` b ``, `<script>`.\n",
        "```\na fence that never ends\n\n# not a heading\n",
    ]),
    "A diff": fenced("diff", "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,4 +1,4 @@\n fn a() {\n-    old();\n+    new(\"" + "long " * 60 + "\");\n }"),
    "A log of 700 lines": "The job failed. The whole log:\n\n" + fenced("", LOG) + "\nAny idea?",
    "A log without a fence": LOG[:18_000],
    "Quotes in quotes": (
        "> One\n>> Two\n>>> Three\n>>>> Four\n>>>>> Five, with a long line that has to wrap somewhere on a phone, even this deep\n\n"
        "> A quote with\n>\n> - a list\n> - of two\n>\n> ```\n> and code\n> ```\n>\n> | a | b |\n> |---|---|\n> | 1 | 2 |\n\n"
        "> Lazy\ncontinuation\n\n> **Ana wrote:**\n> > Agreed.\n>\n> Then why?"
    ),
    "Footnotes": (
        "A claim[^1], another[^note], the first again[^1] and one that is nowhere[^missing].\n\n"
        "[^1]: The first note, with a [link](https://example.com).\n[^note]: A longer note.\n\n    With a second paragraph and `code`.\n\n"
        "[^unused]: Nobody points here.\n\nText after the notes.\n"
    ),
    "HTML pasted from elsewhere": (
        '<div align="center"><h1>Project</h1><img src="https://example.com/logo.png" width="200"></div>\n\n'
        "<details><summary>Logs</summary>\n\nHidden **text**.\n\n</details>\n\nPress <kbd>Ctrl</kbd>+<kbd>C</kbd>, H<sub>2</sub>O, x<sup>2</sup>, one<br>two<br/>three.\n\n"
        '<table><tr><td>cell</td></tr></table>\n\n<p style="color:red" onclick="x()">Styled</p>\n\n<!-- a comment -->\n\n'
        '<a href="https://example.com">anchor</a> &nbsp; &copy; &mdash; &lt;b&gt; &#128512; &notanentity;\n\n'
        '<iframe src="https://example.com"></iframe>\n<script>alert(1)</script>\n<style>body{display:none}</style>\n'
    ),
    "Copied from GitHub": (
        "> [!NOTE]\n> Useful information.\n\n> [!WARNING]\n> Urgent information.\n\n> [!TIP] Not an alert, with text here\n\n"
        "Fixes #123, see owner/repo#45 and a5c3785ed8d6a35868bc169f07e40e889087fd2e. cc @ana :tada: :+1:\n\n"
        "<details>\n<summary>Stack trace</summary>\n\n" + fenced("", "panic at src/main.rs:10") + "\n</details>\n\n"
        "https://github.com/rust-lang/rust/pull/1 and www.example.com\n\n- [x] #739\n- [ ] ~~Dropped~~ and ~one tilde~\n\n"
        "Water is H~2~O and 2^10^. Math: $\\sqrt{3x-1}+(1+x)^2$\n\n$$\\sum_{i=1}^n i$$\n"
    ),
    "Copied from Notion": (
        "# 🚀 Launch plan\n\n<aside>\n💡 A callout, as Notion exports it.\n\n</aside>\n\n"
        "| Name | Status | Date |\n| --- | --- | --- |\n| [Landing](Launch%20plan%201a2b3c/Landing%204d5e6f.md) | In progress | December 21, 2026 |\n\n"
        "- Toggle\n    \n    Content of the toggle, four spaces in.\n    \n    - Deeper\n        \n        And deeper.\n        \n\n"
        "![Screenshot 2026-12-20 at 10.15.32.png](Launch%20plan%201a2b3c/Screenshot_2026-12-20.png)\n"
    ),
    "Copied from Slack": (
        "Ana Lima  [10:32 AM]\n*bold in Slack* and _italic_ and ~struck~\nsecond line of the same message\nthird line\n\n"
        "• first bullet\n• second bullet\n    ◦ nested\n\n<https://example.com|a link> <@U012AB3CD> <!here> <#C012AB3CD|general>\n\n:white_check_mark: done :eyes:\n&gt; quoted\n"
    ),
    "Copied from a terminal, with colours": (
        f"{ESC}[32m✓{ESC}[0m passes {ESC}[1;31mFAIL{ESC}[0m src/a.test.ts\n\n"
        + fenced("", f"$ cargo test\n{ESC}[0m{ESC}[1m{ESC}[32m   Compiling{ESC}[0m feedme v1.1.0\n{ESC}[38;5;9merror{ESC}[0m: {ESC}[38;2;255;0;0mmismatched{ESC}[0m types\n"
                 f"progress 10%\rprogress 100%\n{ESC}]8;;https://example.com{ESC}\\a link{ESC}]8;;{ESC}\\\nbell\x07 back\x08space null-ish\x01\n"
                 "┌──────┬──────┐\n│ a    │ b    │\n├──────┼──────┤\n│ 日本 │ ação │\n└──────┴──────┘")
    ),
    "Emoji and their sequences": (
        "👍 👍🏽 👩‍💻 👨‍👩‍👧‍👦 🏳️‍🌈 🇧🇷 🇯🇵 1️⃣ ❤️ ❤ ☺︎ 🫠 🧑🏿‍🚀\n\n" + "👨‍👩‍👧‍👦" * 60 + "\n\n# 🎉 Heading 🎉\n\n- 🐛 list\n- ✅ list\n\n`👩‍💻` | **👍🏽** | :smile:\n"
    ),
    "Right to left, mixed in": (
        "مرحبا بالعالم، هذا نص عربي طويل بما يكفي ليلتف على أكثر من سطر واحد في شاشة ضيقة مع كلمة English في الوسط.\n\n"
        "שלום עולם, זה טקסט בעברית עם `code` ו-[קישור](https://example.com).\n\nEnglish with عربي inside, 123 and שלום at the end.\n\n"
        "- عنصر أول\n- עוד פריט\n\n> اقتباس\n\n| العمود | Column |\n|---|---|\n| قيمة | value |\n\n1. أولاً\n2. ثانياً\n\n"
        "An override: \u202egnp.exe\u202c and an isolate: \u2067abc\u2069.\n"
    ),
    "中文、日本語、한국어": (
        "这是一段很长的中文文本，没有空格，所以浏览器必须在任意字符处换行，而不是溢出屏幕。" * 5
        + "\n\n**これは太字です。**次の文は太字ではない。日本語のテキスト`コード`と[リンク](https://example.com)。\n\n"
        "한국어 문장은 띄어쓰기가 있습니다. **강조**와 *기울임*.\n\n- 项目一\n- 項目二\n\n# 標題\n\n全角　空格 ｆｕｌｌｗｉｄｔｈ\n"
    ),
    "Zero-width and other unseen characters": (
        "zero\u200bwidth\u200bspace, joi\u200dner, non\u200cjoiner, word\u2060joiner, soft\u00adhyphen, \ufeffbom, nbsp\u00a0here, thin\u2009space.\n\n"
        "Zalgo: Z\u0351\u036b\u0343\u036a\u0302\u036b\u033d\u034f\u0334\u0319a\u0321\u034el\u0359\u0332g\u0348o\u0316.\n\nLine\u2028separator and paragraph\u2029separator.\n\n"
        + "No\u200bspaces\u200bbut\u200bplaces\u200bto\u200bbreak\u200b" * 8 + "\n"
    ),
    "Words and lines that do not end": f"{LONG_WORD}\n\n{'=' * 300} \n\n{'https://example.com/' + 'a' * 500}\n\n**{LONG_WORD}**\n\n> {LONG_WORD}\n\n- {LONG_WORD}\n",
    "Links of every kind": (
        "Bare: https://example.com/path?q=1&r=2#frag, and in angle brackets <https://example.com/>.\n\nEnds a sentence: https://example.com/a.\n"
        "In parentheses (https://example.com/b), and with them https://example.com/Rust_(language).\n\n"
        f"Very long: {LONG_URL}\n\nAccents: https://example.com/ação/página?q=é and https://münchen.example/straße\n\n"
        "[Titled](https://example.com \"The title\"), [with (parentheses)](https://example.com/a_(b)), [escaped](https://example.com/a\\)b), "
        "[spaces](<https://example.com/a b>), [spaces, wrongly](https://example.com/a b), [reference][ref], [ref], [no such reference][nope].\n\n"
        "[ref]: https://example.com/reference 'Its title'\n\n"
        "[**bold** and `code`](https://example.com), [](https://example.com/empty), [empty target](), [heading](#same-heading), [root](/w/hard/wiki), [relative](other-page), "
        "[file](file:///etc/hosts), [javascript](javascript:alert(1)), [data](data:text/html,x), [mail](mailto:ana@example.com), [phone](tel:+15550100), ana@example.com\n\n"
        "[a link [with brackets] inside](https://example.com) and [link ![image](https://example.com/x.png) in it](https://example.com)\n"
    ),
    "Links to pages": (
        "[[no-such-page]], [[headings-of-every-level]], [[headings-of-every-level|with its own text]], [[Headings of every level]], [[headings-of-every-level#level-2]], "
        "[[]], [[ ]], [[a|b|c]], ![[headings-of-every-level]], `[[in code]]`, \\[[escaped]].\n\n| In a table |\n|---|\n| [[headings-of-every-level\\|text]] |\n\n[[" + "long name " * 20 + "]]\n"
    ),
    "Images from elsewhere, and ones that are not there": (
        "![external](https://example.com/picture.png)\n\n![](https://example.com/without-text.png)\n\n![gone](attachment:0197f000-0000-7000-8000-000000000000)\n\n"
        "![not an id](attachment:nope)\n\n![nothing]()\n\n![relative](./image.png)\n\n![inline](data:image/png;base64,iVBORw0KGgo=)\n\n[![badge](https://example.com/badge.svg)](https://example.com)\n"
    ),
    "Emphasis that people get wrong": (
        "**bold**text, **bold **text, *a*b*c*, snake_case_word, __dunder__, 2 * 3 * 4, \\*escaped\\*, ***both***, ~~**struck bold**~~, **unclosed\n\n"
        "Line one\nline two, one break\nline three  \nline four, after two spaces\\\nline five, after a backslash\n\n* * *\n\n---\n\n___\n"
    ),
    "Only spaces and breaks": "\n\n\n\nfirst\n\n\n\n\n\n\n\n\nsecond\n\n&nbsp;\n\n\n",
    "CRLF line breaks": "# Title\r\n\r\n- a\r\n- b\r\n\r\n```\r\ncode\r\n```\r\n\r\n| a | b |\r\n|---|---|\r\n| 1 | 2 |\r\n",
}

TITLES = [
    "x", "W" * 200, ("A title of the maximum length, with words. " * 5)[:200], LONG_WORD[:200], "👨‍👩‍👧‍👦 family 🇧🇷",
    "عنوان بالعربية with English", "English then עברית (1)", "很长的中文标题没有任何空格" * 8, "<b>bold</b> &amp; \"quotes\" 'too'",
    "`code` **bold** [link](https://example.com) [[page]]", "https://example.com/a/very/long/path/" + "x" * 100,
    "zero\u200bwidth", "#hash", "- dash", "../../etc/passwd", "%s %d {} ${x} {{y}}", "NULL", "0", "Ünïcödé ação ñ ß ﬁ Ⅷ",
]

LABELS = [["a"], ["x" * 32], ["ação", "日本語", "🐛"], [f"label-{n}" for n in range(20)]]


# ---- Files ----

def png(width, height, pixel, alpha=False):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    rows = b"".join(b"\0" + b"".join(bytes(pixel(x, y)) for x in range(width)) for y in range(height))
    header = struct.pack(">IIBBBBB", width, height, 8, 6 if alpha else 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


def stripes(x, y):
    return (40 + x % 200, 40 + y % 200, 160 if (x // 20 + y // 20) % 2 else 90)


def animated_gif():
    """Three frames of 40 by 40, one colour each. A clear code before every pixel keeps the codes at three bits."""
    frames = b""
    for colour in range(3):
        bits, count = 0, 0
        for code in [c for _ in range(1600) for c in (4, colour)] + [5]:
            bits |= code << count
            count += 3
        data = bits.to_bytes((count + 7) // 8, "little")
        blocks = b"".join(bytes([len(data[at:at + 255])]) + data[at:at + 255] for at in range(0, len(data), 255))
        frames += b"\x21\xf9\x04\x04\x32\0\0\0" + b"\x2c" + struct.pack("<HHHHB", 0, 0, 40, 40, 0) + b"\x02" + blocks + b"\0"
    palette = bytes([200, 60, 60, 60, 160, 60, 60, 60, 200, 0, 0, 0])
    return b"GIF89a" + struct.pack("<HHBBB", 40, 40, 0x91, 0, 0) + palette + b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0" + frames + b"\x3b"


def zipped():
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as archive:
        archive.writestr("ação/read me.txt", "hello")
    return data.getvalue()


PDF = b"%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[]/Count 0>>endobj\ntrailer<</Root 1 0 R>>\n"
WEBP = base64.b64decode("UklGRhoAAABXRUJQVlA4TA0AAAAvAAAAEAcQERGIiP4HAA==")
WIDE, TALL = png(4000, 60, stripes), png(60, 4000, stripes)
SEE_THROUGH = png(300, 200, lambda x, y: (0, 0, 0, 255 if (x - 150) ** 2 + (y - 100) ** 2 < 6000 else 0), alpha=True)
PICTURE = png(640, 400, stripes)

# What is shown in texts: the name of the file, and its bytes.
PICTURES = {
    "wide.png": WIDE,
    "tall.png": TALL,
    "one-pixel.png": png(1, 1, lambda x, y: (200, 40, 40)),
    "icon.png": png(16, 16, stripes),
    "see-through.png": SEE_THROUGH,
    "animated.gif": animated_gif(),
    "small.webp": WEBP,
    "huge.png": png(3000, 2000, lambda x, y: (x >> 4 & 255, y >> 3 & 255, 128)),
    "picture.png": PICTURE,
}

OTHERS = {
    "ação e reação (cópia) [final].pdf": PDF,
    "日本語のファイル.txt": "日本語\n".encode(),
    "with  spaces & signs #1 100% ?.txt": b"spaces",
    "x" * 196 + ".txt": b"200 characters",
    "y" * 260 + ".tar.gz": b"\x1f\x8b\x08\0\0\0\0\0",
    ".gitignore": b"target\n",
    "Makefile": b"all:\n\ttrue\n",
    "archive.zip": zipped(),
    "video.mp4": b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom" + b"\0" * 900_000,
    "page.html": b"<script>alert(document.domain)</script>",
    "drawing.svg": b'<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>',
    "server.log": (LOG * 20).encode(),
    "broken.png": PICTURE[:200],
    "really-text.png": b"this is not an image",
    "\u202egnp.exe": b"MZ\0\0",
    '"quoted" \'name\'.txt': b"quotes",
    "same-name.txt": b"one",
}


# ---- Who writes ----

class Api:
    def __init__(self, token, workspace=None):
        self.token, self.workspace = token, workspace

    def __call__(self, method, path, body=None, content=None):
        prefix = f"/workspaces/{self.workspace}" if self.workspace else ""
        data = content if content is not None else None if body is None else json.dumps(body).encode()
        headers = {"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"}
        request = urllib.request.Request(f"{BASE}/api/v1{prefix}{path}", method=method, data=data, headers=headers)
        with urllib.request.urlopen(request) as response:
            text = response.read()
        return json.loads(text) if text else None

    def attach(self, path, name, content):
        return self("POST", f"{path}/attachments?name={urllib.parse.quote(name)}", content=content)["id"]


class Mcp:
    def __init__(self, token):
        self.token = token

    def __call__(self, tool, **arguments):
        call = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": arguments}}
        headers = {
            "Authorization": f"Bearer {self.token}", "Content-Type": "application/json",
            "Accept": "application/json, text/event-stream",
        }
        request = urllib.request.Request(f"{BASE}/mcp", data=json.dumps(call).encode(), headers=headers)
        with urllib.request.urlopen(request) as response:
            answer = json.load(response)
        if "result" not in answer or answer["result"].get("isError"):
            raise RuntimeError(f"{tool}: {json.dumps(answer)[:500]}")
        return "".join(part.get("text", "") for part in answer["result"]["content"])

    def attach(self, name, content, **to):
        """As an agent does: attach_file gives an address, and curl sends the file there."""
        address = re.search(r"curl -sS -T 'FILE' (\S+)", self("attach_file", **to)).group(1)
        request = urllib.request.Request(address + urllib.parse.quote(name), method="PUT", data=content)
        with urllib.request.urlopen(request) as response:
            return re.search(r"[0-9a-f]{8}-[0-9a-f-]{27}", response.read().decode()).group(0)


class Cli:
    def __init__(self, token):
        self.env = {**os.environ, "FEEDME_URL": BASE, "FEEDME_TOKEN": token}

    def __call__(self, *arguments, text=None):
        run = subprocess.run([BIN, *arguments[:2], "--json", *arguments[2:]], env=self.env, input=text, text=True, capture_output=True)
        if run.returncode:
            raise RuntimeError(f"feedme {' '.join(arguments[:2])}: {run.stderr[:500]}")
        return json.loads(run.stdout) if run.stdout.strip() else None


class Web:
    """A person's browser, for the only thing they write there."""

    def __init__(self, workspace, username, password):
        self.workspace = workspace
        self.http = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
        login = self.field(self.http.open(f"{BASE}/login").read().decode(), "csrf")
        form = urllib.parse.urlencode({"csrf": login, "username": username, "password": password}).encode()
        self.http.open(urllib.request.Request(f"{BASE}/login", data=form, headers={"Origin": BASE}))

    @staticmethod
    def field(page, name):
        return re.search(rf'name="{name}" value="([^"]*)"', page).group(1)

    def comment(self, card, body, images=()):
        page = self.http.open(f"{BASE}/w/{self.workspace}/cards/{card}").read().decode()
        form = page[page.index('class="comment-form"'):]
        line = "feedme-boundary-7f3a"
        parts = []
        # A browser sends the breaks of a text as CRLF.
        body = body.replace("\r\n", "\n").replace("\n", "\r\n")
        for name, value in [("csrf", self.field(form, "csrf")), ("author", self.field(form, "author")), ("body", body)]:
            parts.append(f'--{line}\r\nContent-Disposition: form-data; name="{name}"\r\n\r\n{value}\r\n'.encode())
        for name, content in images:
            head = f'--{line}\r\nContent-Disposition: form-data; name="images"; filename="{name}"\r\nContent-Type: image/png\r\n\r\n'
            parts.append(head.encode() + content + b"\r\n")
        data = b"".join(parts) + f"--{line}--\r\n".encode()
        headers = {"Content-Type": f"multipart/form-data; boundary={line}", "Origin": BASE}
        self.http.open(urllib.request.Request(f"{BASE}/w/{self.workspace}/cards/{card}", data=data, headers=headers))


def tried(what, act, *arguments, **named):
    """None if it was refused, which is said: a refusal is a finding, or as it should be."""
    try:
        return act(*arguments, **named)
    except urllib.error.HTTPError as error:
        print(f"refused: {what}: {error.code} {error.read().decode()[:200]}")
    except (RuntimeError, urllib.error.URLError) as error:
        # The second is a server that hangs up on a file as soon as it knows its size.
        print(f"refused: {what}: {error}")
    return None


def key_of(answer):
    return re.search(r"\b[A-Z][A-Z0-9]*-\d+\b", answer).group(0)


# ---- What is written ----

def write_text(mcp, cli, web, number, title, text):
    """One text everywhere, by turns through MCP and the command line."""
    by_mcp = number % 2
    if by_mcp:
        answer = tried(title, mcp, "create_card", title=title, description=text)
        card = answer and key_of(answer)
        tried(f"page {title}", cli, "page", "create", title, "--body-file", "-", text=text)
    else:
        answer = tried(title, cli, "card", "create", title, "--body-file", "-", text=text)
        card = answer and answer["key"]
        tried(f"page {title}", mcp, "create_page", title=title, body=text)
    if card:
        tried(f"comment, web: {title}", web.comment, card, text[:19_000])
        tried(f"comment, MCP: {title}", mcp, "comment_on_card", card=card, body=text[:19_000])


def write_long_page(mcp):
    log = "# A log\n\n" + fenced("", "\n".join(f"{n:05} {'ok' if n % 50 else 'FAILED'} step {n}" for n in range(9000)))
    tried("page of a long log", mcp, "create_page", title="A log of 9000 lines", body=log)


def write_titles(mcp, cli):
    for number, title in enumerate(TITLES):
        labels = LABELS[number % len(LABELS)]
        tried(f"card {title[:30]}", mcp, "create_card", title=title, labels=labels, description="Its title is what matters.")
        tried(f"page {title[:30]}", cli, "page", "create", "--body", "Its title is what matters.", "--", title)


def write_files(api, mcp, web):
    """Images before and after the text, several, removed later; and every other kind of file."""
    shown = key_of(mcp("create_card", title="Images in a description", description="They come in a moment."))
    ids = {name: mcp.attach(name, data, card=shown) for name, data in PICTURES.items()}
    text = "Each on its own:\n\n" + "\n\n".join(f"**{name}**\n\n![{name}](attachment:{id})" for name, id in ids.items())
    row = " ".join(f"![{name}](attachment:{ids[name]})" for name in ("icon.png", "one-pixel.png", "picture.png", "see-through.png"))
    text += f"\n\nIn a line: before {row} after.\n\n- in a list ![in a list](attachment:{ids['picture.png']})\n\n"
    text += f"| In a table | |\n|---|---|\n| ![wide](attachment:{ids['wide.png']}) | ![tall](attachment:{ids['tall.png']}) |\n\n"
    text += f"[A link to one](attachment:{ids['picture.png']}), [![one in a link](attachment:{ids['icon.png']})](https://example.com), ![](attachment:{ids['picture.png']})\n"
    mcp("update_card", card=shown, description=text)
    tried("images, commented", mcp, "comment_on_card", card=shown, body=text)
    tried("images, in the web UI", web.comment, shown, "Two of mine.", [("a.png", PICTURE), ("b.png", TALL)])
    tried("an image alone", web.comment, shown, "", [("alone.png", SEE_THROUGH)])

    page = json.loads(json.dumps(api("POST", "/pages", {"title": "Images in a page", "body": "First the text."})))["slug"]
    ids = {name: mcp.attach(name, data, page=page) for name, data in PICTURES.items()}
    body = "# Images\n\n" + "\n\n".join(f"## {name}\n\n![{name}](attachment:{id})" for name, id in ids.items())
    mcp("edit_page", page=page, base_version=1, body=body)

    gone = key_of(mcp("create_card", title="An image that was removed later"))
    lost = mcp.attach("lost.png", PICTURE, card=gone)
    mcp("update_card", card=gone, description=f"Before.\n\n![the lost one](attachment:{lost})\n\n[a link to it](attachment:{lost})\n\nAfter.")
    mcp("attach_file", remove=lost)

    many = key_of(mcp("create_card", title="Files of every kind", description="Nothing in the text shows them."))
    ids = {name: tried(f"file {name[:40]}", mcp.attach, name, data, card=many) for name, data in OTHERS.items()}
    tried("the same name again", mcp.attach, "same-name.txt", b"two", card=many)
    tried("no name", api, "POST", f"/cards/{many}/attachments", content=b"nameless")
    tried("an empty name", api, "POST", f"/cards/{many}/attachments?name=", content=b"nameless")
    tried("an empty file", api, "POST", f"/cards/{many}/attachments?name=empty.txt", content=b"")
    tried("11 MB", api, "POST", f"/cards/{many}/attachments?name=big.bin", content=b"\0" * (11 << 20))
    tried("too many pixels", api, "POST", f"/cards/{many}/attachments?name=bomb.png", content=png(1, 1, stripes).replace(struct.pack(">II", 1, 1), struct.pack(">II", 40_000, 40_000), 1))
    links = "\n\n".join(f"- [see it](attachment:{id})\n- ![as an image](attachment:{id})" for id in ids.values() if id)
    tried("links to files", mcp, "comment_on_card", card=many, body=links)
    crowd = key_of(mcp("create_card", title="Sixty files"))
    for number in range(60):
        mcp.attach(f"screenshot {number:02}.png", png(120, 90, lambda x, y: (number * 4, x, y)), card=crowd)


def write_history(mcp, cli):
    """A page with versions whose differences are hard to show."""
    body = "# History\n\nOne line.\n\n" + "\n".join(f"Line {n}" for n in range(200))
    page = cli("page", "create", "A page with history", "--body-file", "-", text=body)["slug"]
    changes = [
        body.replace("Line 100", LONG_WORD), body.replace("One line.", f"One line, {ESC}[31mcoloured{ESC}[0m."), body.replace("\n", "\r\n"),
        TEXTS["Right to left, mixed in"], TEXTS["中文、日本語、한국어"], TEXTS["Tables wider than the screen"], "", "x", body + " ", LOG,
    ]
    for version, text in enumerate(changes, 1):
        tried(f"version {version + 1}", mcp, "edit_page", page=page, base_version=version, body=text, summary=f"Change {version}: " + "why " * version * 3)


def write_mentions(mcp, web):
    """The keys of cards in every place that a text has, and in those that are none."""
    a, b, old = (key_of(mcp("create_card", title=title)) for title in (
        "Cited everywhere", "عنوان <b>cited</b> [with](https://example.com) " + "long words " * 14, "Cited, then archived"))
    text = (
        f"{a}, ({a}), {a}. {a}: \"{a}\" {a}/{b} {a}-{b} #{a} {a}? **{a}** *{a}* ~~{a}~~ {a.lower()} {a}'s\n\n{old} is archived, {a.split('-')[0]}-99999 is none.\n\n"
        f"Not here: `{a}`, x{a}, {a}x, {a}.txt, {a}_b, https://example.com/{a}, https://example.com/?q={a}&x=1, [a link with {a}](https://example.com), ![{a}](https://example.com/x.png), ana+{a}@example.com\n\n"
        f"看{a}然后，「{a}」。{a}を見て {a}에서 انظر {a} الآن، ראו {a}. 👩‍💻{a}👍\n\n# {a} in a heading\n\n- [ ] {a}\n- {b}\n\n> {b}\n\n| Card | |\n|---|--:|\n| {a} | {b} |\n\n"
        + fenced("", a) + f"\n<b>{a}</b> \\{a} {a[:-1]}\\{a[-1]}\n"
    )
    key = key_of(mcp("create_card", title="Links to cards", description=text))
    web.comment(key, text)
    mcp("create_page", title="Links to cards", body=text, card=key)
    mcp("comment_on_card", card=a, body=f"It mentions itself, {a}.")
    for number in range(30):
        mcp("create_card", title=f"Mentions it, {number}", description=f"See {a}.")
    mcp("update_card", card=old, archived=True)


def write_ordinary(mcp, count):
    """Enough of the rest for the lists to go on."""
    for number in range(count):
        priority = ["none", "low", "medium", "high", "urgent"][number % 5]
        key = key_of(mcp("create_card", title=f"Ordinary card {number}", priority=priority, labels=[f"area-{number % 7}"]))
        if number % 3 == 0:
            mcp("claim_card", card=key)
            if number % 2:
                mcp("update_claim", card=key, action="complete")
        if number % 2 == 0:
            mcp("create_page", title=f"Ordinary page {number}", body=f"See [[ordinary-page-{number - 2}]].", card=key)


# Frames that are hard on the page around them, or that try to be. Some of it asks for example.com, which nothing should.
HARD_FRAMES = {
    "No doctype, no style, only words": "Just <b>words</b>, and a <a href='https://example.com' target='_top'>link out</a>.",
    "Taller than its frame <b>and with tags in its title</b>, which goes on for longer than any title has to, "
    "so that it is cut somewhere": "<h1>Top</h1>" + "<p>Scroll me.</p>" * 200 + "<h1>End</h1>",
    "عنوان من اليمين إلى اليسار": "<body dir=rtl><h1>مرحبا</h1><p>نص من اليمين إلى اليسار</p>",
    "SemNenhumEspaçoParaQuebrarATituloQueContinuaEContinuaAteOFim": "<body style='background:#000;color:#0f0'><pre>" + "x" * 900,
    "Wants everything": """<body style="font:16px sans-serif"><p id=o>…</p><img src="https://example.com/a.png" alt="no picture">
        <script>o.textContent='cookie: ';try{o.textContent+=document.cookie}catch(e){o.textContent+=e.name}
        fetch('https://example.com').catch(e=>o.textContent+=', fetch: '+e.name);
        try{top.location='https://example.com'}catch(e){o.textContent+=', top: '+e.name}</script>""",
    "Takes the keyboard": "<body><input id=i autofocus><p>I ask for the focus again and again.</p>"
        "<script>const d=document.body.appendChild(document.createElement('dialog'));d.textContent='Mine!';"
        "setInterval(()=>{d.close();d.showModal()},300)</script>",
    "Never still": """<body style="margin:0;overflow:hidden;background:#111"><canvas id=c></canvas><script>
        const x=c.getContext('2d');c.width=innerWidth;c.height=innerHeight;let t=0;(function f(){t+=.02;
        x.fillStyle='#1114';x.fillRect(0,0,c.width,c.height);for(let i=0;i<400;i++){x.fillStyle=`hsl(${i+t*40} 90% 60%)`;
        x.fillRect(c.width/2+Math.cos(t+i)*i,c.height/2+Math.sin(t*1.3+i)*i*.7,4,4)}requestAnimationFrame(f)})()</script>""",
}


def write_canvases(mcp, cli):
    """One canvas with what is hard, one with as many frames as fit, and an empty one."""
    hard = cli("canvas", "create", "Hard <i>frames</i> " + "with a name that goes on")["slug"]
    for title, body in HARD_FRAMES.items():
        mcp("publish_frame", canvas=hard, title=title, body=body, width=640, height=420)
    mcp("publish_frame", canvas=hard, title="An SVG without its namespace", kind="svg", width=300, height=300,
        body='<svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4" fill="tomato"/></svg>')
    mcp("publish_frame", canvas=hard, title="The smallest", body="x", width=40, height=40)
    mcp("publish_frame", canvas=hard, title="Far away", body="<h1>Here!</h1>")
    far = next(frame for frame in cli("frame", "list", hard)["items"] if frame["title"] == "Far away")
    cli("frame", "move", far["id"], "--x", "20000", "--y=-8000")
    many = cli("canvas", "create", "Two hundred")["slug"]
    for number in range(200):
        colour = f"hsl({number * 47 % 360} 70% 80%)"
        mcp("publish_frame", canvas=many, title=f"Frame {number}", body=f"<body style='background:{colour}'><h1>{number}")
    cli("canvas", "create", "Nothing on it yet")


def write_projects(admin, cli):
    """More projects, last: from then on, whoever creates something has to say in which."""
    first = cli("project", "list")["items"][0]["slug"]
    cli("project", "create", "Site")
    cli("project", "create", "Aplicativo para celular e tablet da Livraria Horizonte Azul", "--slug", "app")
    cli("project", "create", "مشروع <b>right to left</b>", "--slug", "rtl")
    cli("project", "create", "Nothing in it yet", "--slug", "empty")
    cli("project", "create", "Done with", "--slug", "old")
    for project in ("site", "app", "rtl", "old"):
        for number in range(12):
            title = f"{project}: card {number} " + "with a longer title " * (number % 4)
            key = cli("card", "create", title, "--project", project, "--labels", project)["key"]
            if number % 4 == 1 and project != "old":
                cli("card", "claim", key)
        parent = cli("page", "create", f"How {project} works", "--project", project, "--body", f"Its first card is {key}.")
        cli("page", "create", f"Decisions of {project}", "--project", project, "--parent", parent["slug"], "--body", "[[home]]")
        cli("page", "create", f"Notes of {project}", "--project", project, "--loose", "--body", "Loose.")
    # Everything that moves from one to another.
    cli("board", "create", "Second board", "--project", "site")
    cli("board", "create", "Goes to the site", "--project", first)
    cli("board", "move", "Goes to the site", "--to", "site")
    cli("card", "move", cli("card", "list", "--project", "rtl")["items"][0]["key"], "--project", "site")
    cli("page", "move", "notes-of-rtl", "--project", "site")
    cli("page", "move", "decisions-of-app", "--parent", "how-site-works")
    cli("project", "rename", "rtl", "--slug", "right-to-left")
    admin("PATCH", "/projects/old", {"archived": True})


def keep_writing(mcp, card, projects):
    print("writing until you stop it: ctrl-c")
    number = 0
    while True:
        number += 1
        mcp("comment_on_card", card=card, body=f"Still at it, {number}.")
        mcp("create_card", title=f"Written while you look, {number}", project=projects[number % len(projects)])
        time.sleep(1)


def main():
    parser = argparse.ArgumentParser(description="Fills a workspace with everything that is hard to show.")
    parser.add_argument("--write", action="store_true", help="only go on writing, in a workspace that this filled")
    parser.add_argument("--one-project", action="store_true", help="leave the workspace with the one project it has")
    arguments = parser.parse_args()
    token, password = os.environ.get("FEEDME_TOKEN"), os.environ.get("FEEDME_PASSWORD")
    if not token or not password:
        sys.exit("set FEEDME_TOKEN to an admin agent's token, and FEEDME_PASSWORD to Ana's password")
    if urllib.parse.urlsplit(BASE).hostname not in ("localhost", "127.0.0.1"):
        sys.exit("only on a local server: this is no content for anyone to find")
    workspace = Api(token)("GET", "/me")["workspace"]
    admin = Api(token, workspace)
    filled = admin("GET", "/cards?limit=1")["items"]
    if arguments.write:
        try:
            projects = [project["slug"] for project in admin("GET", "/projects")["items"]]
            return keep_writing(Mcp(token), filled[0]["key"], projects)
        except KeyboardInterrupt:
            return None
    if filled:
        sys.exit(f"{workspace} already has content: use a new workspace")

    secrets = {}
    for name in ("mcp-agent", "cli-agent"):
        admin("POST", "/agents", {"name": name, "role": "member"})
        secrets[name] = admin("POST", f"/agents/{name}/tokens", {"label": "hard"})["secret"]
    mcp, cli = Mcp(secrets["mcp-agent"]), Cli(secrets["cli-agent"])
    web = Web(workspace, os.environ.get("FEEDME_USERNAME", "ana"), password)
    # Together, since they do not depend on each other and most of the time is spent waiting.
    with concurrent.futures.ThreadPoolExecutor(8) as together:
        jobs = [
            together.submit(write_files, admin, mcp, web),
            together.submit(write_history, mcp, cli),
            together.submit(write_ordinary, mcp, 60),
            together.submit(write_titles, mcp, cli),
            together.submit(write_long_page, mcp),
            together.submit(write_mentions, mcp, web),
            together.submit(write_canvases, mcp, cli),
        ]
        jobs += [together.submit(write_text, mcp, cli, web, number, *text) for number, text in enumerate(TEXTS.items())]
    for job in jobs:
        job.result()
    if not arguments.one_project:
        write_projects(admin, cli)
    print(f"{workspace}: filled. {BASE}/w/{workspace}/")
    return None


if __name__ == "__main__":
    main()
