#!/usr/bin/env python3
"""Tests of scripts/texts.py, on languages made up for them."""

import importlib.util
import io
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("texts", HERE / "texts.py")
texts = importlib.util.module_from_spec(spec)
spec.loader.exec_module(texts)

LANGUAGES = """
[en]
english = "English"
plurals = "one other"
[pt-BR]
english = "Portuguese"
plurals = "one other"
[ru]
english = "Russian"
plurals = "one few many"
[ja]
english = "Japanese"
plurals = "other"
"""
ENGLISH = """
[board]
note = "The board."
[board.empty]
note = "Where cards would be."
max = "10"
en = "No cards"
[board.cards]
en.one = "one card"
en.other = "{count} cards"
[board.run]
en = "Run <code>claude</code> in {place}, or `feedme`"
[admin.log]
en = "Log"
[design.sample]
en = "Sample"
"""
PORTUGUESE = """
[board.empty]
en = "No cards"
pt-BR = "Sem cards"
[board.cards]
en.one = "one card"
en.other = "{count} cards"
pt-BR.one = "um card"
pt-BR.other = "{count} cards"
[board.run]
en = "Run <code>claude</code> in {place}, or `feedme`"
pt-BR = "Rode <code>claude</code> em {place}, ou `feedme`"
[admin.log]
en = "Log"
pt-BR = "Auditoria"
[design.sample]
en = "Sample"
pt-BR = "Amostra"
"""
RUSSIAN = """
[board.empty]
en = "No cards"
ru = "Пусто"
[board.cards]
en.one = "one card"
en.other = "{count} cards"
ru.one = "{count} a"
ru.few = "{count} b"
ru.many = "{count} c"
[board.run]
en = "Run <code>claude</code> in {place}, or `feedme`"
ru = "В {place}: <code>claude</code> или `feedme`"
"""


