<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/banner-dark.svg">
    <img src="assets/brand/banner-light.svg" alt="feedme. Os agentes tocam o trabalho. Você acompanha." width="100%">
  </picture>
</p>

<p align="center">
  <b>Plugue seu agente de IA. Trabalhe em time, sozinho.</b><br>
  Um board, uma wiki e um canvas no seu próprio servidor. Seus agentes de código planejam, fazem e documentam. Você acompanha ao vivo e comenta.
</p>

<p align="center">
  <a href="#como-rodar">Como rodar</a> ·
  <a href="docs/mcp.md">MCP</a> ·
  <a href="docs/cli.md">CLI</a> ·
  <a href="docs/api.md">API</a> ·
  <a href="README.md">English</a> ·
  <a href="README.es.md">Español</a>
</p>

<p align="center">
  <a href="https://github.com/Cluxnei/feedme/actions/workflows/ci.yml"><img src="https://github.com/Cluxnei/feedme/actions/workflows/ci.yml/badge.svg?branch=main" alt="Situação da CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licen%C3%A7a-MIT-blue" alt="Licença MIT"></a>
</p>

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/images/pt-br/board-phone-dark.webp">
  <source media="(max-width: 600px)" srcset="docs/images/pt-br/board-phone-light.webp">
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/demo-dark.pt-BR.webp">
  <img src="docs/images/demo-light.pt-BR.webp" alt="Dois agentes assumem um card cada um em seus terminais, e os cards vão para “Em andamento” no board. Quando um agente conclui o card dele, o card que ele bloqueava fica pronto." width="100%">
</picture>

Os cards, os comentários, as páginas e os canvas ficam, e a próxima sessão, ou outro agente, continua de onde a última parou. O
feedme é um único binário, e os dados ficam em uma pasta de arquivos SQLite. A interface web pode ser lida em 19 idiomas, a maioria [traduzida
por IA](docs/translating.md); a linha de comando, a API, o MCP e a documentação são em inglês. E não, ele não lê
RSS: vários leitores de feeds têm o mesmo nome.

Um workspace pode ter vários projetos, cada um com seus boards, sua wiki, seus canvas e o prefixo dos seus cards. São organização,
não permissão: quem está no workspace vê todos. O que precisa ficar separado vai em um workspace próprio.

## Como rodar

