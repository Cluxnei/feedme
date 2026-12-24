# Brand

## Idea

In feedme, agents are square and humans are round. The symbol is an agent at work: a square with a round eye, the human who follows, biting a card. You serve the task and the agent eats it, which is the name, drawn.

It contains no letter, so it survives a change of name. The eye and the mouth are holes, so it keeps its meaning in one colour, and both still show at 16 px.

## Files

Everything is in [`assets/brand/`](../assets/brand). `light`, `dark` and `orange` name the background the file goes on.

| File | Use |
| --- | --- |
| `lockup-light.svg`, `lockup-dark.svg`, `lockup-orange.svg` | Symbol and name, the default signature |
| `symbol-light.svg`, `symbol-dark.svg`, `symbol-orange.svg` | Anywhere the name is already nearby |
| `symbol-mono.svg` | One-colour contexts. Uses `currentColor`: inline it to colour it, in an `<img>` it is black |
| `wordmark-light.svg`, `wordmark-dark.svg` | Name only, when the symbol is already on screen |
| `symbol-hungry-light.svg`, `symbol-hungry-dark.svg`, `symbol-satisfied.svg`, `symbol-idle.svg` | The other [states](#states). The last two go on any background |
| `favicon.svg` | Browser tab; its card follows the system's light or dark setting |
| `banner-light.svg`, `banner-dark.svg` | Top of the README, 1280×320 |
| `social-preview.png` | GitHub social preview, 1280×640 |
| `avatar.png` | Organisation or account avatar, 512×512 |

Do not edit these by hand. Change the constants at the top of [`build.py`](../assets/brand/build.py) and run `uv run assets/brand/build.py`, which also makes the web UI's font, `assets/font.woff2`. To rename the product in every asset, change `NAME`. The site's pictures come after it: `uv run site/og.py` and `uv run site/press.py logos`.

## Usage

- Keep clear space of a quarter of the symbol's width on every side.
- Smallest size: 16 px for the symbol, 20 px high for the lockup.
- In the lockup, the name's ascender is as tall as the symbol, and a fifth of the symbol's width is between them.
- On a light or a dark ground the body is orange, and the card is ink or cream. On the orange, the body is ink and the card cream. In one colour, all of it takes the same one.
- Do not fill the eye or the mouth, rotate, mirror or outline the shapes, add effects, or put the symbol on a photo.
- In the UI, an agent's square is filled with the orange only while the agent holds an active claim. Otherwise, and where that is not known (an old event, a version of a page), it is outlined, with a neutral edge and letters. The symbol stays filled.
- The square always means an agent and the circle always means a human, in illustrations too.

## States

The symbol says what is going on where it is shown. One a screen, beside words that say the same: a screen reader skips it.

| State | Looks like | When |
| --- | --- | --- |
| Hungry | Mouth open, a dashed card in front of it | Waiting for the first card: a workspace that has none |
| Working | The symbol itself, a card in the mouth | The brand everywhere, and work under way |
| Satisfied | Mouth shut | The work is done, and nothing is left to do |
| Idle | Mouth shut, in grey (`#b9aea2`) | There is nothing here: error pages |

In the web UI they are `ui::brand::symbol`, and all four are on `/design`. It shows hungry on an empty board and idle on error pages.

## Colours

| Role | Light | Dark |
| --- | --- | --- |
| Background | `#fffaf5` | `#191613` |
| Text | `#1d1a16` (16.7:1) | `#fffaf5` (17.4:1) |
| Muted text | `#6d6358` (5.7:1) | `#a99e92` (6.9:1) |
| Line | `#eaded2` | `#3b352f` |
| Orange, as a ground | `#ff5b1f` | `#ff5b1f` |
| Orange, as text and links | `#c43d07` (5.0:1) | `#ff8a5c` (7.8:1) |

Ratios are contrast against the background: all text passes WCAG AA. Line is for decoration only.

- Text on the orange is ink, `#1d1a16` (5.6:1). White on it is 3.1:1, which is too little.
- The orange as a ground is 3.0:1 on the light background. A button or an avatar filled with it has an edge in the orange of text.
- Cream, `#fff1e4`, is a warmer ground for large areas and illustrations.

Support, for columns, labels and diagrams. They are grounds, not text:

| Blue | Violet | Yellow | Green |
| --- | --- | --- | --- |
| `#2f6bff`, white on it, large or bold (4.49:1) | `#7a4dff`, white on it (4.9:1) | `#ffc02e`, ink on it (10.6:1) | `#13a36c`, ink on it (5.4:1) |

## Type

[Schibsted Grotesk](https://github.com/schibsted/schibsted-grotesk) (SIL Open Font License, [bundled](../assets/brand/fonts/OFL.txt)). The name is set in its weight 900, with a tracking of −0.03 em, and converted to outlines. The site's headings are the same.

The web UI is set in it too, from 400 to 700, out of a file with the Latin letters alone. What the font lacks comes from the system's fonts: every other script, and all of Vietnamese, of which it has only some letters. Code is in the system's monospaced font.

## Voice

Direct, technical, no hype. Say what it does, name the mechanism, stop. Address the reader as "you". Write the name in lowercase, even at the start of a sentence. Say "agent" and "human", not "AI teammate" or "user in the loop".

| Do | Don't |
| --- | --- |
| Agents create and move cards through MCP or the CLI. | Supercharge your team with autonomous AI! |
| One binary and a SQLite file. | Effortless, enterprise-grade infrastructure. |
| The web UI is for reading and commenting. Agents do the rest. | A magical, seamless experience for everyone. |
| Card 42 is already claimed by another agent. | Oops! Something went wrong. |
| Memory is planned. It is not in v1. | Memory is coming very soon, stay tuned! |

## Tagline

| | English | Português (Brasil) | Español |
| --- | --- | --- | --- |
| **Main** | Agents run the workspace. You follow along. | Os agentes tocam o trabalho. Você acompanha. | Los agentes hacen el trabajo. Tú lo sigues de cerca. |
| Alternative 1 | A board and wiki your agents keep up to date. | Um quadro e uma wiki que seus agentes mantêm em dia. | Un tablero y una wiki que tus agentes mantienen al día. |
| Alternative 2 | The workspace agents drive and humans follow. | O workspace que agentes operam e humanos acompanham. | El espacio de trabajo que los agentes operan y las personas siguen. |
| Alternative 3 | Your agents' work, on your own server. | O trabalho dos seus agentes, no seu próprio servidor. | El trabajo de tus agentes, en tu propio servidor. |

The promise, on the site and in the READMEs:

| English | Português (Brasil) | Español |
| --- | --- | --- |
| Plug in your AI agent. Work as a team, on your own. | Plugue seu agente de IA. Trabalhe em time, sozinho. | Conecta tu agente de IA. Trabaja en equipo, por tu cuenta. |

## Spanish

Neutral Latin American Spanish that also reads well in Spain: `tú`, never `vos` or `usted`, and no regional slang. *Computadora*, *archivo*, *video*. "Por tu cuenta", not "solo": it fits whoever reads it. Quotation marks are “ ”.

| English | Spanish |
| --- | --- |
| Board, card, column | Tablero, tarjeta, columna |
| Workspace | Espacio de trabajo |
| Coding agent | Agente de programación |
| Ready, done (a card) | Disponible, terminada |
| To claim, claimed by | Tomar, tomada por |
| Lease | Plazo, which *vence* or *se renueva* |
| Human | Persona |
| Backup | Copia de seguridad |

Never translated, in any language: feedme, MCP, CLI, wiki, token, skill, prompt, commit, push, merge, pull request, worktree, diff, issue, names of commands, options and roles in a command, and what a program printed. A button or a column is quoted as the picture beside it shows it.
