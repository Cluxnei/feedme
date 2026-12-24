#!/usr/bin/env python3
"""Looks at the texts of the web UI, for who translates them and for CI. Standard library only.

    python3 scripts/texts.py                 # every language: what is wrong, and what is missing or old
    python3 scripts/texts.py check es        # one, with each text named
    python3 scripts/texts.py sync es         # writes texts/es.toml again: every text in order, with its notes
    python3 scripts/texts.py keep es KEY…    # the English changed, and what the translation says is still right

What is wrong fails. What is missing or older than its English does not, but in English and Portuguese, which have
every text. docs/translating.md is the guide, and build/texts.rs has the same rules for what a translation cannot change.
"""

import argparse
import re
import sys
import tomllib
import unicodedata
from collections import Counter
from pathlib import Path

TEXTS = Path(__file__).resolve().parent.parent / "texts"
WRITTEN = ("en", "pt-BR")
# Names that are the same in every language, which a translation has if its English does.
NAMES = ("feedme", "MCP", "CLI", "SHA-256", "UTC", "Claude Code", "Codex", "Cursor", "Gemini CLI", "PowerShell")
# The same, wherever they stand in a sentence: docs/brand.md.
KEPT = ("wiki", "token")
# What a language's own [terms] are for. docs/translating.md says what each one is.
TERMS = ("agent human board card column label comment page workspace claim release lease expire sign_of_life silent code "
"loose_page to_do in_progress done viewer member admin instance archive restore suspend ban reinstate report").split()
# Forms for one number alone, which can say it in words: “one page”. Any other needs {count}.
ONE_NUMBER = {
    **{language: {"one"} for language in "en pt-BR es de it nl pl tr".split()},
    "ar": {"zero", "one", "two"},
}
PIECE = re.compile(r"\{([a-z0-9_]+)\}|<(/?)([a-z0-9_]+)>")
# They change the order of letters without being seen. {placeholders} are kept apart by feedme itself.
HIDDEN = re.compile("[\u200b\u200e\u200f\u202a-\u202e\u2060-\u2069\ufeff\x00-\x09\x0b-\x1f]")
LINE = re.compile(r'(?:\[[\w.-]+\]|[\w.-]+ = "(?:[^"\\]|\\["\\n]|\\u[0-9a-fA-F]{4})*")')


# How sizes are counted, and the text that has each in `common`.
UNITS = {"KB": "kilobytes", "MB": "megabytes", "GB": "gigabytes"}


class Wrong(Exception):
    pass


def read(path):
    """The part of TOML that build/texts.rs reads: headers, comments, and texts on one line."""
    source = path.read_text(encoding="utf-8")
    for at, line in enumerate(source.splitlines(), 1):
        line = line.strip()
        if line and not line.startswith("#") and not LINE.fullmatch(line):
            raise Wrong(f"{path.name}:{at}: a line is [section.name] or key = \"text\", with \\\" for a quotation mark: {line}")
    try:
        return tomllib.loads(source)
    except tomllib.TOMLDecodeError as error:
        raise Wrong(f"{path.name}: {error}") from None


def languages():
    return read(TEXTS / "languages.toml")


def entries(table):
    """`section.name` and what is under it."""
    return {
        f"{section}.{name}": entry
        for section, names in table.items()
        if section not in ("language", "terms")
        for name, entry in names.items()
        if isinstance(entry, dict)
    }


def forms(entry, code):
    """What an entry says in a language, by the form of the plural. {} if nothing."""
    text = entry.get(code, "")
    found = text if isinstance(text, dict) else {"other": text}
    return {form: said for form, said in found.items() if said}


def source():
    return entries(read(TEXTS / "en.toml"))


def required():
    lines = (TEXTS / "required.txt").read_text(encoding="utf-8").splitlines()
    return [line for line in lines if line and not line.startswith("#")]


def shape(text):
    """What a translation cannot change: names of placeholders, tags, and what is to be typed or run."""
    names, tags, typed, opened = set(), [], [], None
    for piece in PIECE.finditer(text):
        name, closing, tag = piece.groups()
        if name:
            names.add(name)
        elif not closing:
            if opened:
                raise Wrong(f"<{tag}> begins inside <{opened[0]}>")
            opened = (tag, piece.end())
            tags.append(tag)
        else:
            if not opened or opened[0] != tag:
                raise Wrong(f"</{tag}> ends what did not begin")
            if tag == "code":
                typed.append(text[opened[1] : piece.start()])
            opened = None
    if opened:
        raise Wrong(f"<{opened[0]}> has no end")
    if stray := re.search(r"[{}<>]", PIECE.sub("", text)):
        raise Wrong(f"“{stray[0]}” is only for {{placeholders}} and <tags>")
    typed += text.split("`")[1::2]
    signs = {sign: text.count(sign) for sign in ("`", "$", "|", "://")}
    return names, Counter(tags), Counter(typed), signs


