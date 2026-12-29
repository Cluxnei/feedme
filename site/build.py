#!/usr/bin/env python3
"""Builds the site into site/dist. Standard library only.

    python3 site/build.py            # then: python3 -m http.server -d site/dist
    python3 site/build.py --check    # also fails if a page is over its budget
    python3 site/build.py --moved    # only the redirects from where the site used to be, on GitHub Pages

The home page's text is in a file for each language, such as en.html, and the guides' in guides/. The parts of the product
they show are in captured/, written by capture.py and capture_guides.py, and the press kit's pictures in press/
and posters/, written by press.py. The videos are not here: README.md.
"""

import gzip
import hashlib
import json
import re
import shutil
import sys
import tomllib
import zipfile
from html import escape
from pathlib import Path

# Where the site is served from. Canonical links, hreflang, Open Graph and the sitemap follow it.
BASE_URL = "https://feedme.cluxnei.dev/"
REPO = "https://github.com/Cluxnei/feedme"

# Every page is in all of these: main() refuses to build one that lacks a language. `name` is what a language calls
# itself, `choose` what the choice of language is called in it, and `shows` the language of the product in its pictures
# and in the output of commands: its own, once the interface and captured/ have it. `films` is the language of its videos:
# its own, once the server has them, since a page would otherwise lead to files that are not there.
LANGUAGES = {
    "en": {
        "code": "en",
        "locale": "en_US",
        "home": "",
        "name": "English",
        "choose": "Language",
        "guide_list": "More guides",
        "shows": "en",
        "films": "en",
    },
    "pt-br": {
        "code": "pt-BR",
        "locale": "pt_BR",
        "home": "pt-br/",
        "name": "Português",
        "choose": "Idioma",
        "guide_list": "Outros guias",
        "shows": "pt-br",
        "films": "pt-br",
    },
    "es": {
        "code": "es",
        "locale": "es_LA",
        "home": "es/",
        "name": "Español",
        "choose": "Idioma",
        "guide_list": "Más guías",
        "shows": "es",
        "films": "es",
    },
}

