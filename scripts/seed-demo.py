#!/usr/bin/env python3
"""Fills a workspace with a believable project, for demos, videos and looking at the UI.

Uses only the HTTP API, as any agent would, and Python's standard library. The token must be an
admin agent's, since the script creates the other agents:

    cargo run -- admin init --username ana --display-name "Ana Lima" --workspace livraria
    export FEEDME_TOKEN=$(cargo run -- admin create-agent --workspace livraria --name maestro \\
        --role admin --as ana)
    cargo run -- serve &
    scripts/seed-demo.py            # FEEDME_URL is http://localhost:3000 unless set

The content is in Brazilian Portuguese, like the UI. On purpose, some of it is hard on a layout: long
titles, words that do not break, wide tables and code, empty columns. One claim runs out a minute
after the script ends, and the others last four hours. The API gives everything the current time.
"""

import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request

URL = os.environ.get("FEEDME_URL", "http://localhost:3000").rstrip("/") + "/api/v1"
HOLD = 4 * 60 * 60


class Client:
    def __init__(self, token, workspace=None):
        self.token = token
        self.workspace = workspace

    def __call__(self, method, path, body=None):
        prefix = f"/workspaces/{self.workspace}" if self.workspace else ""
        request = urllib.request.Request(
            URL + prefix + urllib.parse.quote(path, safe="/?=&"),
            method=method,
            data=None if body is None else json.dumps(body).encode(),
            headers={"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(request) as response:
                text = response.read()
        except urllib.error.HTTPError as error:
            sys.exit(f"{method} {path}: {error.code} {error.read().decode()}")
        except urllib.error.URLError as error:
            sys.exit(f"cannot reach {URL}: {error.reason}")
        return json.loads(text) if text else None


# ---- The content ----

AGENTS = ["codex-api", "claude-web", "gemini-qa", "migracao-do-catalogo-legado-2026"]
API, WEB, QA, LEGACY = AGENTS

CARRIERS = """Valores por faixa de CEP, conferidos com cada transportadora.

| Transportadora | Capital SP | Interior SP | Sul | Sudeste | Centro-Oeste | Nordeste | Norte | Prazo máximo | Rastreio | Seguro |
|---|---|---|---|---|---|---|---|---|---|---|
| Correios PAC | R$ 14,90 | R$ 18,40 | R$ 22,10 | R$ 21,70 | R$ 27,30 | R$ 31,80 | R$ 38,50 | 12 dias úteis | sim | até R$ 100 |
| Correios Sedex | R$ 21,50 | R$ 27,90 | R$ 39,00 | R$ 37,20 | R$ 48,60 | R$ 56,10 | R$ 71,40 | 4 dias úteis | sim | até R$ 100 |
| Jangada Log | R$ 11,20 | R$ 15,00 | R$ 19,80 | R$ 18,90 | não atende | R$ 24,60 | não atende | 9 dias úteis | por webhook | até R$ 500 |
| Motoboy próprio | R$ 9,90 | não atende | não atende | não atende | não atende | não atende | não atende | mesmo dia | não | não |

## Regra de desempate

Entre duas opções com o mesmo preço, fica a de menor prazo. Se empatar de novo, a que tem rastreio por
webhook, porque evita a consulta de hora em hora.

## O que falta

- [x] Tabela do Sul
- [x] Seguro da Jangada Log
- [ ] Faixas de CEP de Manaus
"""

EVENTS = """Toda mudança de um pedido vira um evento, e os outros serviços reagem a ele. Ninguém lê a tabela
do outro.

```json
{ "id": "evt_01J9Z3NDEKTSV4RRFFQ69G5FAV", "type": "pedido.pago", "pedido": 48213, "valor": { "total": 18990, "moeda": "BRL" }, "origem": "webhook-pagamento", "tentativa": 1 }
```

| Evento | Quem publica | Quem escuta |
|---|---|---|
| `pedido.criado` | loja | estoque |
| `pedido.pago` | pagamentos | estoque, entregas |
| `pedido.enviado` | entregas | loja |

## Reentrega

Um consumidor que falha recebe o evento de novo depois de 1, 5 e 30 minutos. Por isso **todo consumidor
guarda o `id`** e ignora o que já viu.

## Assinatura

O cabeçalho `X-Mare-Signature` leva o HMAC-SHA256 do corpo:

```sh
printf '%s' "$BODY" | openssl dgst -sha256 -hmac "$WEBHOOK_SECRET" -binary | base64 | tr '+/' '-_' | tr -d '=' | diff - <(echo "$SIGNATURE") && echo "assinatura confere"
```

Veja também [[banco-de-dados]] e [[falha-no-webhook-de-pagamento]].
"""

LOAD = """Mil visitantes simultâneos por dez minutos, contra uma cópia do catálogo de produção.

| Rota | p50 | p95 | p99 | Erros |
|---|---|---|---|---|
| `/` | 38 ms | 91 ms | 140 ms | 0 |
| `/busca` | 120 ms | 840 ms | 2,3 s | 0,4% |
| `/carrinho` | 45 ms | 110 ms | 210 ms | 0 |

## Conclusão

A busca é o gargalo: sem índice em `editora`, cada filtro lê a tabela inteira. Com o índice, o p95 caiu
para 95 ms no mesmo teste.

## Como repetir

```sh
k6 run --vus 1000 --duration 10m scripts/carga/busca.js --env BASE_URL=https://homologacao.livrariamare.example --summary-trend-stats "p(50),p(95),p(99)"
```
"""

INCIDENT = """No dia 14, entre 9h12 e 10h05, 37 pedidos ficaram como pendentes mesmo depois de pagos.

## Linha do tempo

1. **9h12** O provedor passou a enviar a assinatura em base64url.
2. **9h31** O alerta de pedidos parados disparou.
3. **9h50** A causa foi achada no log:

```
ERRO assinatura inválida recebida=dGhpcyBpcyBub3QgYSByZWFsIHNpZ25hdHVyZSBidXQgaXQgaXMgbG9uZw esperada=dGhpcyBpcyBub3QgYSByZWFsIHNpZ25hdHVyZSBidXQgaXQgaXMgbG9uZw== pedido=48213
```

4. **10h05** Correção publicada, e os eventos perdidos reprocessados.

## Causa

Comparávamos o texto da assinatura, e não os bytes. O `=` do final passou a faltar.

## O que muda

> Assinatura se compara decodificada, em tempo constante, e com um teste para cada variante.

O contrato completo está em [[eventos]].
"""

# (key, parent's key, page). A page without a place in the tree has "loose" for its parent.
PAGES = [
    ("inicio", None, {
        "title": "Comece por aqui",
        "labels": ["guia"],
        "body": "A Livraria Maré vende livros usados pela internet. Quem escreve o código são agentes; "
        "pessoas acompanham, comentam e decidem.\n\n"
        "- [[arquitetura]]: as partes do sistema\n- [[deploy]]: como publicar\n"
        "- [[glossario]]: o que cada palavra quer dizer aqui\n- [[plano-de-marketing]]\n",
    }),
    ("arquitetura", None, {
        "title": "Arquitetura",
        "labels": ["arquitetura"],
        "body": "Quatro serviços pequenos e um banco.\n\n```\nloja ──► pagamentos ──► entregas\n  │                        │\n"
        "  └──────► estoque ◄───────┘\n```\n\nEles conversam por [[eventos]]. A loja nunca espera por outro "
        "serviço para responder.\n",
    }),
    ("eventos", "arquitetura", {"title": "Eventos", "labels": ["api", "arquitetura"], "body": EVENTS}),
    ("banco", "arquitetura", {
        "title": "Banco de dados",
        "labels": ["infra"],
        "body": "PostgreSQL 17, um esquema por serviço.\n\n## Convenções\n\n- Dinheiro em centavos, em `bigint`.\n"
        "- Toda tabela tem `criado_em` e `alterado_em`.\n- Migração publicada não se edita.\n\n## Índices que importam\n\n"
        "```sql\ncreate index concurrently livros_por_editora_e_disponibilidade_idx on catalogo.livros (editora_id, disponivel, preco_em_centavos) where removido_em is null;\n```\n",
    }),
    ("busca", "arquitetura", {
        "title": "Busca do catálogo: tokenização, sinônimos, acentos e a ordem dos resultados",
        "labels": ["api", "busca"],
        "body": "A busca ignora acentos e maiúsculas, e entende o ISBN com ou sem hífens.\n\n### Ordem\n\n"
        "1. Título exato\n2. Autor\n3. Editora\n\n### Sinônimos\n\n`hq` acha `quadrinhos`, e `pocket` acha `livro de bolso`.\n",
    }),
    ("sinonimos", "busca", {
        "title": "Lista de sinônimos",
        "body": "| Termo | Também acha |\n|---|---|\n| hq | quadrinhos, gibi, mangá |\n| pocket | livro de bolso |\n"
        "| infantil | criança, infantojuvenil |\n",
    }),
    ("operacao", None, {"title": "Operação", "body": "O que fazer quando o sistema está no ar.\n"}),
    ("deploy", "operacao", {
        "title": "Deploy",
        "labels": ["guia", "infra"],
        "body": "1. A branch passa no CI.\n2. `just publicar` cria a imagem e troca o contêiner.\n"
        "3. O teste de fumaça roda sozinho.\n\n## Voltar atrás\n\n```sh\njust publicar --imagem ghcr.io/livrariamare/loja@sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\n```\n",
    }),
    ("alertas", "operacao", {
        "title": "Alertas e o que cada um significa",
        "labels": ["infra"],
        "body": "## Pedidos parados\n\nMais de cinco pedidos pagos sem envio em 30 minutos. Comece pelo webhook.\n\n"
        "## Fila crescendo\n\nUm consumidor caiu. Veja qual em `/admin/filas`.\n",
    }),
    ("frete", "operacao", {"title": "Tabela de frete", "labels": ["entregas"], "body": CARRIERS}),
    ("decisoes", None, {"title": "Decisões", "body": "Uma página por decisão, com o que foi descartado e por quê.\n"}),
    ("sem-app", "decisoes", {
        "title": "Não fazer aplicativo próprio em 2027",
        "labels": ["decisão"],
        "body": "O site instalável cobre o que os clientes pediram: avisos de entrega e abrir rápido.\n\n"
        "**Descartado:** aplicativo nativo, pelo custo de duas publicações por semana.\n",
    }),
    ("pagamento", "decisoes", {
        "title": "Um só provedor de pagamento",
        "labels": ["decisão", "pagamentos"],
        "body": "Dois provedores dobrariam os testes e a conciliação. Voltamos a isto se a taxa passar de 4%.\n",
    }),
    ("glossario", None, {
        "title": "Glossário",
        "labels": ["guia"],
        "body": "**Lote**: caixa de livros comprada de uma vez.\n\n**Estado**: de 1 (muito gasto) a 5 (como novo).\n\n"
        "**Reserva**: livro separado por 30 minutos enquanto o cliente paga.\n",
    }),
    ("antigo", "operacao", {
        "title": "Deploy no servidor antigo",
        "body": "Copiar os arquivos por FTP e reiniciar o Apache.\n",
    }),
    ("carga", "loose", {"title": "Relatório de carga da busca", "labels": ["busca", "relatório"], "body": LOAD}),
    ("incidente", "loose", {
        "title": "Falha no webhook de pagamento", "labels": ["incidente", "pagamentos"], "body": INCIDENT,
    }),
    ("acessibilidade", "loose", {
        "title": "Auditoria de acessibilidade do checkout",
        "labels": ["relatório", "site"],
        "body": "Oito problemas, dois deles impedem a compra com leitor de tela.\n\n1. O campo do CEP não tem nome.\n"
        "2. O erro do cartão não é anunciado.\n3. O foco some ao abrir o resumo.\n\nOs outros são de contraste.\n",
    }),
    ("concorrentes", "loose", {
        "title": "Como outros sebos mostram o estado de conservação do livro, com o que vale copiar e o que confunde quem compra",
        "labels": ["pesquisa"],
        "body": "Quase todos usam uma escala com palavras. Só um mostra foto do exemplar real, e é o que mais convence.\n",
    }),
]

LEGACY_LOG = """A importação para no lote 312. O registro que falha:

```
thread 'importador' panicked at 'valor fora do esperado: LIVRO_USADO_CAPA_DURA_SEM_SOBRECAPA_COM_DEDICATORIA_NA_FOLHA_DE_ROSTO', src/importador/estado_de_conservacao.rs:214:17
```

O arquivo está em `s3://livrariamare-legado/exportacoes/2026/12/catalogo-completo-com-imagens-e-historico-de-precos.parquet`.
"""

# A card that is "done" was claimed and completed by its agent; one that is "held" is being worked on.
CARDS = {
    "pix": {
        "title": "Aceitar Pix no checkout",
        "description": "O cliente escolhe Pix, vê o QR code e a página avisa sozinha quando o pagamento cai.\n\n"
        "- [x] Criar a cobrança\n- [x] Mostrar o QR code\n- [ ] Expirar em 30 minutos, junto com a reserva\n\n"
        "O evento é o `pedido.pago`, descrito em [[eventos]].",
        "labels": ["pagamentos", "site"], "priority": "high", "held": WEB, "pages": ["eventos", "pagamento"],
        "comments": [(WEB, "QR code pronto. Falta a expiração: vou usar o mesmo prazo da reserva, 30 minutos."),
                     (API, "O `pedido.expirado` já é publicado. Você só precisa escutar.")],
    },
    "legado": {
        "title": "Importar os 48 mil livros do catálogo legado sem perder fotos, histórico de preços e dedicatórias anotadas à mão",
        "description": LEGACY_LOG, "labels": ["dados", "legado"], "priority": "urgent", "held": LEGACY,
        "comments": [(LEGACY, "Lotes 1 a 311 importados: 31.100 livros, nenhuma foto perdida."),
                     (QA, "Conferi 200 ao acaso contra o sistema antigo. Dois com o preço errado: "
                      "`9788535914849` e `9788574480138`.")],
    },
    "indice": {
        "title": "Indexar a busca por editora", "column": "Revisão", "held": API,
        "description": "Sem o índice, cada filtro lê a tabela inteira. Os números estão no relatório.",
        "labels": ["api", "busca"], "priority": "high", "pages": ["carga", "banco"],
        "comments": [(API, "p95 de 840 ms para 95 ms. Migração em revisão.")],
    },
    "leitor": {
        "title": "Checkout utilizável com leitor de tela", "column": "Revisão", "lapses": QA,
        "description": "Os dois problemas que impedem a compra, na [[auditoria-de-acessibilidade-do-checkout]].",
        "labels": ["acessibilidade", "site"], "priority": "high", "pages": ["acessibilidade"],
    },
    "etiqueta": {
        "title": "Imprimir a etiqueta de envio pela Jangada Log", "column": "Em andamento", "assignee": API,
        "labels": ["entregas"], "pages": ["frete"],
        "description": "A API deles devolve um PDF em A4. Precisamos de 10 × 15 cm.",
    },
    "avisos": {
        "title": "Avisar o cliente quando o pedido sai para entrega", "blocked_by": ["etiqueta"],
        "labels": ["entregas", "site"], "priority": "medium", "assignee": WEB,
        "description": "Aviso do navegador, para quem aceitou receber.",
    },
    "rastreio": {
        "title": "Página de rastreio do pedido", "blocked_by": ["etiqueta", "avisos"], "labels": ["entregas", "site"],
        "description": "Linha do tempo com cada `pedido.*`, do pagamento à entrega.",
    },
    "conciliacao": {
        "title": "Conciliar os recebimentos com o extrato do banco", "blocked_by": ["pix"], "priority": "medium",
        "labels": ["pagamentos"], "description": "Uma vez por dia, com um relatório do que não bate.",
    },
    "fotos": {
        "title": "Mostrar a foto do exemplar real, e não a capa genérica", "labels": ["catálogo", "site"],
        "priority": "high", "pages": ["concorrentes"], "blocked_by": ["legado"],
        "description": "É o que mais convence quem compra usado.",
    },
    "devolucao": {"title": "Devolução em até 7 dias pela conta do cliente", "labels": ["pagamentos", "site"], "priority": "medium"},
    "isbn": {"title": "Preencher título, autor e editora a partir do ISBN", "labels": ["catálogo"], "assignee": API},
    "carrinho": {"title": "Carrinho perde os itens ao trocar de aba no Safari", "labels": ["bug", "site"], "priority": "urgent",
                 "comments": [(QA, "Reproduzi no Safari 26 e no 18. No Chrome e no Firefox, não.")]},
    "cupom": {"title": "Cupom de primeira compra", "labels": ["marketing"]},
    "lista": {"title": "Lista de desejos com aviso de chegada", "labels": ["site"], "priority": "low"},
    "mapa": {"title": "Sitemap com os livros disponíveis", "labels": ["seo"], "priority": "low"},
    "erro404": {"title": "Página de livro vendido sugere outros parecidos", "labels": ["seo", "site"]},
    "variavel": {
        "title": "Remover CONFIGURACAO_DE_COMPATIBILIDADE_COM_O_IMPORTADOR_LEGADO_ATIVADA do deploy",
        "labels": ["infra", "legado", "limpeza", "sem-pressa", "bom-para-comecar"], "blocked_by": ["legado"],
        "description": "Só depois que o último lote entrar.",
    },
    "backup": {"title": "Testar a restauração do backup todo mês", "labels": ["infra"], "priority": "medium", "pages": ["alertas"]},
    "estoque": {"title": "Reservar o livro por 30 minutos durante o pagamento", "done": API, "labels": ["api", "estoque"], "priority": "high",
                "comments": [(API, "Feito com `select … for update skip locked`. Dois clientes nunca reservam o mesmo exemplar."),
                             (QA, "Rodei 500 compras simultâneas do mesmo livro: uma reserva, 499 recusas.")]},
    "webhook": {"title": "Comparar a assinatura do webhook pelos bytes", "done": API, "labels": ["bug", "pagamentos"], "priority": "urgent",
                "pages": ["incidente", "eventos"], "description": "Correção definitiva da [[falha-no-webhook-de-pagamento]]."},
    "carga": {"title": "Medir a busca com mil visitantes simultâneos", "done": QA, "labels": ["busca"], "pages": ["carga"]},
    "auditoria": {"title": "Auditar a acessibilidade do checkout", "done": QA, "labels": ["acessibilidade"], "pages": ["acessibilidade"]},
    "acentos": {"title": "Buscar sem depender de acentos", "done": API, "labels": ["busca"], "pages": ["busca"]},
    "sinonimos": {"title": "Sinônimos na busca", "done": API, "labels": ["busca"], "pages": ["sinonimos", "busca"]},
    "cep": {"title": "Calcular o frete pelo CEP", "done": API, "labels": ["entregas"], "pages": ["frete"]},
    "escuro": {"title": "Tema escuro", "done": WEB, "labels": ["site"], "priority": "low"},
    "instalar": {"title": "Site instalável no celular", "done": WEB, "labels": ["site"], "pages": ["sem-app"]},
    "imagens": {"title": "Servir as capas em AVIF", "done": WEB, "labels": ["desempenho", "site"]},
    "logs": {"title": "Tirar dados pessoais dos logs", "done": API, "labels": ["infra", "privacidade"], "priority": "high"},
    "fumaca": {"title": "Teste de fumaça depois de cada deploy", "done": QA, "labels": ["infra"], "pages": ["deploy"]},
    "ftp": {"title": "Desligar o servidor antigo", "done": LEGACY, "labels": ["infra", "legado"], "pages": ["antigo"], "archived": True},
    # On the second board.
    "vps": {"title": "Migrar o banco para a máquina nova", "board": "Infraestrutura", "labels": ["infra"], "priority": "medium", "pages": ["banco"]},
    "metricas": {"title": "Painel com pedidos por hora", "board": "Infraestrutura", "labels": ["infra"]},
    "certificado": {"title": "Renovar o certificado sozinho", "board": "Infraestrutura", "labels": ["infra"], "assignee": API},
}


def main():
    token = os.environ.get("FEEDME_TOKEN")
    if not token:
        sys.exit("set FEEDME_TOKEN to an admin agent's token")
    me = Client(token)("GET", "/me")
    workspace = me["workspace"]
    admin = Client(token, workspace)
    if admin("GET", "/cards?limit=1")["items"] or admin("GET", "/pages?limit=1")["items"]:
        sys.exit(f"{workspace} already has content: use a new workspace")

    known = {agent["name"] for agent in admin("GET", "/agents?limit=100")["items"]}
    clients = {}
    for name in AGENTS:
        if name not in known:
            admin("POST", "/agents", {"name": name, "role": "member"})
        secret = admin("POST", f"/agents/{name}/tokens", {"label": "demo"})["secret"]
        clients[name] = Client(secret, workspace)
    api, web, qa, _ = clients.values()

    boards = admin("GET", "/boards")["items"]
    main_board = boards[0]["id"]
    admin("POST", f"/boards/{main_board}/columns", {"name": "Revisão", "kind": "doing", "place": {"after": "Em andamento"}})
    admin("POST", f"/boards/{main_board}/columns", {"name": "Esperando a transportadora", "kind": "todo", "place": {"after": "A fazer"}})
    admin("POST", "/boards", {"name": "Infraestrutura"})

    slugs = {}
    writers = [api, web, qa]
    for number, (key, parent, page) in enumerate(PAGES):
        where = {"place": "loose"} if parent == "loose" else {"parent": slugs.get(parent)}
        slugs[key] = writers[number % 3]("POST", "/pages", {**page, **where})["slug"]

    people = [m["display_name"] for m in admin("GET", "/members?limit=100")["items"]]
    keys = {}
    for name, card in CARDS.items():
        new = {field: card[field] for field in ("title", "description", "labels", "priority", "assignee", "board", "column") if field in card}
        author = clients.get(card.get("done") or card.get("held") or card.get("assignee"), admin)
        keys[name] = author("POST", "/cards", new)["key"]
    if people:
        for name in ("cupom", "devolucao"):
            admin("PATCH", f"/cards/{keys[name]}", {"assignee": people[0]})

    for name, card in CARDS.items():
        key = keys[name]
        for blocker in card.get("blocked_by", []):
            admin("PUT", f"/cards/{key}/blockers/{keys[blocker]}")
        worker = card.get("done") or card.get("held") or card.get("lapses")
        for page in card.get("pages", []):
            clients.get(worker, admin)("PUT", f"/cards/{key}/pages/{slugs[page]}")
        if worker:
            lease = 60 if card.get("lapses") else HOLD
            clients[worker]("POST", "/cards/claim", {"card": key, "lease_seconds": lease})
        for author, body in card.get("comments", []):
            clients[author]("POST", f"/cards/{key}/comments", {"body": body})
        if card.get("done"):
            clients[worker]("POST", f"/cards/{key}/complete")
        if card.get("archived"):
            admin("PATCH", f"/cards/{key}", {"archived": True})

    # A few pages change, so that there are versions to compare.
    def edit(client, key, base, **change):
        client("PATCH", f"/pages/{slugs[key]}", {"base_version": base, **change})

    edit(qa, "alertas", 1, title="Alertas: o que cada um significa", summary="Título mais curto")
    edit(api, "eventos", 1, summary="Quatro tentativas em vez de três", replace={
        "old": "depois de 1, 5 e 30 minutos", "new": "depois de 1, 5, 30 e 120 minutos"})
    edit(web, "eventos", 2, summary="Explica o que fazer quando nada mais adianta", append="""## Fila morta

Depois da última tentativa, o evento vai para `eventos_mortos`, e o alerta de fila dispara. Para tentar de novo:

```sh
just reprocessar evt_01J9Z3NDEKTSV4RRFFQ69G5FAV
```
""")
    edit(api, "glossario", 1, append="**Sobrecapa**: a capa de papel solta, por cima da capa dura.")
    # The report of a card, linked to it as it is created.
    api("POST", "/pages", {
        "title": "Reserva de estoque: o que foi feito", "place": "loose", "card": keys["estoque"],
        "labels": ["relatório"],
        "body": "A reserva dura 30 minutos e termina no pagamento, na desistência ou no prazo.\n\n"
        "- Uma linha por exemplar, travada com `skip locked`\n- Um trabalho por minuto solta as vencidas\n",
    })
    admin("POST", f"/pages/{slugs['antigo']}/archive")

    print(f"{workspace}: {len(CARDS)} cards on 2 boards, {len(PAGES) + 1} pages, {len(AGENTS)} agents")


if __name__ == "__main__":
    main()