def width(text):
    """In characters of the Latin alphabet: those of Chinese, Japanese and Korean are twice as wide."""
    text = PIECE.sub(lambda piece: "00" if piece[1] else "", text)
    return sum(
        0 if unicodedata.category(letter)[0] == "M" else 2 if unicodedata.east_asian_width(letter) in "WF" else 1 for letter in text
    )


def look(code, plurals, english, said, room):
    """Everything wrong with one translation, which was made from `english`."""
    wrong = []
    wanted = shape(english["other"])
    plural = "count" in wanted[0]
    if plural and set(said) != set(plurals):
        lacks, extra = sorted(set(plurals) - set(said)), sorted(set(said) - set(plurals))
        wrong.append(
            f"the plurals of this language are {', '.join(plurals)}"
            + (f"; missing: {', '.join(lacks)}" if lacks else "")
            + (f"; not one of them: {', '.join(extra)}" if extra else "")
        )
    elif not plural and set(said) != {"other"}:
        wrong.append(f"it has no {{count}}, so no plurals either: {code} = \"…\"")
    for form, text in said.items():
        where = f"{form}: " if plural else ""
        try:
            names, tags, typed, signs = shape(text)
        except Wrong as error:
            wrong.append(f"{where}{error}")
            continue
        may_lack = {"count"} if plural and form in ONE_NUMBER.get(code, ()) else set()
        if lacks := wanted[0] - names - may_lack:
            wrong.append(f"{where}missing {', '.join('{' + name + '}' for name in sorted(lacks))}")
        if extra := names - wanted[0]:
            wrong.append(f"{where}the English has no {', '.join('{' + name + '}' for name in sorted(extra))}")
        if tags != wanted[1]:
            has = " ".join(f"<{tag}>" for tag in wanted[1].elements()) or "none"
            wrong.append(f"{where}its tags are not those of the English: {has}")
        elif typed != wanted[2]:
            gone = (wanted[2] - typed) or (typed - wanted[2])
            wrong.append(f"{where}what is typed stays as it is: “{next(iter(gone))}”")
        elif signs != wanted[3]:
            wrong.append(f"{where}it has not as many of ` $ | :// as the English")
        if english["other"].count("\n") != text.count("\n"):
            wrong.append(f"{where}its lines (\\n) are not as many as in English")
        if text != text.strip():
            wrong.append(f"{where}a space at its beginning or its end")
        if HIDDEN.search(text):
            wrong.append(f"{where}a character that cannot be seen: U+{ord(HIDDEN.search(text)[0]):04X}")
        if unicodedata.normalize("NFC", text) != text:
            wrong.append(f"{where}accents apart from their letters: write it in Unicode’s NFC")
        for name in NAMES:
            if re.search(rf"\b{name}\b", english["other"]) and name not in text:
                wrong.append(f"{where}“{name}” is not translated")
        for name in KEPT:
            if re.search(rf"\b{name}\b", english["other"], re.I) and name not in text.lower():
                wrong.append(f"{where}“{name}” is not translated")
        if room and width(text) > int(room):
            wrong.append(f"{where}{width(text)} characters, and there is room for {room}: “{text}”")
    return wrong


def quoted(text):
    text = text.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n")
    return '"' + re.sub("[\u00a0\u202f]", lambda space: f"\\u{ord(space[0]):04x}", text) + '"'


def lines(code, said):
    if set(said) == {"other"}:
        return [f"{code} = {quoted(said['other'])}"]
    return [f"{code}.{form} = {quoted(text)}" for form, text in said.items()]


def comment(text):
    out, line = [], "#"
    for word in text.split(" "):
        if len(line) + 1 + len(word) > 118:
            out.append(line)
            line = "#"
        line += " " + word
    return [*out, line]


def is_theirs(key, code):
    """/design is for whoever works on feedme: it is only in the two languages that they write."""
    return code in WRITTEN or not key.startswith("design.")