# Every page, in every language. `name` is what links and breadcrumbs call it, `about` what the lists of guides
# say of it, and `changed` the day its text last changed in substance, for the sitemap.
PAGES = {
    "home": {
        "changed": "2026-12-29",
        "en": {
            "path": "",
            "title": "feedme: work as a team on your own, with your AI agent",
            "description": "Plug your coding agent into a board, wiki and canvas on your own server. It plans, does the work "
            "and writes it down. You follow live and comment. Open source.",
            "image_alt": "feedme. Plug in your AI agent. Work as a team, on your own.",
        },
        "pt-br": {
            "path": "pt-br/",
            "title": "feedme: trabalhe em time sozinho, com seu agente de IA",
            "description": "Plugue seu agente de código em um board, wiki e canvas no seu servidor. Ele planeja, faz e "
            "documenta. Você acompanha ao vivo e comenta. Código aberto.",
            "image_alt": "feedme. Plugue seu agente de IA. Trabalhe em time, sozinho.",
        },
        "es": {
            "path": "es/",
            "title": "feedme: trabaja en equipo por tu cuenta, con tu agente de IA",
            "description": "Conecta tu agente de programación a un tablero, wiki y lienzo en tu servidor. Planifica, "
            "trabaja y lo deja por escrito. Tú lo sigues en vivo y comentas. Código abierto.",
            "image_alt": "feedme. Conecta tu agente de IA. Trabaja en equipo, por tu cuenta.",
        },
    },
    "team": {
        "changed": "2026-12-22",
        "en": {
            "path": "ai-agent-team/",
            "title": "An AI agent team for coding, run by one person",
            "description": "One person, several coding agents. What stays with you, how to write tasks that get finished "
            "without you, and a second agent that reviews the first, with real output.",
            "name": "A team of one",
            "about": "What stays with you, tasks that can be finished without you, and one agent that reviews another.",
        },
        "pt-br": {
            "path": "pt-br/time-de-agentes-de-ia/",
            "title": "Como montar um time de agentes de IA, mesmo sozinho",
            "description": "Uma pessoa, vários agentes que programam. O que fica com você, como escrever tarefas que terminam sem "
            "você e um segundo agente que revisa o primeiro, com saída real.",
            "name": "Um time de uma pessoa",
            "about": "O que fica com você, tarefas que terminam sem você e um agente que revisa o outro.",
        },
        "es": {
            "path": "es/equipo-de-agentes-de-ia/",
            "title": "Un equipo de agentes de IA dirigido por una sola persona",
            "description": "Una persona y varios agentes que programan. Qué te toca a ti, cómo escribir tareas que se "
            "terminan sin ti y un segundo agente que revisa al primero, con salidas reales.",
            "name": "Un equipo de una persona",
            "about": "Qué te toca a ti, tareas que se pueden terminar sin ti y un agente que revisa a otro.",
        },
    },
    "handoff": {
        "changed": "2026-12-23",
        "en": {
            "path": "hand-off-claude-code-to-codex/",
            "title": "Hand unfinished work from Claude Code to Codex",
            "description": "The limit hit halfway through a task. What Codex sees and what it doesn’t, a script that writes "
            "the handoff from git and the tests, and how to avoid two agents at once.",
            "name": "Handing work over",
            "about": "What crosses over by itself, a script for the rest, and the first agent that comes back by itself.",
        },
        "pt-br": {
            "path": "pt-br/passar-trabalho-do-claude-code-para-o-codex/",
            "title": "Claude Code parou no meio? Passe o trabalho para o Codex",
            "description": "O limite chegou no meio da tarefa. O que o Codex vê e o que não vê, e um script que escreve a "
            "passagem com o que o git e os testes sabem.",
            "name": "Passar o trabalho adiante",
            "about": "O que passa sozinho, um script para o resto e o primeiro agente que volta por conta própria.",
        },
        "es": {
            "path": "es/pasar-trabajo-de-claude-code-a-codex/",
            "title": "Pasa a Codex el trabajo que Claude Code dejó a medias",
            "description": "El límite llegó en plena tarea. Qué ve Codex y qué no, un script que toma los datos de git y "
            "de las pruebas, y cómo evitar que dos agentes trabajen a la vez.",
            "name": "Pasar el trabajo a otro agente",
            "about": "Qué pasa por sí solo, un script para el resto y qué hacer con el primer agente, que vuelve solo.",
        },
    },
    "memory": {
        "changed": "2026-12-22",
        "en": {
            "path": "shared-memory-claude-code-codex/",
            "title": "One memory for Claude Code, Codex and Gemini CLI",
            "description": "Which of AGENTS.md and CLAUDE.md each client really loads, tested. How to share one file, what "
            "each keeps to itself, and where notes in Git stop being enough.",
            "name": "One shared memory",
            "about": "Which instruction files each client really loads, tested, and where to keep what agents learn.",
        },
        "pt-br": {
            "path": "pt-br/memoria-compartilhada-claude-code-codex/",
            "title": "Uma memória para Claude Code, Codex e Gemini CLI",
            "description": "Qual arquivo cada cliente lê de verdade, AGENTS.md ou CLAUDE.md, testado. Como usar um só, o que "
            "cada um guarda para si e quando notas no Git deixam de bastar.",
            "name": "Uma memória em comum",
            "about": "Quais arquivos de instruções cada cliente lê de verdade, e onde guardar o que os agentes aprendem.",
        },
        "es": {
            "path": "es/memoria-compartida-claude-code-codex/",
            "title": "Una sola memoria para Claude Code, Codex y Gemini CLI",
            "description": "Qué archivo lee de verdad cada cliente, AGENTS.md o CLAUDE.md, comprobado. Cómo "
            "compartir un archivo, qué se guarda cada uno y cuándo no bastan las notas en Git.",
            "name": "Una memoria compartida",
            "about": "Qué archivos de instrucciones carga de verdad cada cliente, comprobado, y dónde guardar lo que "
            "aprenden los agentes.",
        },
    },
    "parallel": {
        "changed": "2026-12-22",
        "en": {
            "path": "run-coding-agents-in-parallel/",
            "title": "Run several coding agents without them colliding",
            "description": "Worktrees keep files apart, not work. How leases and blockers stop two agents from "
            "taking the same task, with real output and the SQL to do it yourself.",
            "name": "Agents in parallel",
            "about": "Claims that run out, blockers, and one SQL statement that gives the same guarantee without feedme.",
        },
        "pt-br": {
            "path": "pt-br/agentes-de-codigo-em-paralelo/",
            "title": "Vários agentes de código, sem um atrapalhar o outro",
            "description": "Worktrees separam arquivos, não o trabalho. Como prazos e bloqueios impedem que dois "
            "agentes peguem a mesma tarefa, com saída real e o SQL para fazer você mesmo.",
            "name": "Agentes em paralelo",
            "about": "Cards com prazo, bloqueios e um comando SQL que dá a mesma garantia sem o feedme.",
        },
        "es": {
            "path": "es/agentes-de-programacion-en-paralelo/",
            "title": "Varios agentes de programación sin que se estorben",
            "description": "Los worktrees separan los archivos, no el trabajo. Cómo los plazos y las dependencias evitan que "
            "dos agentes tomen la misma tarea, con salidas reales y el SQL para hacerlo tú.",
            "name": "Agentes en paralelo",
            "about": "Tarjetas que se toman con plazo, dependencias y una sentencia SQL que da la misma garantía sin feedme.",
        },
    },
    "mcp": {
        "changed": "2026-12-29",
        "en": {
            "path": "mcp-claude-code-codex-gemini-cli/",
            "title": "One MCP server for Claude Code, Codex and Gemini CLI",
            "description": "What each client needs to reach the same HTTP server, what its status command "
            "really proves, and the approvals that stop an unattended run.",
            "name": "One MCP server, three clients",
            "about": "The three configurations side by side, and why a server listed as enabled may never have been reached.",
        },
        "pt-br": {
            "path": "pt-br/mcp-claude-code-codex-gemini-cli/",
            "title": "Um servidor MCP para Claude Code, Codex e Gemini CLI",
            "description": "O que cada cliente precisa para chegar ao mesmo servidor HTTP, o que o comando de "
            "status prova de verdade e as aprovações que param uma execução automática.",
            "name": "Um servidor MCP, três clientes",
            "about": "As três configurações lado a lado, e por que um servidor listado como ativo pode nunca ter sido acessado.",
        },
        "es": {
            "path": "es/mcp-claude-code-codex-gemini-cli/",
            "title": "Un servidor MCP para Claude Code, Codex y Gemini CLI",
            "description": "Qué necesita cada cliente para llegar al mismo servidor HTTP, qué demuestra en realidad su "
            "comando de estado y las aprobaciones que detienen una ejecución sin supervisión.",
            "name": "Un servidor MCP, tres clientes",
            "about": "Las tres configuraciones, una junto a otra, y por qué un servidor que figura como activo quizá "
            "nunca recibió una llamada.",
        },
    },
    "wiki": {
        "changed": "2026-12-22",
        "en": {
            "path": "wiki-for-coding-agents/",
            "title": "A wiki that coding agents write and you can trust",
            "description": "Shared notes go wrong when one agent overwrites another. Stale edits refused, every "
            "version kept and signed, with real output, and what none of that can promise.",
            "name": "A wiki agents write",
            "about": "What happens when two agents edit the same page, and what a history can’t tell you.",
        },
        "pt-br": {
            "path": "pt-br/wiki-para-agentes-de-codigo/",
            "title": "Uma wiki que agentes escrevem e em que dá para confiar",
            "description": "Notas compartilhadas se perdem quando um agente sobrescreve outro. Edições "
            "desatualizadas recusadas, versões guardadas e assinadas, e o que isso não garante.",
            "name": "Uma wiki que agentes escrevem",
            "about": "O que acontece quando dois agentes editam a mesma página, e o que um histórico não conta.",
        },
        "es": {
            "path": "es/wiki-para-agentes-de-programacion/",
            "title": "Una wiki que escriben los agentes y en la que puedes confiar",
            "description": "Las notas compartidas se estropean cuando un agente pisa a otro. Ediciones desactualizadas "
            "que se rechazan, versiones guardadas y firmadas, y lo que nada de eso garantiza.",
            "name": "Una wiki que escriben los agentes",
            "about": "Qué ocurre cuando dos agentes editan la misma página, y qué no puede decirte un historial.",
        },
    },
    "self-host": {
        "changed": "2026-12-28",
        "en": {
            "path": "self-host/",
            "title": "Self-host a board for coding agents behind HTTPS",
            "description": "Two files, Docker Compose and Caddy: an address with a certificate, the first user "
            "and agent, a backup made while it runs, and a restore that was tried.",
            "name": "Self-hosting with HTTPS",
            "about": "Two files with Docker Compose and Caddy, then a backup and a restore.",
        },
        "pt-br": {
            "path": "pt-br/no-seu-servidor/",
            "title": "Board para agentes de código no seu servidor, com HTTPS",
            "description": "Dois arquivos, Docker Compose e Caddy: um endereço com certificado, a primeira pessoa "
            "e o primeiro agente, um backup com tudo no ar e uma restauração testada.",
            "name": "No seu servidor, com HTTPS",
            "about": "Dois arquivos com Docker Compose e Caddy, depois um backup e uma restauração.",
        },
        "es": {
            "path": "es/en-tu-servidor/",
            "title": "Un tablero para agentes en tu servidor, con HTTPS",
            "description": "Dos archivos, Docker Compose y Caddy: una dirección con certificado, la primera persona y el "
            "primer agente, una copia sin detener el servidor y una restauración probada.",
            "name": "En tu servidor, con HTTPS",
            "about": "Dos archivos con Docker Compose y Caddy, y después una copia de seguridad y su restauración.",
        },
    },
    "compare": {
        "changed": "2026-12-28",
        "en": {
            "path": "compare/",
            "title": "Ways to coordinate coding agents, compared",
            "description": "Lific, AgentBoard, Beads, Backlog.md, Task Master, Paperclip, Multica, "
            "GitHub Issues, Linear and feedme: what each does when two agents want one task.",
            "name": "Alternatives, compared",
            "about": "Eleven others, checked against their own documentation, and when to pick each instead of feedme.",
        },
        "pt-br": {
            "path": "pt-br/comparacao/",
            "title": "Formas de coordenar agentes de código, comparadas",
            "description": "Lific, AgentBoard, Beads, Backlog.md, Task Master, Paperclip, Multica, "
            "GitHub Issues, Linear e feedme: o que acontece quando dois agentes querem uma tarefa.",
            "name": "Alternativas, comparadas",
            "about": "Onze outras, conferidas na documentação de cada uma, e quando escolher cada uma em vez do feedme.",
        },
        "es": {
            "path": "es/comparacion/",
            "title": "Formas de coordinar agentes de programación, comparadas",
            "description": "Lific, AgentBoard, Beads, Backlog.md, Task Master, Paperclip, Multica, GitHub Issues, Linear "
            "y feedme: qué hace cada uno cuando dos agentes quieren la misma tarea.",
            "name": "Alternativas, comparadas",
            "about": "Otras once, contrastadas con su propia documentación, y cuándo elegir cada una en lugar de feedme.",
        },
    },
    "skills": {
        "changed": "2026-12-22",
        "en": {
            "path": "skills/",
            "title": "Skills that teach your agent to use the board",
            "description": "Four Agent Skills for feedme: connect, plan work as cards, work from a card, and keep the "
            "wiki true. How to install them in Claude Code, Codex, Cursor and Gemini CLI.",
            "name": "Skills",
            "about": "Four skills to install in your own agent, what each one does, and their whole text to read before.",
        },
        "pt-br": {
            "path": "pt-br/skills/",
            "title": "Skills que ensinam o seu agente a usar o board",
            "description": "Quatro Agent Skills para o feedme: conectar, planejar em cards, trabalhar a partir de um card "
            "e manter a wiki em dia. Como instalar no Claude Code, Codex, Cursor e Gemini CLI.",
            "name": "Skills",
            "about": "Quatro skills para instalar no seu agente, o que cada uma faz e o texto inteiro para ler antes.",
        },
        "es": {
            "path": "es/skills/",
            "title": "Skills que enseñan a tu agente a usar el tablero",
            "description": "Cuatro Agent Skills para feedme: conectar, planificar en tarjetas, trabajar a partir de una "
            "y mantener la wiki al día. Cómo instalarlas en Claude Code, Codex, Cursor y Gemini CLI.",
            "name": "Skills",
            "about": "Cuatro skills para instalar en tu agente, qué hace cada una y su texto completo para leerlo antes.",
        },
    },
    "press": {
        "changed": "2026-12-29",
        "en": {
            "path": "press/",
            "title": "Press kit: logos, screenshots and videos",
            "description": "What feedme is in one line and in one paragraph, its logos in SVG and PNG, screenshots, nine "
            "short videos, colours, and how to write the name. Free to use.",
            "name": "Press kit",
        },
        "pt-br": {
            "path": "pt-br/imprensa/",
            "title": "Kit de imprensa: logos, telas e vídeos",
            "description": "O que é o feedme em uma linha e em um parágrafo, logos em SVG e PNG, telas, nove vídeos "
            "curtos, cores e como escrever o nome. Uso livre.",
            "name": "Kit de imprensa",
        },
        "es": {
            "path": "es/prensa/",
            "title": "Kit de prensa: logos, capturas y videos",
            "description": "Qué es feedme en una línea y en un párrafo, sus logos en SVG y PNG, capturas, nueve videos "
            "cortos, los colores y cómo escribir el nombre. De uso libre.",
            "name": "Kit de prensa",
        },
    },
}
GUIDES = [name for name in PAGES if name not in ("home", "press")]

