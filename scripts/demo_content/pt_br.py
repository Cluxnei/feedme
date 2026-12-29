"""The demo's texts in Brazilian Portuguese. scripts/seed-demo.py has what they hang on."""

AGENTS = {
    "api": "codex-api",
    "web": "claude-web",
    "qa": "gemini-qa",
    "legacy": "migracao-do-catalogo-legado-2026",
}

REVIEW = "Revisão"
WAITING = "Esperando a transportadora"
SECOND_BOARD = "Infraestrutura"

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

PAGES = {
    "inicio": {
        "title": "Comece por aqui",
        "labels": ["guia"],
        "body": "A Livraria Maré vende livros usados pela internet. Quem escreve o código são agentes; "
        "pessoas acompanham, comentam e decidem.\n\n"
        "- [[arquitetura]]: as partes do sistema\n- [[deploy]]: como publicar\n"
        "- [[glossario]]: o que cada palavra quer dizer aqui\n- [[plano-de-marketing]]\n",
    },
    "arquitetura": {
        "title": "Arquitetura",
        "labels": ["arquitetura"],
        "body": "Quatro serviços pequenos e um banco.\n\n```\nloja ──► pagamentos ──► entregas\n  │                        │\n"
        "  └──────► estoque ◄───────┘\n```\n\nEles conversam por [[eventos]]. A loja nunca espera por outro "
        "serviço para responder.\n",
    },
    "eventos": {"title": "Eventos", "labels": ["api", "arquitetura"], "body": EVENTS},
    "banco": {
        "title": "Banco de dados",
        "labels": ["infra"],
        "body": "PostgreSQL 17, um esquema por serviço.\n\n## Convenções\n\n- Dinheiro em centavos, em `bigint`.\n"
        "- Toda tabela tem `criado_em` e `alterado_em`.\n- Migração publicada não se edita.\n\n## Índices que importam\n\n"
        "```sql\ncreate index concurrently livros_por_editora_e_disponibilidade_idx on catalogo.livros (editora_id, disponivel, preco_em_centavos) where removido_em is null;\n```\n",
    },
    "busca": {
        "title": "Busca do catálogo: tokenização, sinônimos, acentos e a ordem dos resultados",
        "labels": ["api", "busca"],
        "body": "A busca ignora acentos e maiúsculas, e entende o ISBN com ou sem hífens.\n\n### Ordem\n\n"
        "1. Título exato\n2. Autor\n3. Editora\n\n### Sinônimos\n\n`hq` acha `quadrinhos`, e `pocket` acha `livro de bolso`.\n",
    },
    "sinonimos": {
        "title": "Lista de sinônimos",
        "body": "| Termo | Também acha |\n|---|---|\n| hq | quadrinhos, gibi, mangá |\n| pocket | livro de bolso |\n"
        "| infantil | criança, infantojuvenil |\n",
    },
    "operacao": {"title": "Operação", "body": "O que fazer quando o sistema está no ar.\n"},
    "deploy": {
        "title": "Deploy",
        "labels": ["guia", "infra"],
        "body": "1. A branch passa no CI.\n2. `just publicar` cria a imagem e troca o contêiner.\n"
        "3. O teste de fumaça roda sozinho.\n\n## Voltar atrás\n\n```sh\njust publicar --imagem ghcr.io/livrariamare/loja@sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\n```\n",
    },
    "alertas": {
        "title": "Alertas e o que cada um significa",
        "labels": ["infra"],
        "body": "## Pedidos parados\n\nMais de cinco pedidos pagos sem envio em 30 minutos. Comece pelo webhook.\n\n"
        "## Fila crescendo\n\nUm consumidor caiu. Veja qual em `/admin/filas`.\n",
    },
    "frete": {"title": "Tabela de frete", "labels": ["entregas"], "body": CARRIERS},
    "decisoes": {"title": "Decisões", "body": "Uma página por decisão, com o que foi descartado e por quê.\n"},
    "sem-app": {
        "title": "Não fazer aplicativo próprio em 2027",
        "labels": ["decisão"],
        "body": "O site instalável cobre o que os clientes pediram: avisos de entrega e abrir rápido.\n\n"
        "**Descartado:** aplicativo nativo, pelo custo de duas publicações por semana.\n",
    },
    "pagamento": {
        "title": "Um só provedor de pagamento",
        "labels": ["decisão", "pagamentos"],
        "body": "Dois provedores dobrariam os testes e a conciliação. Voltamos a isto se a taxa passar de 4%.\n",
    },
    "glossario": {
        "title": "Glossário",
        "labels": ["guia"],
        "body": "**Lote**: caixa de livros comprada de uma vez.\n\n**Estado**: de 1 (muito gasto) a 5 (como novo).\n\n"
        "**Reserva**: livro separado por 30 minutos enquanto o cliente paga.\n",
    },
    "antigo": {
        "title": "Deploy no servidor antigo",
        "body": "Copiar os arquivos por FTP e reiniciar o Apache.\n",
    },
    "carga": {"title": "Relatório de carga da busca", "labels": ["busca", "relatório"], "body": LOAD},
    "incidente": {
        "title": "Falha no webhook de pagamento", "labels": ["incidente", "pagamentos"], "body": INCIDENT,
    },
    "acessibilidade": {
        "title": "Auditoria de acessibilidade do checkout",
        "labels": ["relatório", "site"],
        "body": "Oito problemas, dois deles impedem a compra com leitor de tela.\n\n1. O campo do CEP não tem nome.\n"
        "2. O erro do cartão não é anunciado.\n3. O foco some ao abrir o resumo.\n\nOs outros são de contraste.\n",
    },
    "concorrentes": {
        "title": "Como outros sebos mostram o estado de conservação do livro, com o que vale copiar e o que confunde quem compra",
        "labels": ["pesquisa"],
        "body": "Quase todos usam uma escala com palavras. Só um mostra foto do exemplar real, e é o que mais convence.\n",
    },
}