def sync(code, keep=()):
    about = languages()[code]
    path = TEXTS / f"{code}.toml"
    english_table = read(TEXTS / "en.toml")
    english = entries(english_table)
    table = read(path) if path.exists() else {}
    own = entries(table)
    plurals = about["plurals"].split()
    out = [
        f"# The web UI in {about['english']}: docs/translating.md says how to translate and to correct it.",
        f"# Change only the lines that begin with `{code}`. Then: python3 scripts/texts.py check {code}",
        *(comment("Plurals: " + about["numbers"]) if "numbers" in about else []),
        "",
        "[language]",
        "# Who has read all of it as a native speaker, and when. Empty: nobody yet, and it was made by an AI.",
        f"reviewed = {quoted(table.get('language', {}).get('reviewed', ''))}",
        "",
        "[terms]",
        "# The word this language has for each, in every text. Decide them first. Add whatever else needs to be said once.",
    ]
    terms = dict.fromkeys(TERMS, "") | table.get("terms", {})
    out += [f"{term} = {quoted(word)}" for term, word in terms.items()]
    section = None
    for key, entry in english.items():
        if not is_theirs(key, code):
            continue
        if key.split(".")[0] != section:
            section = key.split(".")[0]
            out += ["", "", f"# ---- {section} ----", *comment(english_table[section].get("note", ""))]
        now, mine = forms(entry, "en"), own.get(key, {})
        said, before = forms(mine, code), forms(mine, "en")
        was = mine.get("was", "")
        if key in keep or not said:
            was = ""
        elif before and before != now:
            was = was or before["other"]
        out += ["", f"[{key}]"]
        if "note" in entry:
            out += comment(entry["note"])
        if "max" in entry:
            out += [f"# At most {entry['max']} characters" + (", and each of these counts as two." if code[:2] in ("ja", "ko", "zh") else ".")]
        out += lines("en", now)
        if was:
            out += ["# The English changed. Look at the translation, and then take the next line out.", f"was = {quoted(was)}"]
        if why := mine.get("why"):
            out += [f"why = {quoted(why)}"]
        wanted = plurals if "count" in shape(now["other"])[0] else ["other"]
        if wanted == ["other"]:
            out += lines(code, {"other": said.get("other", "")})
        else:
            # What it has beyond them stays, for `check` to name.
            out += lines(code, {form: said.get(form, "") for form in [*wanted, *(said.keys() - set(wanted))]})
    gone = [key for key in own if key not in english]
    path.write_text("\n".join(out) + "\n", encoding="utf-8")
    if gone:
        print(f"{code}: no longer in the English, and taken out: {', '.join(gone)}")


def other_units(code, own, english):
    """Sizes written in a text with another unit than the language has for those that are counted, in `common`."""
    wrong = []
    for unit, name in UNITS.items():
        said = forms(own.get(f"common.{name}", {}), code).get("other")
        if not said:
            continue
        theirs = said.replace("{number}", "").strip()
        for key, entry in english.items():
            text = forms(own.get(key, {}), code)
            if text and re.search(rf"[\d}}]\s{unit}\b", forms(entry, "en")["other"]):
                wrong += [
                    (key, f"{unit} is “{theirs}” in this language, as in common.{name}")
                    for form in text.values()
                    if theirs not in form
                ]
    return wrong


def check(code, about, english):
    """What is wrong, missing and old, as lists of (key, why). None if the language has no file."""
    path = TEXTS / f"{code}.toml"
    if not path.exists():
        return None
    wrong, missing, old = [], [], []
    try:
        own = entries(read(path))
    except Wrong as error:
        return [("", str(error))], [], []
    plurals = about["plurals"].split()
    for key, entry in own.items():
        if key not in english:
            wrong.append((key, "there is no such text in English: `sync` takes it out"))
        if extra := set(entry) - {"en", code, "was", "why", *(("note", "max") if code == "en" else ())}:
            wrong.append((key, f"what is {', '.join(sorted(extra))}? The translation is in `{code}`"))
    for key, entry in english.items():
        if not is_theirs(key, code):
            continue
        now = forms(entry, "en")
        mine = own.get(key, {})
        said = forms(mine, code)
        if not said:
            missing.append((key, now["other"]))
            continue
        # Held to the English it was made from: that the English changed since is no mistake of the translator.
        before = {"other": mine["was"]} if mine.get("was") else forms(mine, "en")
        is_old = code != "en" and before != now
        try:
            if is_old and not before.get("other"):
                found = [f"it does not say what it was made from: en = {quoted(now['other'])}"]
            else:
                found = look(code, plurals, before if is_old else now, said, entry.get("max"))
            if is_old:
                # Where the old one no longer fits the English, that is what shows. It takes no language away.
                fits = shape(before.get("other", "")) == shape(now["other"])
                until = "" if fits else ", and shows in English until then"
                old.append((key, f"“{before.get('other', '')}” is now “{now['other']}”{until}"))
        except Wrong as error:
            found = [f"its English: {error}"]
        wrong += [(key, why) for why in found]
    wrong += other_units(code, own, english)
    if code in WRITTEN:
        wrong += [(key, "missing: English and Portuguese have every text") for key, _ in missing]
        wrong += [(key, f"the English changed, {what}: see to the Portuguese, then `keep {code} {key}`") for key, what in old]
        missing, old = [], []
    return wrong, missing, old