# Filmed by scripts/video/record.py, and served from media/ beside the site, never from git or from a release. When
# they are filmed again: their lengths in seconds here (a language without one is told of the films of the language it
# `films` names), and `uv run site/press.py posters`, which writes each `version`: the first 8 characters of the file's
# SHA-256. The addresses end in it, since browsers and Cloudflare keep what is in media/ for 30 days by its address.
VIDEOS = {
    "main": {
        "size": (1920, 1080),
        "uploaded": "2026-12-25T12:00:00Z",
        "en": {
            "seconds": 49,
            "version": "9c68d246",
            "title": "From a new agent to a finished card",
            "about": "You connect an agent with a code that works once. It plans the work into cards and claims one, "
            "reads your comment from the browser, writes what it decided in the wiki, and finishes the card. The card "
            "that was waiting for it is ready.",
        },
        "pt-BR": {
            "seconds": 50,
            "version": "4ffa7048",
            "title": "De um agente novo a um card concluído",
            "about": "Você conecta um agente com um código que funciona uma vez. Ele planeja o trabalho em cards e assume "
            "um, lê o seu comentário feito no navegador, escreve na wiki o que decidiu e conclui o card. O card que "
            "esperava por ele fica pronto para começar.",
        },
        "es": {
            "seconds": 49,
            "version": "618d6b81",
            "title": "De un agente nuevo a una tarjeta terminada",
            "about": "Conectas un agente con un código que funciona una sola vez. El agente planifica el trabajo en "
            "tarjetas y toma una, lee el comentario que haces desde el navegador, escribe en la wiki lo que decidió y "
            "termina la tarjeta. La que dependía de ella queda disponible.",
        },
    },
    "race": {
        "size": (1080, 1920),
        "uploaded": "2026-12-25T12:00:00Z",
        "en": {
            "seconds": 18,
            "version": "d82b2164",
            "title": "Two agents, one card",
            "about": "Two agents ask for the same card at the same moment. One gets it. The other is told who has it, "
            "and asks for the next one.",
        },
        "pt-BR": {
            "seconds": 18,
            "version": "33d39dd2",
            "title": "Dois agentes, um card",
            "about": "Dois agentes pedem o mesmo card ao mesmo tempo. Um fica com ele. O outro é avisado de quem pegou "
            "e pede o próximo.",
        },
        "es": {
            "seconds": 18,
            "version": "5a4bb569",
            "title": "Dos agentes, una tarjeta",
            "about": "Dos agentes piden la misma tarjeta en el mismo momento. Uno se la queda. Al otro se le dice quién "
            "la tiene, y pide la siguiente.",
        },
    },
    "reply": {
        "size": (1080, 1920),
        "uploaded": "2026-12-25T12:00:00Z",
        "en": {
            "seconds": 21,
            "version": "8295f3f4",
            "title": "You comment, the agent answers",
            "about": "An agent is working on a card. You comment from the browser, and it reads the comment and answers.",
        },
        "pt-BR": {
            "seconds": 21,
            "version": "847a3323",
            "title": "Você comenta, o agente responde",
            "about": "Um agente trabalha em um card. Você comenta pelo navegador, e ele lê o comentário e responde.",
        },
        "es": {
            "seconds": 21,
            "version": "847a8047",
            "title": "Tú comentas, el agente responde",
            "about": "Un agente trabaja en una tarjeta. Comentas desde el navegador, y él lee el comentario y responde.",
        },
    },
}