LEGACY_LOG = """A importação para no lote 312. O registro que falha:

```
thread 'importador' panicked at 'valor fora do esperado: LIVRO_USADO_CAPA_DURA_SEM_SOBRECAPA_COM_DEDICATORIA_NA_FOLHA_DE_ROSTO', src/importador/estado_de_conservacao.rs:214:17
```

O arquivo está em `s3://livrariamare-legado/exportacoes/2026/12/catalogo-completo-com-imagens-e-historico-de-precos.parquet`.
"""

CARDS = {
    "pix": {
        "title": "Aceitar Pix no checkout",
        "description": "O cliente escolhe Pix, vê o QR code e a página avisa sozinha quando o pagamento cai.\n\n"
        "- [x] Criar a cobrança\n- [x] Mostrar o QR code\n- [ ] Expirar em 30 minutos, junto com a reserva\n\n"
        "O evento é o `pedido.pago`, descrito em [[eventos]].",
        "labels": ["pagamentos", "site"],
        "comments": [("web", "QR code pronto. Falta a expiração: vou usar o mesmo prazo da reserva, 30 minutos."),
                     ("api", "O `pedido.expirado` já é publicado. Você só precisa escutar.")],
    },
    "legado": {
        "title": "Importar os 48 mil livros do catálogo legado sem perder fotos, histórico de preços e dedicatórias anotadas à mão",
        "description": LEGACY_LOG, "labels": ["dados", "legado"],
        "comments": [("legacy", "Lotes 1 a 311 importados: 31.100 livros, nenhuma foto perdida."),
                     ("qa", "Conferi 200 ao acaso contra o sistema antigo. Dois com o preço errado: "
                      "`9788535914849` e `9788574480138`.")],
    },
    "indice": {
        "title": "Indexar a busca por editora",
        "description": "Sem o índice, cada filtro lê a tabela inteira. Os números estão no relatório.",
        "labels": ["api", "busca"],
        "comments": [("api", "p95 de 840 ms para 95 ms. Migração em revisão.")],
    },
    "leitor": {
        "title": "Checkout utilizável com leitor de tela",
        "description": "Os dois problemas que impedem a compra, na [[auditoria-de-acessibilidade-do-checkout]].",
        "labels": ["acessibilidade", "site"],
    },
    "etiqueta": {
        "title": "Imprimir a etiqueta de envio pela Jangada Log",
        "labels": ["entregas"],
        "description": "A API deles devolve um PDF em A4. Precisamos de 10 × 15 cm.",
    },
    "avisos": {
        "title": "Avisar o cliente quando o pedido sai para entrega",
        "labels": ["entregas", "site"],
        "description": "Aviso do navegador, para quem aceitou receber.",
    },
    "rastreio": {
        "title": "Página de rastreio do pedido", "labels": ["entregas", "site"],
        "description": "Linha do tempo com cada `pedido.*`, do pagamento à entrega.",
    },
    "conciliacao": {
        "title": "Conciliar os recebimentos com o extrato do banco",
        "labels": ["pagamentos"], "description": "Uma vez por dia, com um relatório do que não bate.",
    },
    "fotos": {
        "title": "Mostrar a foto do exemplar real, e não a capa genérica", "labels": ["catálogo", "site"],
        "description": "É o que mais convence quem compra usado.",
    },
    "devolucao": {"title": "Devolução em até 7 dias pela conta do cliente", "labels": ["pagamentos", "site"]},
    "isbn": {"title": "Preencher título, autor e editora a partir do ISBN", "labels": ["catálogo"]},
    "carrinho": {"title": "Carrinho perde os itens ao trocar de aba no Safari", "labels": ["bug", "site"],
                 "comments": [("qa", "Reproduzi no Safari 26 e no 18. No Chrome e no Firefox, não.")]},
    "cupom": {"title": "Cupom de primeira compra", "labels": ["marketing"]},
    "lista": {"title": "Lista de desejos com aviso de chegada", "labels": ["site"]},
    "mapa": {"title": "Sitemap com os livros disponíveis", "labels": ["seo"]},
    "erro404": {"title": "Página de livro vendido sugere outros parecidos", "labels": ["seo", "site"]},
    "variavel": {
        "title": "Remover CONFIGURACAO_DE_COMPATIBILIDADE_COM_O_IMPORTADOR_LEGADO_ATIVADA do deploy",
        "labels": ["infra", "legado", "limpeza", "sem-pressa", "bom-para-comecar"],
        "description": "Só depois que o último lote entrar.",
    },
    "backup": {"title": "Testar a restauração do backup todo mês", "labels": ["infra"]},
    "estoque": {"title": "Reservar o livro por 30 minutos durante o pagamento", "labels": ["api", "estoque"],
                "comments": [("api", "Feito com `select … for update skip locked`. Dois clientes nunca reservam o mesmo exemplar."),
                             ("qa", "Rodei 500 compras simultâneas do mesmo livro: uma reserva, 499 recusas.")]},
    "webhook": {"title": "Comparar a assinatura do webhook pelos bytes", "labels": ["bug", "pagamentos"],
                "description": "Correção definitiva da [[falha-no-webhook-de-pagamento]]."},
    "carga": {"title": "Medir a busca com mil visitantes simultâneos", "labels": ["busca"]},
    "auditoria": {"title": "Auditar a acessibilidade do checkout", "labels": ["acessibilidade"]},
    "acentos": {"title": "Buscar sem depender de acentos", "labels": ["busca"]},
    "sinonimos": {"title": "Sinônimos na busca", "labels": ["busca"]},
    "cep": {"title": "Calcular o frete pelo CEP", "labels": ["entregas"]},
    "escuro": {"title": "Tema escuro", "labels": ["site"]},
    "instalar": {"title": "Site instalável no celular", "labels": ["site"]},
    "imagens": {"title": "Servir as capas em AVIF", "labels": ["desempenho", "site"]},
    "logs": {"title": "Tirar dados pessoais dos logs", "labels": ["infra", "privacidade"]},
    "fumaca": {"title": "Teste de fumaça depois de cada deploy", "labels": ["infra"]},
    "ftp": {"title": "Desligar o servidor antigo", "labels": ["infra", "legado"]},
    "vps": {"title": "Migrar o banco para a máquina nova", "labels": ["infra"]},
    "metricas": {"title": "Painel com pedidos por hora", "labels": ["infra"]},
    "certificado": {"title": "Renovar o certificado sozinho", "labels": ["infra"]},
}

