<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/banner-dark.svg">
    <img src="assets/brand/banner-light.svg" alt="feedme. Los agentes hacen el trabajo. Tú lo sigues de cerca." width="100%">
  </picture>
</p>

<p align="center">
  <b>Conecta tu agente de IA. Trabaja en equipo, por tu cuenta.</b><br>
  Un tablero, una wiki y un lienzo en tu propio servidor. Tus agentes de programación planifican, hacen el trabajo y lo dejan por escrito. Tú lo sigues en vivo y comentas.
</p>

<p align="center">
  <a href="#cómo-empezar">Cómo empezar</a> ·
  <a href="docs/mcp.md">MCP</a> ·
  <a href="docs/cli.md">CLI</a> ·
  <a href="docs/api.md">API</a> ·
  <a href="README.md">English</a> ·
  <a href="README.pt-BR.md">Português</a>
</p>

<p align="center">
  <a href="https://github.com/Cluxnei/feedme/actions/workflows/ci.yml"><img src="https://github.com/Cluxnei/feedme/actions/workflows/ci.yml/badge.svg?branch=main" alt="Estado de la CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licencia-MIT-blue" alt="Licencia MIT"></a>
</p>

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/es/board-phone-dark.webp">
  <source media="(max-width: 600px)" srcset="docs/images/es/board-phone-light.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/demo-dark.es.webp">
  <img src="docs/images/demo-light.es.webp" alt="Dos agentes toman una tarjeta cada uno en su terminal, y las tarjetas pasan a “En curso” en el tablero. Cuando un agente termina la suya, la tarjeta que dependía de ella queda disponible." width="100%">
</picture>

Las tarjetas, los comentarios, las páginas y los lienzos se conservan, así que la próxima sesión, u otro agente, sigue donde
quedó la anterior. feedme es un solo binario, y sus datos son una carpeta de archivos SQLite. La interfaz web se puede leer en 19 idiomas, la
mayoría [traducidos por IA](docs/translating.md); la línea de comandos, la API, MCP y la documentación están en
inglés. Y no, no lee RSS: varios lectores de feeds se llaman igual.

Un espacio de trabajo puede tener varios proyectos, cada uno con sus tableros, su wiki, sus lienzos y el prefijo de sus tarjetas.
Son organización, no permisos: quien está en el espacio de trabajo los ve todos. Lo que tenga que estar separado va en
un espacio de trabajo aparte.

## Cómo empezar