LOGOS = [f"{kind}-{theme}" for kind in ("lockup", "wordmark", "symbol") for theme in ("light", "dark")] + [
    "lockup-orange",
    "symbol-orange",
    "symbol-mono",
]

HERE = Path(__file__).resolve().parent
BRAND = HERE.parent / "assets/brand"
SKILLS = HERE.parent / "skills"
DIST = HERE / "dist"
STEPS = 4
FEED_LENGTH = 7
PAGE_BUDGET = 30 * 1024  # HTML, CSS, JS and font of one page, gzipped
JS_BUDGET = 3 * 1024
POSTER_BUDGET = 32 * 1024  # The home page's, which is there before anyone asks for the video.
# What fonts/heading.woff2 has. README.md says how to add to it.
HEADING_CHARACTERS = set(
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789áàâãçéêíñóôõúüÀÁÉÊÍÑÓÚ .,:;?!¿¡’'-()"
)


def head(name, lang):
    page = PAGES[name][lang]
    url = BASE_URL + page["path"]
    alt = page.get("image_alt", f"feedme. {page['title']}")
    title, description, alt = (escape(text) for text in (page["title"], page["description"], alt))
    image = f"{BASE_URL}og/{name}.{lang}.png"
    links = [f'<link rel="canonical" href="{url}">']
    links += [f'<link rel="alternate" hreflang="{code}" href="{href}">' for code, href in alternates(name)]
    others = [words["locale"] for code, words in LANGUAGES.items() if code != lang]
    return "\n".join(
        [
            f"<title>{title}</title>",
            f'<meta name="description" content="{description}">',
            '<meta name="robots" content="max-image-preview:large">',
            *links,
            f'<meta property="og:type" content="{"website" if name == "home" else "article"}">',
            '<meta property="og:site_name" content="feedme">',
            f'<meta property="og:url" content="{url}">',
            f'<meta property="og:title" content="{title}">',
            f'<meta property="og:description" content="{description}">',
            f'<meta property="og:locale" content="{LANGUAGES[lang]["locale"]}">',
            *(f'<meta property="og:locale:alternate" content="{other}">' for other in others),
            f'<meta property="og:image" content="{image}">',
            '<meta property="og:image:width" content="1280">',
            '<meta property="og:image:height" content="640">',
            f'<meta property="og:image:alt" content="{alt}">',
            '<meta name="twitter:card" content="summary_large_image">',
            f'<script type="application/ld+json">{json.dumps(structured(name, lang), ensure_ascii=False)}</script>',
        ]
    )


def structured(name, lang):
    """What the page says of itself, for machines: only what a reader of the page can see too."""
    page, home = PAGES[name][lang], PAGES["home"][lang]
    if name != "home":
        crumbs = [("feedme", home["path"]), (page["name"], page["path"])]
        trail = {
            "@context": "https://schema.org",
            "@type": "BreadcrumbList",
            "itemListElement": [
                {"@type": "ListItem", "position": n, "name": text, "item": BASE_URL + path}
                for n, (text, path) in enumerate(crumbs, 1)
            ],
        }
        return trail if name == "press" else [trail, article(name, lang)]
    code, filmed = LANGUAGES[lang]["code"], filmed_in(lang)
    video = VIDEOS["main"]
    film = {
        "@context": "https://schema.org",
        "@type": "VideoObject",
        "name": f"feedme: {video[code]['title']}",
        "description": video[code]["about"],
        "thumbnailUrl": poster(BASE_URL, "main", filmed),
        "contentUrl": mp4(BASE_URL, "main", filmed),
        "uploadDate": video["uploaded"],
        "duration": f"PT{video[filmed]['seconds']}S",
        "width": video["size"][0],
        "height": video["size"][1],
        "inLanguage": filmed,
    }
    software = {
        "@context": "https://schema.org",
        "@type": "SoftwareApplication",
        "name": "feedme",
        "description": page["description"],
        "url": BASE_URL + page["path"],
        "image": f"{BASE_URL}og/home.{lang}.png",
        "applicationCategory": "DeveloperApplication",
        "operatingSystem": "Linux, macOS, Windows",
        "softwareVersion": version(),
        "license": f"{REPO}/blob/main/LICENSE",
        "downloadUrl": f"{REPO}/releases/latest",
        "sameAs": REPO,
        "offers": {"@type": "Offer", "price": "0", "priceCurrency": "USD"},
    }
    # The name that a search result shows above the address: read from the home page of the host only.
    site = {"@context": "https://schema.org", "@type": "WebSite", "name": "feedme", "url": BASE_URL}
    return [software, film, *([site] if lang == "en" else [])]


def article(name, lang):
    page, makers = PAGES[name][lang], {"@type": "Organization", "name": "feedme", "url": BASE_URL, "sameAs": REPO}
    return {
        "@context": "https://schema.org",
        "@type": "TechArticle",
        "headline": page["title"],
        "description": page["description"],
        "image": f"{BASE_URL}og/{name}.{lang}.png",
        "url": BASE_URL + page["path"],
        "inLanguage": LANGUAGES[lang]["code"],
        "dateModified": PAGES[name]["changed"],
        "author": makers,
        "publisher": makers,
    }


def version():
    return tomllib.loads((HERE.parent / "Cargo.toml").read_text())["package"]["version"]


def major():
    """The tag of the image that follows every release until the next major."""
    return version().split(".")[0]


# How a text names a major: the image, `2.x`, and the tag by itself, in the words of each language.
NAMES_A_MAJOR = [
    r"cluxnei/feedme:v?(\d+)",
    r"\b(\d+)\.x\b",
    r"(?:[Tt]ag|etiqueta) <code>(\d+)",
    r"`(\d+)` \w+ `latest`",
]