# What changes in a few pages, so that there are versions to compare.
EDITS = {
    "shorter_title": {"title": "Alertas: o que cada um significa", "summary": "Título mais curto"},
    "retries": {
        "summary": "Quatro tentativas em vez de três",
        "replace": {"old": "depois de 1, 5 e 30 minutos", "new": "depois de 1, 5, 30 e 120 minutos"},
    },
    "dead_queue": {
        "summary": "Explica o que fazer quando nada mais adianta",
        "append": """## Fila morta

Depois da última tentativa, o evento vai para `eventos_mortos`, e o alerta de fila dispara. Para tentar de novo:

```sh
just reprocessar evt_01J9Z3NDEKTSV4RRFFQ69G5FAV
```
""",
    },
    "one_more_word": {"append": "**Sobrecapa**: a capa de papel solta, por cima da capa dura."},
}

# The report of a card, linked to it as it is created.
REPORT = {
    "title": "Reserva de estoque: o que foi feito",
    "labels": ["relatório"],
    "body": "A reserva dura 30 minutos e termina no pagamento, na desistência ou no prazo.\n\n"
    "- Uma linha por exemplar, travada com `skip locked`\n- Um trabalho por minuto solta as vencidas\n",
}

CHECKOUT = "checkout-pt-br.png"
FILES = {
    "checkout": "checkout-celular.png",
    "checkout_alt": "O checkout no celular, com o QR code do Pix",
    "checkout_comment": "Ficou assim no celular. O botão de copiar o código está visível o bastante?",
    "chart": "busca-p95.png",
    "chart_alt": "p95 da busca, antes e depois do índice",
    "chart_summary": "Gráfico das duas medições",
}