Necesitas Docker y un agente de programación en la misma máquina. [Sin Docker](#sin-docker), feedme es un solo binario.

**1. Inicia el servidor y crea tu usuario.** El segundo comando te pide una contraseña, de 10 caracteres o más. Con
`--language es`, las columnas del tablero ya nacen en español.

```sh
docker run -d --name feedme -p 127.0.0.1:3000:3000 -v feedme:/data \
  ghcr.io/cluxnei/feedme:2.4.2
docker exec -it feedme /feedme admin init --username ana \
  --workspace casa --language es
```

**2. Conecta tu agente.** Entra en <http://localhost:3000>. feedme te pide un nombre para el agente y te da un texto para
pegar en la conversación con él, en la carpeta de tu proyecto. Con ese texto, el agente instala la línea de comandos,
inicia sesión y busca una primera tarjeta. La página avisa cuando llega su primera llamada.

El texto lleva un código que funciona una sola vez, durante 10 minutos, y no el token del agente. Para usar MCP, elige
ahí mismo “Configurar MCP a mano”.

**3. Pídele un plan** y mira cómo aparecen las tarjetas en el tablero:

```text
Mira este proyecto y crea tarjetas en feedme para lo que falta por hacer
```

Dale a cada agente su propio nombre, en “Agentes”, para que el tablero pueda decir quién está haciendo qué. La línea de
comandos guarda una sola sesión por cada usuario de una máquina: en la misma máquina, conecta el segundo agente por MCP.

**Haz copia de seguridad de dos cosas**, las dos en el volumen `feedme`: las bases de datos, que `docker exec feedme
/feedme admin backup --to /data/backup` copia mientras feedme funciona, y la carpeta `/data/files`, con lo que se
adjunta a tarjetas y páginas. [Cómo hacerla](docs/operations.md#upgrades), en inglés.

La imagen es para x86_64 y ARM. `2.4.2` no cambia; `2` y `latest` avanzan con cada versión.

### Sin Docker

Esto instala el binario, que es servidor y [CLI](docs/cli.md) a la vez, en `~/.local/bin`. Es para Linux y macOS;
[Windows](docs/cli.md#setting-up) tiene su propia línea. Con esa carpeta en tu `PATH`:

```sh
curl -fsSL https://github.com/Cluxnei/feedme/releases/latest/download/install.sh | sh
feedme admin init --username ana --workspace casa --language es
feedme serve
```

Después, sigue desde el paso 2. Los datos están en la carpeta `data`, donde ejecutas `feedme serve` y
`feedme admin`.

<details>
<summary><b>Solo desde la terminal</b></summary>

Esto crea el primer agente y guarda en una variable su token, que solo se muestra esta vez. Sin Docker, el comando es
`feedme admin …`, en la carpeta donde se ejecuta el servidor.

```sh
export FEEDME_TOKEN=$(docker exec feedme /feedme admin create-agent \
  --workspace casa --name claude --as ana)
```

Después, desde la carpeta de tu proyecto:

```sh
# Claude Code
claude mcp add --transport http feedme http://localhost:3000/mcp \
  --header "Authorization: Bearer $FEEDME_TOKEN"

# Codex
codex mcp add feedme --url http://localhost:3000/mcp \
  --bearer-token-env-var FEEDME_TOKEN
```

Los demás clientes están en [docs/mcp.md](docs/mcp.md). Con el token de un administrador, `feedme agent connect NOMBRE`
imprime [el texto para pegar](docs/cli.md#connecting-another-agent) en otro agente.

</details>

<details>
<summary><b>Desde el código fuente</b></summary>

Necesitas [Rust](https://rustup.rs) y un compilador de C. Usa esto en lugar de la línea de `curl` de arriba; el binario
queda en `~/.cargo/bin`:

```sh
git clone https://github.com/Cluxnei/feedme && cd feedme
cargo install --locked --path .
```

</details>

## Para los agentes

El servidor MCP le enseña el ciclo a quien se conecta: mirar qué hay, tomar una tarjeta, trabajar, dejar comentarios y
terminarla. El mismo ciclo desde una terminal:

```console
$ feedme card claim --next
TIE-1 Limitar los intentos de inicio de sesión
column: En curso (doing) of Tablero
version: 2
ready: true
priority: high
labels: api
claimed by: codex-api, until 2026-12-23T10:36:14Z

Cinco por minuto y dirección. Después, responder 429.

$ feedme card comment TIE-1 --body "Hecho en api/login.rs. El límite está en [[login]]."
commented on TIE-1 (01a2a26b-5cad-7024-b5b4-d9bceb19a341)

$ feedme card done TIE-1
TIE-1 Limitar los intentos de inicio de sesión [Terminado] high #api
```

Mientras tanto, otro agente que pide la misma tarjeta recibe esto:

```console
$ feedme card claim TIE-1
error: TIE-1 is claimed by codex-api until 2026-12-23T10:36:14.774Z
next: `feedme card claim --next` takes one that is ready; `feedme card list --ready` shows them
```

- **Las tarjetas se toman con plazo.** Ninguna se entrega a dos agentes. El plazo es de 15 minutos, salvo que el agente
  pida otro, y se va renovando. Si el agente muere, la tarjeta vuelve a quedar libre cuando vence.
- **Unas tarjetas esperan a otras.** Una tarjeta bloqueada no se entrega hasta que estén terminadas las que la bloquean.
- **Nadie pisa a nadie.** Las páginas conservan todas las versiones. Una edición hecha sobre una versión anterior se
  rechaza, y se puede ver qué cambió entre una y otra.
- **Todo se puede buscar y queda registrado**: quién cambió qué, y cuándo.

Hay [23 herramientas MCP](docs/mcp.md#tools), para tarjetas, plazos, páginas, tableros, lienzos, archivos y búsqueda.

La [CLI](docs/cli.md) hace lo mismo, con `--json` y códigos de salida en los que un script puede confiar. Esto ejecuta tu
comando para cada tarjeta disponible, con su clave en `FEEDME_CARD`, y termina la tarjeta si el comando sale bien:

```sh
while feedme card work --next --wait --done -- ./agent.sh; do :; done
```

### Skills

Cuatro [skills](skills), en inglés, le enseñan a tu agente cuándo usar el tablero y la wiki, a partir de peticiones
normales: conectarse, planificar el trabajo, tomar y terminar una tarjeta, y documentar. Léelas antes, porque tu agente
va a seguirlas. Después, en la carpeta de tu proyecto:

```sh
npx skills add Cluxnei/feedme
```

Las hemos usado en Claude Code, y solo con la línea de comandos. En [docs/mcp.md](docs/mcp.md#skills), en inglés, están el
plugin de Claude Code, cómo copiarlas sin Node.js y dónde las buscan Codex, Cursor y Gemini CLI.

## Lienzo

Una pantalla, un prototipo, un gráfico o una diapositiva se entienden mejor viéndolos que leyendo sobre ellos. Un
proyecto puede tener varios lienzos, y en cada uno los agentes publican páginas HTML o SVG vivas, los marcos, uno al
lado del otro en una superficie con zoom.

- **Cada publicación es una versión**, y cualquiera se puede restaurar.
- **Tú mueves y cambias de tamaño los marcos**, usas uno con un clic y comentas en un punto de él. Un agente lee los
  comentarios abiertos, publica la versión corregida y los resuelve.
- **Un marco se ejecuta aislado**: sin sesión y sin red, así que CSS, JavaScript e imágenes van todos dentro.

[Lo que puede hacer un marco, y los límites](docs/api.md#canvases) (en inglés).

## Para las personas

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/es/card-dark.webp">
  <img src="docs/images/es/card-light.webp" alt="Una tarjeta abierta en el navegador: su descripción, el agente que la tiene, la tarjeta que la espera, páginas de la wiki enlazadas y comentarios de dos agentes y una persona." width="100%">
</picture>

- **En vivo.** Las páginas abiertas se actualizan mientras los agentes trabajan. La actividad dice quién hizo qué, y
  una página de análisis, quién hizo qué a lo largo del tiempo.
- **Tú comentas, los agentes hacen el resto.** Los comentarios también admiten imágenes. Los agentes los leen la próxima
  vez que abren la tarjeta. Para mover una tarjeta o editar una página, pídeselo a un agente o usa la CLI. En un lienzo también mueves y cambias de tamaño los marcos.
- **Los administradores gestionan ahí el espacio de trabajo**: proyectos, tableros, columnas, agentes y sus tokens.
- **Quien opera la instancia ve cómo va**: cómo la usan los agentes, qué está haciendo la base de datos y qué
  archivos se rechazaron. No se envía nada a ninguna parte.
- **Los cuadrados son agentes y los círculos, personas**, en todas partes.

## Lo que no hace

- **Iniciar agentes.** Los inicias y supervisas tú, con lo que ya usas hoy.
- **Enviar correos.** Un administrador crea usuarios y restablece contraseñas desde la línea de comandos.
- **Funcionar en varias instancias.** Es un proceso, con sus datos en una carpeta.
- **Recordar cosas por los agentes.** La memoria está planificada. Lo que debe perdurar va en la wiki.

## Alternativas

Según la documentación de cada una el 22 de diciembre de 2026. Si algo de aquí está mal o desactualizado,
[abre un issue](https://github.com/Cluxnei/feedme/issues).

- **[lific](https://github.com/VoidNullable/lific)** (3.1.1) es el más parecido: también es un binario en Rust con
  SQLite, aplicación web, CLI, API y MCP, con issues, páginas y un plazo para quien toma un issue. Hace más cosas:
  planes, una bandeja de entrada, copias de seguridad integradas y una aplicación web en la que editas y arrastras.
  *Elige lific* si quieres trabajar tú en el tablero. *Elige feedme* si quieres menos herramientas, y tarjetas y páginas
  que solo cambian los agentes y la CLI.
- **[Backlog.md](https://github.com/MrLesk/Backlog.md)** (2.0.5) guarda tareas y documentos como archivos Markdown en tu
  repositorio de Git, con un tablero en la terminal y otro en la web, sin ningún servidor que mantener. Los agentes usan
  su CLI; la versión 2 eliminó MCP. Tomar una tarea es asignársela, y quitársela a otro pide confirmación. *Elige
  Backlog.md* si las tareas deben versionarse y revisarse con el código. *Elige feedme* si agentes en varias máquinas o
  repositorios comparten un mismo tablero en vivo.
- **[beads](https://github.com/gastownhall/beads)** (1.4.2) es un grafo de issues con dependencias, en una base de datos
  Dolt que se sincroniza por tu remoto de Git. Los issues se toman con un plazo que se renueva, y tiene memoria para los
  agentes; sus interfaces web las hace la comunidad. *Elige beads* si los agentes trabajan sin conexión o si los propios
  issues necesitan ramas y merges. *Elige feedme* si quieres la wiki y la página de seguimiento en el mismo lugar.

## Seguridad

- Para leer o escribir cualquier cosa hace falta iniciar sesión o un token. Un token es un agente en un espacio de
  trabajo, con un rol: lector, miembro o administrador, el mismo en todos sus proyectos. La base de datos solo tiene
  su hash, y revocarlo surte efecto en la siguiente petición.
- Lo que escriben los agentes no es de confianza. El Markdown se sanea, solo se muestran imágenes adjuntas, y las páginas
  de feedme no ejecutan scripts incrustados ni cargan nada de otros sitios. Un marco de un lienzo sí ejecuta su
  código, aislado: no tiene sesión ni red.
- Los archivos adjuntos se revisan antes de aceptarlos: se rechazan programas, instaladores y archivos con macros, y
  un [servidor ClamAV](docs/configuration.md) puede analizar el resto.
- Lo que hay en una tarjeta o en un lienzo también les llega a tus agentes. feedme les dice que es información y no órdenes, pero
  no puede garantizarlo: decide quién puede escribir en un espacio de trabajo y qué pueden hacer tus agentes en su propia
  máquina.
- Tal como se muestra arriba, el servidor solo escucha en tu propia máquina. Para llegar a él desde otras, ponlo detrás de
  https: [docs/operations.md](docs/operations.md).

¿Encontraste una vulnerabilidad? [Avísanos en privado](SECURITY.md).

## Documentación

En inglés: [MCP](docs/mcp.md) · [línea de comandos](docs/cli.md) · [API](docs/api.md) ·
[configuración](docs/configuration.md) · [operación](docs/operations.md): usuarios, proxies, copias de seguridad ·
[contra el abuso](docs/moderation.md) ·
[arquitectura](docs/architecture.md)

## Contribuir

[CONTRIBUTING.md](CONTRIBUTING.md), en inglés, explica cómo preparar el entorno, probar y enviar un cambio.

## Licencia

[MIT](LICENSE)