def other_majors():
    """Where a text that people copy from names a major that is not that of Cargo.toml: its commands may not exist there.
    The site takes its own from there, `{{major}}`. The READMEs name a release only once it is out, so those of `x.0.0`
    may still be at the major before."""
    root = HERE.parent
    ours = {major()}
    before = {str(int(major()) - 1)} if version().split("-")[0].endswith(".0.0") else set()
    files = [path for path in HERE.rglob("*") if DIST not in path.parents and path != Path(__file__).resolve()]
    files += [*(root / "deploy").rglob("*"), *root.glob("README*.md")]
    found = []
    for path in sorted(path for path in files if path.is_file()):
        try:
            lines = path.read_text(encoding="utf-8").splitlines()
        except UnicodeDecodeError:
            continue  # a picture or a font
        fine = ours | before if path.parent == root else ours
        for number, line in enumerate(lines, 1):
            named = {m[1] for pattern in NAMES_A_MAJOR for m in re.finditer(pattern, line)}
            found += [f"{path.relative_to(root)}:{number} names {other}" for other in sorted(named - fine)]
    return found


def boards_in_english():
    """Where a text in another language has people make a workspace without `--language`, which gives its board's columns
    English names. Each language's commands are copied from the English ones, and look right without it."""
    found = []
    for lang, words in LANGUAGES.items():
        if lang == "en":
            continue
        texts = [HERE / f"{lang}.html", *HERE.glob(f"guides/*.{lang}.html"), HERE.parent / f"README.{words['code']}.md"]
        for path in texts:
            commands = re.findall(r"admin init\b.*", path.read_text(encoding="utf-8").replace("\\\n", ""))
            if any(not re.search(rf"--language {words['code']}(?![\w-])", command) for command in commands):
                found.append(f"{path.relative_to(HERE.parent)}: `admin init` without `--language {words['code']}`")
    return found


def alternates(name):
    page = PAGES[name]
    found = [(words["code"], BASE_URL + page[lang]["path"]) for lang, words in LANGUAGES.items()]
    return [*found, ("x-default", BASE_URL + page["en"]["path"])]


def languages(name, lang, root):
    """Every language by its own name. The page's own is not a link."""
    links = "".join(
        f'<span lang="{words["code"]}" aria-current="true">{words["name"]}</span>'
        if code == lang
        else f'<a href="{root + PAGES[name][code]["path"] or "./"}" lang="{words["code"]}" hreflang="{words["code"]}">{words["name"]}</a>'
        for code, words in LANGUAGES.items()
    )
    return f'<nav class="languages" aria-label="{LANGUAGES[lang]["choose"]}">{links}</nav>'


def filmed_in(lang):
    """The language of the videos on the pages in `lang`, as the names of the files have it."""
    return LANGUAGES[LANGUAGES[lang]["films"]]["code"]


def mp4(root, name, code):
    """The address of a video. Another one under the same name has another address, so no cache answers with the old."""
    return f"{root}media/feedme-{name}-{code}.mp4?v={VIDEOS[name][code]['version']}"


def poster(root, name, code):
    """The same for its poster, which is a file of the site: its version is counted here."""
    path = f"posters/feedme-{name}-{code}.webp"
    return f"{root}{path}?v={hashlib.sha256((HERE / path).read_bytes()).hexdigest()[:8]}"


def terminal(lang, step):
    lines = []
    for ran in json.loads((HERE / f"captured/{LANGUAGES[lang]['shows']}/step-{step}.json").read_text()):
        lines.append(f"<b>$ {escape(ran['command'], quote=False)}</b>")
        lines.append(escape(ran["output"].rstrip(), quote=False))
    return "\n".join(lines)


def step_parts(lang, step):
    """The board, with the card that the story follows marked, so that it can be seen moving."""
    board = captured(lang, f"step-{step}-board")
    key = re.search(r"[A-Z]+-\d+", json.loads((HERE / f"captured/{LANGUAGES[lang]['shows']}/step-3.json").read_text())[0]["command"])[0]
    before, after = board.split(f'<span class="key">{key}</span>')
    start = before.rindex("<article")
    board = f"{before[:start]}<article data-followed{before[start + 8 :]}<span class=\"key\">{key}</span>{after}"
    return {
        f"board-{step}": board,
        f"comments-{step}": captured(lang, f"step-{step}-comments"),
        f"terminal-{step}": terminal(lang, step),
    }


def captured(lang, name):
    """Markup from the app. Its links lead nowhere here, so they only look like links."""
    html = (HERE / f"captured/{LANGUAGES[lang]['shows']}/{name}.html").read_text()
    html = html.replace('<a class="card-title"', '<span class="card-title"').replace('<a class="who', '<span class="who')
    return re.sub(r"<a(?=[ >])", '<span class="link"', html).replace("</a>", "</span>")


def feed(lang):
    items = captured(lang, "activity")
    kept = re.findall(r'<li class="activity".*?</li>', items, re.S)[:FEED_LENGTH]
    return f'<div class="day"><ol class="activity-list">{"".join(kept)}</ol></div>'


def transcript(lang, name):
    """What a guide's commands printed. The prompt says which agent typed, as they are never the same shell."""
    lines = []
    for ran in json.loads((HERE / f"captured/guides/{LANGUAGES[lang]['shows']}.json").read_text())[name]:
        prompt = f"{ran['as']}$" if ran["as"] else "$"
        lines.append(f"<b>{prompt} {escape(ran['command'], quote=False)}</b>")
        lines.append(escape(ran["output"].rstrip(), quote=False) + "\n")
    return "\n".join(lines).rstrip()


def skill(lang, name):
    """The text that people install, from skills/ itself, closed until somebody wants to read it."""
    words = {"en": "Read all of", "pt-br": "Ler o texto inteiro da", "es": "Leer el texto completo de"}[lang]
    text = escape((SKILLS / name / "SKILL.md").read_text().rstrip(), quote=False)
    return f'<details><summary>{words} <code>{name}</code></summary><pre lang="en">{text}</pre></details>'


def guide_list(lang, root, but=None):
    items = "".join(
        f'<li><a href="{root}{PAGES[name][lang]["path"]}">{escape(PAGES[name][lang]["title"])}</a>'
        f"<p>{escape(PAGES[name][lang]['about'])}</p></li>"
        for name in GUIDES
        if name != but
    )
    return f'<ul class="guides">{items}</ul>'


def film(lang, root):
    """The main video. Nothing of it is fetched before somebody presses play, except its poster."""
    code, filmed, video = LANGUAGES[lang]["code"], filmed_in(lang), VIDEOS["main"]
    width, height = video["size"]
    file = mp4(root, "main", filmed)
    instead = {"en": "Download the video", "pt-br": "Baixar o vídeo", "es": "Descargar el video"}[lang]
    return (
        f'<video controls playsinline preload="none" width="{width}" height="{height}" '
        f'poster="{poster(root, "main", filmed)}" aria-label="{escape(video[code]["title"])}" '
        f'aria-describedby="film-text"><source src="{file}" type="video/mp4"><a href="{file}">{instead}</a></video>'
    )


