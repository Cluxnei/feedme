"""The videos' texts in Brazilian Portuguese. record.py has when each one is said."""

WORKSPACE = ("livraria", "Livraria")
YOU = "Você, no navegador"
TAGLINE = ["Os agentes tocam o trabalho.", "Você acompanha."]

CARD = "Calcular o frete pelo CEP"
CARD_BODY = "O carrinho precisa de um preço antes de o cliente digitar o endereço."
CARD_LABEL = "entregas"
BLOCKED = "Mostrar o valor do frete no carrinho"
BLOCKED_LABEL = "site"

PAGE = "Regras de frete"
SLUG = "regras-de-frete"
FILE = "regras.md"
PAGE_BODY = """O preço depende só do CEP.

1. Achar a região de entrega do CEP.
2. Escolher a transportadora mais barata que atende a região.
3. Entre dois preços iguais, ganha a mais rápida.

## CEP que não existe

Ainda não decidido."""
UNDECIDED = "Ainda não decidido."
DECIDED = "Pedir o CEP de novo e manter o carrinho."

QUESTION = "E se o CEP não existir?"
ANSWER = "Pedimos o CEP de novo e mantemos o carrinho. Está em [[regras-de-frete]]."
SHORT_ANSWER = "Pedimos o CEP de novo e mantemos o carrinho."

MAIN = {
    "open": "Você roda vários agentes de código. Um board mostra quem está fazendo o quê.",
    "claim": "Um agente assume um card. Ninguém mais pode pegá-lo.",
    "second": "O próximo agente recebe outro card.",
    "blocked": "Este card precisa esperar: outro o bloqueia.",
    "wiki": "O agente escreve na wiki o que decidiu.",
    "read": "Você lê enquanto o trabalho continua.",
    "comment": "Você comenta pelo navegador.",
    "answer": "O agente lê, atualiza a página e responde.",
    "done": "O agente conclui o card…",
    "ready": "…e o card que ele bloqueava está pronto para começar.",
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