def report(codes, detailed):
    known, english, needed = languages(), source(), required()
    failed = False
    for key in needed:
        if key not in english:
            print(f"required.txt: there is no {key} in en.toml")
            failed = True
    for path in TEXTS.glob("*.toml"):
        if path.stem not in known and path.stem != "languages":
            print(f"{path.name}: not a language of languages.toml")
            failed = True
    without = []
    for code in codes:
        found = check(code, known[code], english)
        if found is None:
            without.append(code)
            continue
        wrong, missing, old = found
        failed |= bool(wrong)
        if [key for key, _ in wrong] == [""]:
            print(f"{code}: NOT offered to people, for its file cannot be read\n  wrong  {wrong[0][1]}")
            continue
        lacks = {key for key, _ in missing} | {key for key, _ in wrong}
        lacks = [key for key in needed if key in lacks]
        total = sum(is_theirs(key, code) for key in english)
        state = "offered to people" if not lacks else f"NOT offered to people: {len(lacks)} of the texts that needs are missing or wrong"
        about = ""
        if code not in WRITTEN:
            reviewed = read(TEXTS / f"{code}.toml").get("language", {}).get("reviewed", "")
            about = f"; reviewed by {reviewed}" if reviewed else "; not reviewed by a native speaker"
        print(f"{code}: {total - len(missing)} of {total} texts, {len(old)} old, {len(wrong)} wrong; {state}{about}")
        few = None if detailed else 5
        for name, items in (("wrong", wrong), ("missing", missing), ("old", old)):
            if name != "wrong":
                items = items[:few]
            for key, why in items:
                print(f"  {name}  {key}  {why if detailed or name == 'wrong' else why[:160]}".replace("\n", "\\n"))
        for name, items in (("missing", missing), ("old", old)):
            if few and len(items) > few:
                print(f"  … and {len(items) - few} more {name}: python3 scripts/texts.py check {code}")
        if detailed and code not in WRITTEN:
            alike(code, english)
    if without:
        print(f"NOT offered to people, for having no file yet: {', '.join(without)}")
    return failed


def alike(code, english):
    """Not mistakes, but worth a second look."""
    own = entries(read(TEXTS / f"{code}.toml"))
    same = [key for key in english if forms(own.get(key, {}), code).get("other") == forms(english[key], "en")["other"]]
    if same:
        print(f"  the same as in English, which may be right: {', '.join(same)}")
    said = {}
    for key, entry in own.items():
        if key in english:
            said.setdefault(forms(english[key], "en")["other"], {}).setdefault(forms(entry, code).get("other", ""), key)
    for text, ways in said.items():
        ways.pop("", None)
        if len(ways) > 1:
            print(f"  one English, many ways, which may be right: “{text}”: " + ", ".join(f"“{way}” ({key})" for way, key in ways.items()))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", nargs="?", choices=["check", "sync", "keep"], default="check")
    parser.add_argument("language", nargs="?")
    parser.add_argument("keys", nargs="*")
    asked = parser.parse_args()
    try:
        known = list(languages())
        if asked.language and asked.language not in known:
            sys.exit(f"{asked.language} is not a language of texts/languages.toml: {', '.join(known)}")
        if asked.action == "check":
            sys.exit(report([asked.language] if asked.language else known, bool(asked.language)))
        if not asked.language or asked.language == "en":
            sys.exit(f"{asked.action} which language? The English is written by hand")
        if asked.action == "keep" and not asked.keys:
            sys.exit("keep which texts?")
        if unknown := [key for key in asked.keys if key not in source()]:
            sys.exit(f"there is no {', '.join(unknown)} in en.toml")
        sync(asked.language, asked.keys)
        print(f"texts/{asked.language}.toml is written")
    except Wrong as error:
        sys.exit(str(error))


if __name__ == "__main__":
    main()