def videos(lang, root):
    """All of them, as pictures that link to the files: nine players would fetch nine posters at once."""
    play, get, silent = {
        "en": ("Watch", "Download MP4", "no sound"),
        "pt-br": ("Assistir", "Baixar MP4", "sem som"),
        "es": ("Ver", "Descargar MP4", "sin sonido"),
    }[lang]
    # Those there are, the ones that the page's own language shows first.
    codes = sorted({filmed_in(code) for code in LANGUAGES}, key=lambda code: (code != filmed_in(lang), code))
    names = {
        "en": {"en": "English", "pt-BR": "Portuguese", "es": "Spanish"},
        "pt-br": {"en": "inglês", "pt-BR": "português", "es": "espanhol"},
        "es": {"en": "inglés", "pt-BR": "portugués", "es": "español"},
    }[lang]
    items = []
    for code in codes:
        for name, video in VIDEOS.items():
            file, (width, height) = mp4(root, name, code), video["size"]
            words, small = video[LANGUAGES[lang]["code"]], (1280, 720) if width > height else (540, 960)
            what = f"{escape(words['title'])}, {names[code]}"
            items.append(
                f'<li class="{"tall" if height > width else "broad"}"><a href="{file}">'
                f'<img src="{poster(root, name, code)}" width="{small[0]}" height="{small[1]}" '
                f'loading="lazy" alt="{play}: {what}"></a><h3>{what}</h3>'
                f"<p>{escape(words['about'])}</p>"
                f'<p class="files">{width} × {height}, {video[code]["seconds"]} s, {silent}. '
                f'<a href="{file}" download aria-label="{get}: {what}">{get}</a></p></li>'
            )
    return f'<ul class="shots films">{"".join(items)}</ul>'


def logos(lang, root):
    """Each logo on the background it is made for."""
    names = {
        "lockup": {"en": "Symbol and name", "pt-br": "Símbolo e nome", "es": "Símbolo y nombre"},
        "wordmark": {"en": "Name", "pt-br": "Nome", "es": "Nombre"},
        "symbol": {"en": "Symbol", "pt-br": "Símbolo", "es": "Símbolo"},
    }
    on = {
        "light": {"en": "for light backgrounds", "pt-br": "para fundo claro", "es": "para fondos claros"},
        "dark": {"en": "for dark backgrounds", "pt-br": "para fundo escuro", "es": "para fondos oscuros"},
        "orange": {"en": "for the orange", "pt-br": "para o laranja", "es": "para el naranja"},
        "mono": {"en": "in one colour", "pt-br": "em uma cor", "es": "en un color"},
    }
    items = []
    for file in LOGOS:
        kind, _, theme = file.partition("-")
        what = f"{names[kind][lang]}, {on[theme][lang]}"
        links = " ".join(
            f'<a href="{root}press/feedme-{file}.{form}" download aria-label="{form.upper()}: {what}">{form.upper()}</a>'
            for form in ("svg", "png")
        )
        size = {"lockup": (196, 32), "wordmark": (156, 32), "symbol": (44, 40)}[kind]
        items.append(
            f'<li><span class="on {theme}"><img src="{root}press/feedme-{file}.svg" alt="" width="{size[0]}" '
            f'height="{size[1]}"></span><p>{what}</p><p class="files">{links}</p></li>'
        )
    return f'<ul class="logos">{"".join(items)}</ul>'


def screenshots(lang, root):
    names = {
        "board": {"en": "The board", "pt-br": "O board", "es": "El tablero"},
        "card": {"en": "A card and its comments", "pt-br": "Um card e seus comentários", "es": "Una tarjeta y sus comentarios"},
        "wiki": {"en": "A wiki page", "pt-br": "Uma página da wiki", "es": "Una página de la wiki"},
    }
    on = {"light": {"en": "light", "pt-br": "claro", "es": "claro"}, "dark": {"en": "dark", "pt-br": "escuro", "es": "oscuro"}}
    items = []
    for shot, name in names.items():
        for theme in on:
            what = f"{name[lang]}, {on[theme][lang]}"
            file, small = (f"{root}{folder}/feedme-{shot}-{theme}.{LANGUAGES[lang]['shows']}" for folder in ("press", "posters"))
            items.append(
                f'<li><a href="{file}.png"><img src="{small}.webp" width="800" height="500" loading="lazy" alt="{what}"></a>'
                f'<p class="files">{what}. <a href="{file}.png" download aria-label="PNG: {what}">PNG</a></p></li>'
            )
    return f'<ul class="shots">{"".join(items)}</ul>'


def swatches(lang):
    """docs/brand.md has them for people who work on feedme; this is where they are defined."""
    source = (BRAND / "build.py").read_text()
    names = {
        "bg": {"en": "Background", "pt-br": "Fundo", "es": "Fondo"},
        "text": {"en": "Text", "pt-br": "Texto", "es": "Texto"},
        "line": {"en": "Lines", "pt-br": "Linhas", "es": "Líneas"},
        "brand": {"en": "Orange: the symbol, and grounds", "pt-br": "Laranja: o símbolo e fundos", "es": "Naranja: el símbolo y fondos"},
        "accent": {"en": "Orange in text and links", "pt-br": "Laranja em textos e links", "es": "Naranja en textos y enlaces"},
    }
    themes = [dict(re.findall(r'"(\w+)": "(#\w{6})"', re.search(rf"^{t} = (.*)", source, re.M)[1])) for t in ("LIGHT", "DARK")]
    cell = '<td><span class="swatch" style="background:{0}"></span><code>{0}</code></td>'
    rows = "".join(
        f'<tr><th scope="row">{name[lang]}</th>{"".join(cell.format(theme[role]) for theme in themes)}</tr>'
        for role, name in names.items()
    )
    head = {"en": ("Role", "Light", "Dark"), "pt-br": ("Uso", "Claro", "Escuro"), "es": ("Uso", "Claro", "Oscuro")}[lang]
    columns = "".join(f'<th scope="col">{name}</th>' for name in head)
    return f'<div class="scroll"><table><thead><tr>{columns}</tr></thead><tbody>{rows}</tbody></table></div>'