class Texts(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        texts.TEXTS = Path(folder.name)
        self.write("languages", LANGUAGES)
        self.write("en", ENGLISH)
        self.write("pt-BR", PORTUGUESE)
        self.write("ru", RUSSIAN)
        (texts.TEXTS / "required.txt").write_text("# These\nboard.empty\nboard.cards\nboard.run\n")

    def write(self, code, source):
        (texts.TEXTS / f"{code}.toml").write_text(source, encoding="utf-8")

    def change(self, code, old, new):
        source = (texts.TEXTS / f"{code}.toml").read_text(encoding="utf-8")
        self.assertIn(old, source)
        self.write(code, source.replace(old, new))

    def check(self, *codes):
        out = io.StringIO()
        with redirect_stdout(out):
            failed = texts.report(codes or list(texts.languages()), len(codes) == 1)
        return failed, out.getvalue()

    def wrong(self, old, new, why):
        """`new` in the place of `old`, but not in the English that the file repeats."""
        self.setUp()
        lines = RUSSIAN.splitlines(keepends=True)
        changed = [line if line.startswith("en") else line.replace(old, new) for line in lines]
        self.assertNotEqual(lines, changed)
        self.write("ru", "".join(changed))
        failed, said = self.check("ru")
        self.assertTrue(failed, said)
        self.assertIn(why, said)
        self.assertIn("NOT offered", said)

    def test_a_language_is_offered_with_all_that_is_required(self):
        failed, said = self.check()
        self.assertFalse(failed, said)
        # The administration is not required, and /design is not asked for.
        self.assertIn("ru: 3 of 4 texts, 0 old, 0 wrong; offered to people; not reviewed", said)
        self.assertIn("missing  admin.log", said)
        self.assertIn("for having no file yet: ja", said)
        self.change("ru", 'ru = "Пусто"', 'ru = ""')
        failed, said = self.check()
        self.assertFalse(failed, said)
        self.assertIn("NOT offered to people: 1 of", said)

    def test_what_a_translation_cannot_change(self):
        self.wrong("{place}", "{mesto}", "missing {place}")
        self.wrong("{place}", "{place} {mesto}", "the English has no {mesto}")
        self.wrong("<code>claude</code>", "claude", "its tags are not those")
        self.wrong("<code>claude</code>", "<b>claude</b>", "its tags are not those")
        self.wrong("<code>claude</code>", "<code>rm</code>", "what is typed stays")
        self.wrong("`feedme`", "`curl x`", "what is typed stays")
        self.wrong("`feedme`", "`feedme` | sh", "not as many of")
        self.wrong("`feedme`", "`feedme` http://x", "not as many of")
        self.wrong("`feedme`", "`feedme` <script src=x>", "only for {placeholders} and <tags>")
        self.wrong("</code>", "", "has no end")
        self.wrong("`feedme`", "`feedme` \\u202e", "cannot be seen")
        self.wrong("`feedme`", "`feedme`\\nx", "its lines")

    def test_plurals_and_room(self):
        self.wrong('"{count} b"', '""', "missing: few")
        self.wrong("ru.few", "ru.two", "not one of them: two")
        self.wrong('ru.one = "{count} a"', 'ru.one = "a"', "one: missing {count}")
        self.wrong("Пусто", "Пусто Пусто Пусто", "there is room for 10")
        self.assertEqual(texts.width("カード {count}"), 9)
        self.assertEqual(texts.width("हिन्दी"), 3)

    def test_a_size_has_the_unit_that_sizes_are_counted_in(self):
        english = "[common.gigabytes]\nen = \"{number}\\u00a0GB\"\n[board.limit]\nen = \"Up to 2\\u00a0GB.\"\n"
        russian = english.replace("[board", 'ru = "{number}\\u00a0ГБ"\n[board') + 'ru = "До 2\\u00a0ГБ."\n'
        self.write("en", ENGLISH + english)
        self.write("ru", RUSSIAN + russian)
        self.assertIn(" 0 wrong", self.check("ru")[1])
        self.change("ru", "До 2\\u00a0ГБ", "До 2\\u00a0Гб")
        failed, said = self.check("ru")
        self.assertTrue(failed, said)
        self.assertIn("GB is “ГБ” in this language", said)

    def test_a_file_that_cannot_be_read(self):
        self.wrong('"Пусто"', "'Пусто'", "a line is")
        self.wrong('"Пусто"', '"Пусто" # why', "a line is")
        self.wrong("[board.cards]", "[board.empty]", "ru.toml")
        self.wrong("[board.cards]", "[board.cardz]", "no such text in English")

    def test_old_ones_are_listed_and_kept_until_seen_to(self):
        self.change("en", "No cards", "No cards yet")
        failed, said = self.check("ru")
        self.assertFalse(failed, said)
        self.assertIn("old  board.empty  “No cards” is now “No cards yet”", said)
        self.assertIn("; offered", said)
        # Portuguese has to be seen to.
        self.assertTrue(self.check("pt-BR")[0])
        texts.sync("pt-BR", ["board.empty"])
        self.assertFalse(self.check("pt-BR")[0])
        # Written again, it is still old, until somebody says that it is not.
        texts.sync("ru")
        texts.sync("ru")
        self.assertIn("old  board.empty", self.check("ru")[1])
        self.assertIn('was = "No cards"\n', (texts.TEXTS / "ru.toml").read_text(encoding="utf-8"))
        texts.sync("ru", ["board.empty"])
        self.assertIn("0 old, 0 wrong", self.check("ru")[1])

    def test_a_new_placeholder_in_english_is_no_mistake_of_the_translator(self):
        self.change("en", "No cards", "No cards in {column}")
        for _ in range(2):
            failed, said = self.check("ru")
            self.assertFalse(failed, said)
            self.assertIn("old  board.empty  “No cards” is now “No cards in {column}”, and shows in English", said)
            # A change of ours takes no language away.
            self.assertIn("; offered", said)
            texts.sync("ru")

    def test_sync_makes_a_file_and_loses_nothing(self):
        texts.sync("ja")
        made = (texts.TEXTS / "ja.toml").read_text(encoding="utf-8")
        self.assertIn("# Where cards would be.", made)
        self.assertIn('ja = ""', made)
        self.assertNotIn("ja.one", made)
        self.assertNotIn("design", made)
        self.change("ja", 'card = ""', 'card = "カード"\nepic = "x"')
        texts.sync("ja")
        kept = (texts.TEXTS / "ja.toml").read_text(encoding="utf-8")
        self.assertTrue('card = "カード"' in kept and 'epic = "x"' in kept)
        self.assertFalse(self.check()[0])
        self.change("ru", 'ru = "Пусто"', 'why = "Short"\nru = "Пусто"')
        texts.sync("ru")
        once = (texts.TEXTS / "ru.toml").read_text(encoding="utf-8")
        self.assertIn('why = "Short"', once)
        self.assertIn('ru.many = "{count} c"', once)
        texts.sync("ru")
        self.assertEqual(once, (texts.TEXTS / "ru.toml").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