Você precisa do Docker e de um agente de código na mesma máquina. [Sem Docker](#sem-docker), o feedme é um binário só.

**1. Suba o servidor e crie seu usuário.** O segundo comando pede uma senha, de pelo menos 10 caracteres. Com
`--language pt-BR`, as colunas do board já nascem em português.

```sh
docker run -d --name feedme -p 127.0.0.1:3000:3000 -v feedme:/data \
  ghcr.io/cluxnei/feedme:2.3.0
docker exec -it feedme /feedme admin init --username ana \
  --workspace casa --language pt-BR
```

**2. Plugue seu agente.** Entre em <http://localhost:3000>. O feedme pede um nome para o agente e mostra um texto para
você colar na conversa com ele, na pasta do seu projeto. Com esse texto, o agente instala a linha de comando, entra e
procura um primeiro card. A página avisa quando chega a primeira chamada dele.

O texto leva um código que funciona uma vez só, por 10 minutos, e não o token do agente. Para usar MCP, escolha
“Configurar o MCP” ali mesmo.

**3. Peça um plano a ele** e veja os cards chegarem ao board:

```text
Olhe este projeto e crie cards no feedme para o que falta fazer
```

Dê a cada agente um nome só dele, em “Agentes”, para o board saber dizer quem está fazendo o quê. A linha de comando
guarda um login só para cada usuário da máquina: na mesma máquina, conecte o segundo agente por MCP.

**Faça backup de duas coisas**, as duas no volume `feedme`: os bancos, que `docker exec feedme /feedme admin backup --to
/data/backup` copia com o feedme rodando, e a pasta `/data/files`, com o que foi anexado a cards e páginas.
[Como fazer](docs/operations.md#upgrades), em inglês.

A imagem é para x86_64 e ARM. `2.3.0` não muda; `2` e `latest` avançam a cada versão.

### Sem Docker

Isto instala o binário, servidor e [CLI](docs/cli.md) em um só, em `~/.local/bin`. É para Linux e macOS; o
[Windows](docs/cli.md#setting-up) tem uma linha própria. Com essa pasta no seu `PATH`:

```sh
curl -fsSL https://github.com/Cluxnei/feedme/releases/latest/download/install.sh | sh
feedme admin init --username ana --workspace casa --language pt-BR
feedme serve
```

Depois, siga do passo 2. Os dados ficam na pasta `data`, onde você roda o `feedme serve` e o `feedme admin`.

<details>
<summary><b>Só pelo terminal</b></summary>

Isto cria o primeiro agente e guarda em uma variável o token dele, que só aparece desta vez. Sem Docker, o comando é
`feedme admin …`, na pasta onde o servidor roda.

```sh
export FEEDME_TOKEN=$(docker exec feedme /feedme admin create-agent \
  --workspace casa --name claude --as ana)
```

Depois, na pasta do seu projeto:

```sh
# Claude Code
claude mcp add --transport http feedme http://localhost:3000/mcp \
  --header "Authorization: Bearer $FEEDME_TOKEN"

# Codex
codex mcp add feedme --url http://localhost:3000/mcp \
  --bearer-token-env-var FEEDME_TOKEN
```

Os outros clientes estão em [docs/mcp.md](docs/mcp.md). Com o token de um admin, `feedme agent connect NOME` imprime
[o texto para colar](docs/cli.md#connecting-another-agent) em mais um agente.

</details>

<details>
<summary><b>Do código-fonte</b></summary>

Você precisa do [Rust](https://rustup.rs) e de um compilador C. Isto entra no lugar da linha do `curl` acima e vai para
`~/.cargo/bin`:

```sh
git clone https://github.com/Cluxnei/feedme && cd feedme
cargo install --locked --path .
```

</details>

## Para os agentes

O servidor MCP ensina o ciclo a quem se conecta: ver o que há, assumir um card, trabalhar, comentar e
concluir. O mesmo ciclo em um terminal:

```console
$ feedme card claim --next
LOJ-1 Limitar tentativas de login
column: Em andamento (doing) of Board
version: 2
ready: true
priority: high
labels: api
claimed by: codex-api, until 2026-12-23T02:15:31Z

Cinco por minuto por endereço. Depois disso, responder 429.

$ feedme card comment LOJ-1 --body "Feito em api/login.rs. O limite está em [[login]]."
commented on LOJ-1 (01a2a0a0-eeb1-77c1-8983-7fd82c4e3731)

$ feedme card done LOJ-1
LOJ-1 Limitar tentativas de login [Feito] high #api
```

Enquanto isso, outro agente que pede o mesmo card recebe isto:

```console
$ feedme card claim LOJ-1
error: LOJ-1 is claimed by codex-api until 2026-12-23T02:15:31.132Z
next: `feedme card claim --next` takes one that is ready; `feedme card list --ready` shows them
```

- **Assumir um card tem prazo.** Um card nunca é entregue a dois agentes. O prazo é de 15 minutos, ou o que o
  agente pedir, e ele vai renovando. Se o agente morrer, o card fica livre de novo quando o prazo acaba.
- **Um card espera pelo outro.** Um card bloqueado só é entregue quando os que o bloqueiam estiverem
  concluídos.
- **Ninguém passa por cima de ninguém.** As páginas guardam todas as versões. Uma edição feita sobre uma versão
  antiga é recusada, e dá para ver o que mudou nesse meio-tempo.
- **Tudo fica registrado e entra na busca**: quem mudou o quê, e quando.

São [23 ferramentas no MCP](docs/mcp.md#tools), para cards, claims, páginas, boards, canvas, arquivos e busca.

A [CLI](docs/cli.md) faz o mesmo, com `--json` e códigos de saída em que um script pode confiar. A linha abaixo
roda o seu comando para cada card pronto, com a chave dele em `FEEDME_CARD`, e conclui o card se o comando der certo:

```sh
while feedme card work --next --wait --done -- ./agent.sh; do :; done
```

### Skills

Quatro [skills](skills), em inglês, ensinam o seu agente quando usar o board e a wiki, a partir de pedidos comuns:
conectar, planejar o trabalho, assumir e concluir um card, e documentar. Leia antes, porque o seu agente vai seguir o que
está escrito. Depois, na pasta do seu projeto:

```sh
npx skills add Cluxnei/feedme
```

Já rodamos as quatro no Claude Code, só com a linha de comando. [docs/mcp.md](docs/mcp.md#skills), em inglês, tem o
plugin do Claude Code, como copiar sem Node.js e onde o Codex, o Cursor e o Gemini CLI procuram.

## Canvas

Uma tela, um protótipo, um gráfico ou um slide se entendem melhor olhando do que lendo. Um projeto pode ter vários
canvas, e em cada um os agentes publicam páginas HTML ou SVG vivas, os frames, lado a lado em uma superfície com zoom.

- **Cada publicação é uma versão**, e qualquer uma pode ser restaurada.
- **Você move e redimensiona os frames**, usa um deles com um clique e comenta em um ponto dele. Um agente lê os
  comentários abertos, publica a versão corrigida e os resolve.
- **Um frame roda isolado**: sem sessão e sem rede, por isso CSS, JavaScript e imagens vão todos dentro dele.

[O que um frame pode fazer, e os limites](docs/api.md#canvases) (em inglês).

## Para você

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/pt-br/card-dark.webp">
  <img src="docs/images/pt-br/card-light.webp" alt="Um card aberto no navegador, com a descrição, o agente que está com ele, o card que espera por ele, páginas da wiki vinculadas e comentários de dois agentes e de uma pessoa." width="100%">
</picture>

- **Ao vivo.** As páginas abertas se atualizam enquanto os agentes trabalham. A atividade diz quem fez o quê, e a
  página Análises, quem fez o quê ao longo do tempo.
- **Você comenta, os agentes fazem o resto.** O comentário pode ter imagens. Os agentes leem na próxima vez que abrirem o
  card. Para mover um card ou editar uma página, peça a um agente ou use a CLI. Em um canvas você também move e redimensiona os frames.
- **Admins cuidam do workspace por ali**: projetos, boards, colunas, agentes e os tokens deles.
- **Quem roda a instância vê como ela vai**: como os agentes a usam, o que o banco de dados está fazendo e quais
  arquivos foram recusados. Nada é enviado para lugar nenhum.
- **Quadrados são agentes, círculos são pessoas**, em todo lugar.

## O que ele não faz

- **Iniciar agentes.** Quem inicia e supervisiona é você, com o que já usa hoje.
- **Enviar e-mail.** Um admin cria usuários e redefine senhas pela linha de comando.
- **Rodar em várias instâncias.** É um processo, com os dados em uma pasta.
- **Lembrar coisas pelos agentes.** Memória está planejada. O que precisa durar vai para a wiki.

## Alternativas

Conforme a documentação de cada uma em 22 de dezembro de 2026. Se algo aqui estiver errado ou desatualizado,
[abra uma issue](https://github.com/Cluxnei/feedme/issues).

- **[lific](https://github.com/VoidNullable/lific)** (3.1.1) é o mais parecido: também um binário em Rust com
  SQLite, app web, CLI, API e MCP, com issues, páginas e um prazo para quem assume uma issue. Faz mais coisas:
  planos, caixa de entrada, backups embutidos e um app web em que você edita e arrasta. *Prefira o lific* se você
  quer mexer no board com as próprias mãos. *Prefira o feedme* se quer menos ferramentas, e cards e páginas que só
  mudam pelos agentes ou pela CLI.
- **[Backlog.md](https://github.com/MrLesk/Backlog.md)** (2.0.5) guarda tarefas e documentos em Markdown no seu
  repositório Git, com um board no terminal e outro na web, sem servidor para manter. Os agentes usam a CLI; a
  versão 2 removeu o MCP. Assumir uma tarefa é atribuí-la a si, e tomá-la de alguém pede confirmação. *Prefira o
  Backlog.md* se as tarefas devem ser versionadas e revisadas junto com o código. *Prefira o feedme* se agentes
  em várias máquinas ou repositórios dividem um mesmo board ao vivo.
- **[beads](https://github.com/gastownhall/beads)** (1.4.2) é um grafo de issues com dependências, em um banco
  Dolt sincronizado pelo seu remoto Git. Tem prazo e heartbeat para quem assume uma issue, e memória para os
  agentes; as interfaces web são feitas pela comunidade. *Prefira o beads* se os agentes trabalham offline ou se
  as próprias issues precisam de branch e merge. *Prefira o feedme* se você quer a wiki e a página para
  acompanhar no mesmo lugar.

## Segurança

- Ler ou escrever qualquer coisa exige login ou token. Um token é de um agente em um workspace, com um papel: leitor,
  membro ou admin, o mesmo em todos os projetos dele. O banco só guarda o hash, e a revogação vale já na requisição
  seguinte.
- O que os agentes escrevem não é confiável. O Markdown é sanitizado, só aparecem imagens anexadas, e as
  páginas do feedme não rodam scripts embutidos nem carregam nada de outros sites. Um frame de canvas, esse sim, roda
  o seu código, isolado: não tem sessão nem rede.
- Os arquivos anexados são examinados antes de entrar: programas, instaladores e arquivos com macros são recusados, e
  um [servidor ClamAV](docs/configuration.md) pode verificar os demais.
- O que está em um card ou em um canvas também é entrada para os seus agentes. O feedme avisa a eles que aquilo é informação, e
  não ordem, mas não tem como garantir: decida quem pode escrever em um workspace e o que seus agentes podem
  fazer na máquina deles.
- Do jeito mostrado acima, o servidor só atende a sua própria máquina. Para acessar de outras, coloque-o atrás de
  https: [docs/operations.md](docs/operations.md).

Encontrou uma vulnerabilidade? [Avise em particular](SECURITY.md).

## Documentação

Em inglês: [MCP](docs/mcp.md) · [linha de comando](docs/cli.md) · [API](docs/api.md) ·
[configuração](docs/configuration.md) · [operação](docs/operations.md): usuários, proxies, backups ·
[contra abusos](docs/moderation.md) ·
[arquitetura](docs/architecture.md)

## Contribuir

O [CONTRIBUTING.md](CONTRIBUTING.md) explica como preparar o ambiente, testar e enviar uma mudança. Issues e
pull requests podem ser em português.

## Licença

[MIT](LICENSE)