def press_kit(folder):
    """Everything of the press page but the videos, one by one and in a zip. The same files give the same zip."""
    folder.mkdir(exist_ok=True)
    files = {f"screenshots/{path.name}": path for path in sorted((HERE / "press").glob("*.??*.png"))}
    for name in LOGOS:
        files[f"logos/feedme-{name}.svg"] = BRAND / f"{name}.svg"
        files[f"logos/feedme-{name}.png"] = HERE / f"press/feedme-{name}.png"
    for name, path in files.items():
        shutil.copyfile(path, folder / Path(name).name)
    texts = {
        "README.txt": f"feedme's press kit. The videos, the texts and the colours are at {BASE_URL}press/\n"
        "\nWrite the name in lowercase, even at the start of a sentence: feedme.\n"
        "Files named light are for light backgrounds, and dark for dark ones.\n"
        "Everything here is under the MIT license, in LICENSE.txt.\n",
        "LICENSE.txt": (HERE.parent / "LICENSE").read_text(),
    }
    contents = {name: path.read_bytes() for name, path in files.items()}
    contents |= {name: text.encode() for name, text in texts.items()}
    with zipfile.ZipFile(folder / "feedme-press.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for name, data in sorted(contents.items()):
            entry = zipfile.ZipInfo(f"feedme-press/{name}", (2026, 1, 1, 0, 0, 0))
            entry.external_attr = 0o644 << 16
            entry.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(entry, data)


def css(*sheets):
    sheet = "\n".join((HERE / name).read_text() for name in sheets)
    if "guide.css" not in sheets:
        # The product's own styles, only for what is inside .app.
        sheet += '\n@font-face { font-family: product; src: url("{{root}}product.woff2") format("woff2"); font-weight: 400 700; font-display: swap; }'
        sheet += "\n.app {\n" + (HERE / "captured/app.css").read_text() + "\n}\n"
    sheet = re.sub(r"/\*.*?\*/", "", sheet, flags=re.S)
    return re.sub(r"\s*\n\s*", "\n", sheet).strip()


def render(name, lang):
    page = PAGES[name][lang]
    root = "../" * page["path"].count("/")
    parts = {
        "head": head(name, lang),
        "root": root,
        "languages": languages(name, lang, root),
        "home": root + LANGUAGES[lang]["home"] or "./",
        "version": version(),
        "major": major(),
    }
    if name == "home":
        html = (HERE / f"{lang}.html").read_text()
        parts |= {"css": css("style.css"), "feed": feed(lang), "guides": guide_list(lang, root)}
        parts |= {"film": film(lang, root), "film-text": escape(VIDEOS["main"][LANGUAGES[lang]["code"]]["about"])}
        for step in range(1, STEPS + 1):
            parts |= step_parts(lang, step)
    else:
        html = (HERE / f"guides/shell.{lang}.html").read_text()
        html = html.replace("{{content}}", (HERE / f"guides/{name}.{lang}.html").read_text())
        parts |= {"css": css("style.css", "guide.css"), "name": escape(page["name"])}
        parts |= {"title": escape(page["title"]), "guides": guide_list(lang, root, but=name)}
        if name == "skills":
            shown = re.findall(r"\{\{skill:([\w-]+)\}\}", html)
            assert sorted(shown) == sorted(path.name for path in SKILLS.iterdir()), f"{name}.{lang} shows {shown}"
        if name == "press":
            parts |= {"css": css("style.css", "guide.css", "press.css"), "logos": logos(lang, root)}
            parts |= {"screenshots": screenshots(lang, root), "videos": videos(lang, root), "swatches": swatches(lang)}
            zipped = (DIST / "press/feedme-press.zip").stat().st_size / 1e6
            parts["zip-size"] = f"{zipped:.1f} MB".replace(".", "." if lang == "en" else ",")
            # Nothing on it is a guide, so these are not "more" of them.
            html = html.replace(f"<h2>{LANGUAGES[lang]['guide_list']}</h2>", {"en": "<h2>Guides</h2>", "pt-br": "<h2>Guias</h2>", "es": "<h2>Guías</h2>"}[lang])

    def fill(found):
        kind, _, key = found[1].partition(":")
        if kind == "page":  # a link to another page
            return root + PAGES[key][lang]["path"]
        if kind == "run":
            return f'<pre class="terminal">{transcript(lang, key)}</pre>'
        if kind == "file":
            text = (HERE / key).read_text().rstrip().replace("{{major}}", major())
            return f"<pre>{escape(text, quote=False)}</pre>"
        if kind == "skill":
            return skill(lang, key)
        # The styles have a {{root}} of their own.
        return parts[kind].replace("{{root}}", root)

    html = re.sub(r"<!--.*?-->\n?", "", html, flags=re.S)
    # Browsers keep the script for a day, and a page must not run with that of another release.
    stamp = hashlib.sha256((HERE / "replay.js").read_bytes()).hexdigest()[:8]
    html = html.replace('replay.js"', f'replay.js?{stamp}"')
    html = re.sub(r"\{\{([\w:./-]+)\}\}", fill, html)
    flags = lambda pre: re.sub(r"(?<=\s)--?\w[\w-]*", r'<span class="flag">\g<0></span>', pre[0])
    html = re.sub(r"<pre.*?</pre>", flags, html, flags=re.S)
    # Indentation is bytes of the budget that no browser shows, but in a <pre>.
    parts = re.split(r"(<pre.*?</pre>)", html, flags=re.S)
    html = "".join(part if part.startswith("<pre") else re.sub(r"\n[ \t]+", "\n", part) for part in parts)
    headings = " ".join(re.findall(r"<h[12][^>]*>(.*?)</h[12]>", html.split('class="app')[0], re.S))
    missing = set(re.sub(r"<.*?>|\s", "", headings)) - HEADING_CHARACTERS
    assert not missing, f"{name}.{lang}: the headings' font has no {missing}"
    return html


def missing():
    """What a page lacks to be in every language: its words in PAGES, its text, its image, or a section of it."""
    lacks = [f"guides/shell.{lang}.html" for lang in LANGUAGES if not (HERE / f"guides/shell.{lang}.html").is_file()]
    for name, page in PAGES.items():
        sections = {}
        for lang, words in LANGUAGES.items():
            fields = page["en"].keys() - page.get(lang, {}).keys()
            lacks += [f"PAGES: {name}, {lang}, {field}" for field in sorted(fields)]
            if not page.get(lang, {}).get("path", words["home"]).startswith(words["home"]):
                lacks.append(f"PAGES: {name}, {lang}, a path under {words['home']}")
            text = HERE / (f"{lang}.html" if name == "home" else f"guides/{name}.{lang}.html")
            lacks += [str(file.relative_to(HERE)) for file in (text, HERE / f"og/{name}.{lang}.png") if not file.is_file()]
            if text.is_file():
                sections[lang] = len(re.findall(r"<h[23]", text.read_text()))
        if len(set(sections.values())) > 1:
            lacks.append(f"{name}: a heading in some language, of {sections}")
    for name, video in VIDEOS.items():
        lacks += [f"VIDEOS: {name}, {words['code']}" for words in LANGUAGES.values() if words["code"] not in video]
    return lacks


def check_addresses():
    """The site shares its host with the app, which nginx asks first for the addresses in its list."""
    conf = (HERE.parent / "deploy/nginx/feedme.conf").read_text()
    apps = set(re.search(r"location ~ \^/\(([\w|]+)\)\(/\|\$\) \{", conf)[1].split("|")) | {"media"}
    taken = {path.name for path in DIST.iterdir()} & apps
    assert not taken, f"these addresses are the app's or the videos': {taken}"


def moved():
    """GitHub Pages cannot answer 301. A refresh after 0 seconds is what search engines take for one."""
    for page in PAGES.values():
        # The languages that the site had there. What came later was never at the old address.
        for lang in ("en", "pt-br"):
            words = LANGUAGES[lang]
            url = BASE_URL + page[lang]["path"]
            text = {"en": "This page is now at", "pt-br": "Esta página agora está em"}[lang]
            folder = DIST / page[lang]["path"]
            folder.mkdir(parents=True, exist_ok=True)
            (folder / "index.html").write_text(
                f'<!DOCTYPE html>\n<html lang="{words["code"]}">\n<head>\n<meta charset="utf-8">\n'
                '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
                f'<title>{escape(page[lang]["title"])}</title>\n'
                f'<meta http-equiv="refresh" content="0; url={url}">\n<link rel="canonical" href="{url}">\n'
                f'</head>\n<body><p>{text} <a href="{url}">{url}</a>.</p></body>\n</html>\n'
            )
    # For any other address. Not a redirect: which page it meant is not known.
    (DIST / "404.html").write_text(
        '<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n<title>feedme has moved</title>\n'
        f'</head>\n<body><p>feedme is now at <a href="{BASE_URL}">{BASE_URL}</a>.</p>'
        f'<p lang="pt-BR">O feedme agora está em <a href="{BASE_URL}pt-br/">{BASE_URL}pt-br/</a>.</p></body>\n</html>\n'
    )


def llms_txt():
    """https://llmstxt.org: what there is to read, for a model that was given the site's address."""
    docs = f"{REPO.replace('github.com', 'raw.githubusercontent.com')}/main/docs"
    guides = [PAGES[name]["en"] for name in GUIDES]
    return "\n".join(
        [
            "# feedme",
            "",
            f"> {PAGES['home']['en']['description']}",
            "",
            "Agents write through MCP, the command line or the JSON API. In the web UI people follow along, comment, "
            "move and resize the frames of a canvas, and manage projects, boards, columns, agents and tokens; cards, "
            "pages and frames are not edited there. It is not an RSS reader.",
            "",
            "## Docs",
            "",
            f"- [MCP]({docs}/mcp.md): connecting Claude Code, Codex, Gemini CLI and others, and the tools",
            f"- [Command line]({docs}/cli.md): install, the working loop, exit codes, every command",
            f"- [HTTP API]({docs}/api.md): cards, claims, pages, canvases, events",
            f"- [Configuration]({docs}/configuration.md): options and environment variables",
            f"- [Operations]({docs}/operations.md): administering, proxies, upgrades, backups",
            f"- [Architecture]({docs}/architecture.md): how it fits together",
            "",
            "## Guides",
            "",
            *(f"- [{page['title']}]({BASE_URL}{page['path']}): {page['about']}" for page in guides),
            "",
            "## Optional",
            "",
            f"- [Source]({REPO}): Rust, MIT license",
            f"- [Press kit]({BASE_URL}{PAGES['press']['en']['path']}): logos, screenshots, videos, colours",
            f"- [Em português]({BASE_URL}pt-br/): the same site in Brazilian Portuguese",
            *(f"- [{PAGES[name]['pt-br']['title']}]({BASE_URL}{PAGES[name]['pt-br']['path']})" for name in GUIDES),
            f"- [En español]({BASE_URL}es/): the same site in Spanish",
            *(f"- [{PAGES[name]['es']['title']}]({BASE_URL}{PAGES[name]['es']['path']})" for name in GUIDES),
            "",
        ]
    )


def sitemap():
    urls = []
    for name, page in PAGES.items():
        links = "".join(f'<xhtml:link rel="alternate" hreflang="{c}" href="{h}"/>' for c, h in alternates(name))
        for lang in LANGUAGES:
            loc = BASE_URL + page[lang]["path"]
            urls.append(f"<url><loc>{loc}</loc><lastmod>{page['changed']}</lastmod>{links}</url>")
    return (
        '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" '
        'xmlns:xhtml="http://www.w3.org/1999/xhtml">\n' + "\n".join(urls) + "\n</urlset>\n"
    )


def size(data):
    return len(gzip.compress(data, 9))


def main():
    shutil.rmtree(DIST, ignore_errors=True)
    DIST.mkdir()
    if "--moved" in sys.argv:
        return moved()
    if lacks := missing():
        sys.exit("every page is in every language, and these are missing:\n  " + "\n  ".join(lacks))
    if "--check" in sys.argv and (others := other_majors()):
        sys.exit(f"feedme is at {major()}, and not everywhere:\n  " + "\n  ".join(others))
    if "--check" in sys.argv and (english := boards_in_english()):
        sys.exit("a board with columns in English, for who reads another language:\n  " + "\n  ".join(english))
    script = (HERE / "replay.js").read_bytes()
    font = (HERE / "fonts/heading.woff2").read_bytes()
    (DIST / "replay.js").write_bytes(script)
    (DIST / "heading.woff2").write_bytes(font)
    # The product's, with the few letters that captured/ has: only the home page asks for it.
    product = (HERE / "captured/app.woff2").read_bytes()
    (DIST / "product.woff2").write_bytes(product)
    shutil.copy(HERE / "fonts/OFL.txt", DIST / "heading-OFL.txt")
    shutil.copytree(HERE / "og", DIST / "og")
    shutil.copytree(HERE / "posters", DIST / "posters")
    press_kit(DIST / "press")
    for name in ("favicon.svg", "lockup-light.svg", "lockup-dark.svg"):
        shutil.copy(BRAND / name, DIST / name)

    over = size(script) > JS_BUDGET
    for name, page in PAGES.items():
        for lang in LANGUAGES:
            folder = DIST / page[lang]["path"]
            folder.mkdir(parents=True, exist_ok=True)
            html = render(name, lang).encode()
            (folder / "index.html").write_bytes(html)
            # Only the home page has a script, and the product's font.
            total = size(html) + len(font) + (size(script) + len(product) if name == "home" else 0)
            over |= total > PAGE_BUDGET
            print(f"{total:>6} of {PAGE_BUDGET} bytes gzipped: /{page[lang]['path']}")
    for words in LANGUAGES.values():
        for image in (HERE / "captured" / words["shows"]).glob("*.webp"):
            shutil.copy(image, DIST / words["home"] / image.name)

    (DIST / "llms.txt").write_text(llms_txt())
    (DIST / "sitemap.xml").write_text(sitemap())
    (DIST / "robots.txt").write_text(f"User-agent: *\nAllow: /\n\nSitemap: {BASE_URL}sitemap.xml\n")
    for code in sorted({filmed_in(lang) for lang in LANGUAGES}):
        weight = (DIST / f"posters/feedme-main-{code}.webp").stat().st_size
        over |= weight > POSTER_BUDGET
        print(f"{weight:>6} of {POSTER_BUDGET} bytes: the main video's poster, {code}")
    check_addresses()
    if over and "--check" in sys.argv:
        sys.exit("over budget")


if __name__ == "__main__":
    main()