# The frames of the canvas are in frames/, with these words in them.
CANVAS = {
    "canvas": "Novo checkout",
    "ideas": "Capas para a campanha de outono",
    "old": "Primeiros rascunhos",
    # What is said on the checkout: by the names in THREADS, of seed-demo.py.
    "threads": {
        "colour": ["O botão tem a cor da barra do topo, então ninguém olha para ele primeiro.", "Laranja desde a versão 3, e nada mais na página é."],
        "fields": ["Com cartão, os campos empurram o botão para baixo. Ele continua na tela de um celular?"],
        "voucher": ["Com um cupom, há mais uma linha aqui. Cabem duas?", "A API responde com uma lista de descontos, então pode haver mais de duas."],
        "names": ["As duas formas de pagar precisam de um nome que o leitor de tela diga, com o preço."],
    },
    "titles": {
        "checkout": "Checkout: forma de pagamento",
        "product": "Um livro, no celular",
        "sales": "Vendas do mês",
        "flow": "Do pedido ao estoque",
        "shipping": "Calculadora de frete",
    },
    "summaries": {
        "checkout": ["Primeiro rascunho da página", "O Pix vem primeiro, com o desconto", "O pedido fica ao lado do pagamento, e a página agradece"],
        "product": ["Três formatos, lado a lado"],
        "sales": ["Números dos últimos 30 dias"],
        "flow": ["O que acontece depois que alguém paga"],
        "shipping": ["Peso e distância, para testar preços"],
    },
    "words": {
        "shop": "Livraria Horizonte",
        "secure": "Compra segura",
        "how": "Como você quer pagar?",
        "pix": "Aprovado em segundos",
        "card": "Cartão de crédito",
        "card_hint": "Em até 6 vezes sem juros",
        "pay": "Pagar",
        "thanks": "Obrigado!",
        "thanks_hint": "Seus livros estão a caminho. O recibo está na sua conta.",
        "order": "Seu pedido",
        "shipping": "Frete",
        "paper": "Impresso",
        "ebook": "E-book",
        "audio": "Audiolivro",
        "about": "Uma família atravessa a seca do sertão com uma cachorra chamada Baleia. Um dos grandes romances do Brasil, em treze capítulos que se leem em qualquer ordem.",
        "add": "Pôr no carrinho",
        "added": "No carrinho",
        "sales": "Vendas",
        "last_days": "Últimos 30 dias",
        "orders": "Pedidos",
        "revenue": "Receita",
        "ticket": "Pedido médio",
        "per_day": "Pedidos por dia",
        "genres": "Por gênero",
        "novel": "Romances",
        "children": "Infantis",
        "essay": "Ensaios",
        "poetry": "Poesia",
        "flow": "Do pedido ao estoque",
        "store": "Loja",
        "bank": "Banco",
        "queue": "Fila",
        "stock": "Estoque",
        "ship": "Calculadora de frete",
        "ship_hint": "Mova os dois e veja quanto o cliente paga.",
        "weight": "Peso",
        "distance": "Distância",
        "free": "Grátis",
        "days": "dias",
    },
}
