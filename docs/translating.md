# Translating

The web UI is written in English and Brazilian Portuguese by the people who make feedme. **Every other language is translated from the English by AI, and no native speaker has reviewed any of them yet.** When one has, the `reviewed` line at the top of that language's file says who and when, and `python3 scripts/texts.py` lists it. If something sounds wrong in your language, it probably is: [correct it](#correcting-something).

The command line, MCP, the API and these docs are in English only.

## The files

Each language is one file, `texts/<code>.toml`. It has everything a translator needs, and you change nothing else.

```toml
[agents.last_seen]
# {time} is a relative time, such as “5 min ago”, or a date. About an agent.
en = "last seen {time}"
es = "visto por última vez {time}"
```

- `[agents.last_seen]` is the text's name. It never changes.
- The lines with `#` say where it shows, what a placeholder is, and how much room there is.
- `en` is the English it is translated from. Leave it: it is how we know when a translation is older than its English.
- `es` is yours. Empty, or not there, the English is shown.
- `why = "…"`, if you add it, stays there for the next person: a choice that looks wrong and is not.

```sh
python3 scripts/texts.py sync es     # makes the file, or adds what is new, in order and with its notes
python3 scripts/texts.py check es    # what is wrong, missing or old. No Rust needed, and it takes a second
```

A language is offered to people once it has every text of [required.txt](../texts/required.txt), which is all but the administration of the server. Translate that too, last.

To see it in the app: `cargo run -- serve`, and choose the language there.

## What stays as it is

| | |
|---|---|
| `{name}` | A placeholder. Put it where your language wants it, all of them, spelled the same |
| `<em>…</em>` | A tag. The same ones as in English, around the words that mean the same |
| `` `…` `` and `<code>…</code>` | Typed in a terminal or a file, to the letter |
| `\n` | A line break. As many as in English |
| `\u00a0` | A space where a line does not break. Keep it between a number and its unit, if you write a space there |

Any other HTML is shown as text, never run. Inside a text, a double quotation mark is `\"`; better, use your language's own: «…», „…“, 「…」.

Never translated: what [brand.md](brand.md#spanish) lists as such for every language (feedme, always in lowercase, MCP, CLI, wiki, token, prompt, commit and others), SHA-256, UTC, the names of products (Claude Code, Codex, Cursor), commands, and keys of cards such as FEE-12. In a language with cases, inflect around them, not them: a placeholder is what somebody wrote, and may be in any language. If a sentence only works with an inflected name, turn it around: “the page: {page}”.

## Plurals

A text with `{count}` has the forms of your language, and `sync` writes a line for each one, with the numbers it is for at the top of the file.

```toml
en.one = "{count} card"
en.other = "{count} cards"
ru.one = "…"
ru.few = "…"
ru.many = "…"
```

Where a form is for one number alone, that number can be in words, without `{count}`. In Russian, Ukrainian, French and Hindi, `one` is for more than one number, and needs it.

## Tone

As in [brand.md](brand.md#voice): direct, technical, no hype. Say what happened and what to do, and stop. No exclamation marks, no “please”, no “oops”, and no apologies that the English does not have. Translate what it means, not its words: it should read as if it had been written in your language. If the English is short because there is little room, be as short.

**Form of address.** The one that good software uses with adults in your language, the same in every text:

| | |
|---|---|
| Informal | es (tú), it (tu), nl (je), pl (ty; no “Pan/Pani”), de (du), zh (你) |
| Formal or neutral | fr (vous), ru (вы, lowercase), uk (ви, lowercase), tr (siz), id (Anda), vi (bạn), hi (आप), ar (the plain singular, or no person at all), ja (です・ます, no あなた), ko (합니다 or 하세요, no 당신) |

Buttons and links are what they do: the infinitive or the imperative, whichever is usual in your language, always the same one. Spanish and Portuguese are for all their countries: prefer the word that is understood everywhere. Chinese is written for its own script and place: 简体 as in mainland China, 繁體 as in Taiwan.

**People have no gender here.** We do not know who anybody is, and the name before a sentence can be of an agent. Do not write the masculine for everyone, nor “(a)”, “/a”, “·e” or “@”. Find a sentence that has none:

- Say what happened to the thing: “card moved to Done”, not “he moved the card”. For activity in Russian, Ukrainian, Polish, Arabic and Hindi, where a verb in the past has a gender, use a noun, a passive or the present, and read it after “codex-api” and after a woman's name.
- “Human” is a person, as opposed to an agent: *persona*, *personne*, *Mensch*, *человек*.
- Name the role or the action: “whoever runs this server” is *la administración del servidor*, not *el administrador*.

## Terms

One word each, in every text. They are the `[terms]` at the top of your file: **fill them in first**, and add what else needs to be decided once. Look at how the software that developers use in your language says it, and keep the English word if that is what they say.

```toml
[terms]
card = "tarjeta"
claim = "tomar; claimed by: tomada por"
```

Spanish has its terms decided already, for the site and the web UI alike, in [brand.md](brand.md#spanish): copy them from there. That table is for Spanish alone, and no other language is added to it.

| English | Is | |
|---|---|---|
| agent | A program that does the work: Claude Code, Codex | Never “assistant” or “bot” |
| human | A person | |
| board | Where the columns and cards are | Many languages keep it, or say panel or table |
| card | One piece of work | What Trello or Jira says in your language |
| column, label, comment, page | | The usual words |
| workspace | Where a group of people and agents work, with its own boards and wiki | What Slack or Notion says in your language |
| to claim, a claim | An agent takes a card, and nobody else can while the claim lasts | To take on; not to complain, nor to demand |
| lease | How long a claim lasts without a sign of life, after which it expires | |
| to release | To let go of a claimed card, unfinished | Not to publish |
| sign of life | An agent at work calls now and then | |
| went silent | An agent stopped giving signs | |
| code | What an agent gets a token with. Works once | Not source code |
| loose page | A page that is not in the tree | |
| To do, In progress, Done | The kinds of column | |
| viewer, member, admin | Roles: reads; reads and writes; manages | |
| to archive, to restore | To put away; to bring back. Nothing is deleted | |
| to suspend, to ban, to reinstate | Until a date or until ended; for good; to end it | |
| instance | One installation of feedme, the whole server | |

`check` tells you where the same English was translated in two ways.

## Correcting something

You do not need to know Rust or to install anything.

1. Open `texts/<code>.toml` on GitHub, find the sentence, and press the pencil.
2. Change the line that begins with your language's code, and propose the change. The check runs by itself.
3. If your choice may surprise the next person, add `why = "…"`.

Or [open an issue](https://github.com/Cluxnei/feedme/issues/new) that says what you read and what it should say.

If you have read the whole file as a native speaker, write your GitHub name and the date in `reviewed`, at its top. That is what takes the “made by an AI” off your language.

## When the English changes

The translation stays, marked as old, and the check lists it without stopping anybody. If a placeholder, a tag or a command changed, that text shows in English until you see to it. `sync` then shows both:

```toml
en = "No cards yet"
# The English changed. Look at the translation, and then take the next line out.
was = "No cards"
es = "No hay tarjetas"
```

Correct the translation and take `was` out. If it still says the same, `python3 scripts/texts.py keep es board.no_cards` does it.
