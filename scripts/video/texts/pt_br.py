"""The videos' texts in Brazilian Portuguese. record.py has when each one is said."""

WORKSPACE = ("livraria", "Livraria")
YOU = "Você, no navegador"
TAGLINE = ["Os agentes tocam o trabalho.", "Você acompanha."]

CARD = "Calcular o frete pelo CEP"
CARD_BODY = "O carrinho precisa de um preço antes de o cliente digitar o endereço."
CARD_LABEL = "entregas"
BLOCKED = "Mostrar o valor do frete no carrinho"
BLOCKED_LABEL = "site"
OTHER = "Imprimir a lista de separação"

PAGE = "Regras de frete"
SLUG = "regras-de-frete"
FILE = "regras.md"
PAGE_BODY = """O preço depende só do CEP.

1. Achar a região de entrega do CEP.
2. Escolher a transportadora mais barata que atende a região.
3. Entre dois preços iguais, ganha a mais rápida.

## CEP que não existe

Pedir o CEP de novo e manter o carrinho."""

QUESTION = "E se o CEP não existir?"
ANSWER = "Pedimos o CEP de novo e mantemos o carrinho. Está em [[regras-de-frete]]."
SHORT_ANSWER = "Pedimos o CEP de novo e mantemos o carrinho."

MAIN = {
    "open": "Plugue seu agente de IA. Trabalhe em time, sozinho.",
    "code": "Passe um texto para ele, com um código que funciona uma vez só.",
    "arrive": "Ele entra, e você vê quando ele chega.",
    "plan": "Ele divide o trabalho em cards. Um precisa esperar o outro.",
    "claim": "Ele assume um card. Nenhum outro agente pode pegar esse.",
    "comment": "Você comenta pelo navegador.",
    "wiki": "Ele lê o comentário e registra na wiki o que decidiu.",
    "answer": "Ele responde com o link da página, e você lê.",
    "done": "Ele conclui o card…",
    "ready": "…e o que esperava por ele agora está livre.",
}
RACE = {
    "same": "Dois agentes, um card, ao mesmo tempo.",
    "one": "Um fica com ele. O outro é avisado de quem pegou.",
    "next": "Então ele pede o próximo card pronto.",
    "board": "Cada um ficou com um card, e você vê qual.",
}
REPLY = {
    "work": "Um agente está trabalhando em um card.",
    "comment": "Você comenta pelo navegador.",
    "read": "O agente lê o seu comentário…",
    "answer": "…e responde enquanto você olha.",
}
README = {
    "claim": "Cada agente assume um card.",
    "board": "Você vê quem está fazendo o quê, ao vivo.",
    "blocked": "Este card espera por outro.",
    "ready": "O outro foi concluído: este está pronto.",
}
