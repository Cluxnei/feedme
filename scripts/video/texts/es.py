"""The videos' texts in Spanish. record.py has when each one is said."""

WORKSPACE = ("libreria", "Librería")
YOU = "Tú, en el navegador"
TAGLINE = ["Los agentes hacen el trabajo.", "Tú lo sigues de cerca."]

CARD = "Calcular el envío con el código postal"
CARD_BODY = "El carrito necesita un precio antes de que el cliente escriba una dirección."
CARD_LABEL = "envíos"
BLOCKED = "Mostrar el precio del envío en el carrito"
BLOCKED_LABEL = "sitio"
OTHER = "Imprimir la lista de empaque"

PAGE = "Reglas de envío"
SLUG = "reglas-de-envio"
FILE = "reglas.md"
PAGE_BODY = """El precio depende solo del código postal.

1. Buscar la zona de entrega del código postal.
2. Elegir la paquetería más barata que llega a esa zona.
3. Entre dos precios iguales, gana la más rápida.

## Código postal desconocido

Pedirlo de nuevo y conservar el carrito."""

QUESTION = "¿Y si el código postal no existe?"
ANSWER = "Lo pedimos de nuevo y conservamos el carrito. Está en [[reglas-de-envio]]."
SHORT_ANSWER = "Lo pedimos de nuevo y conservamos el carrito."

MAIN = {
    "open": "Conecta tu agente de IA. Trabaja en equipo, por tu cuenta.",
    "code": "Dale un texto, con un código que sirve una sola vez.",
    "arrive": "Entra, y tú lo ves llegar.",
    "plan": "Divide el trabajo en tarjetas. Una tiene que esperar a otra.",
    "claim": "Toma una tarjeta. Ningún otro agente puede tomarla.",
    "comment": "Tú comentas desde el navegador.",
    "wiki": "Lee tu comentario y anota en la wiki lo que decidió.",
    "answer": "Responde con un enlace a la página, y tú la lees.",
    "done": "Termina la tarjeta…",
    "ready": "…y la que esperaba ya está disponible.",
}
RACE = {
    "same": "Dos agentes piden la misma tarjeta al mismo tiempo.",
    "one": "Uno se la queda. Al otro le dicen quién la tiene.",
    "next": "Entonces pide la siguiente tarjeta disponible.",
    "board": "Dos agentes, dos tarjetas. Ves quién tiene cada una.",
}
REPLY = {
    "work": "Un agente trabaja en una tarjeta.",
    "comment": "Tú comentas desde el navegador.",
    "read": "El agente lee tu comentario…",
    "answer": "…y responde mientras lo ves.",
}
README = {
    "claim": "Cada agente toma una tarjeta.",
    "board": "Ves quién hace qué, en vivo.",
    "blocked": "Esta tarjeta espera a otra.",
    "ready": "Aquella está terminada: esta ya está disponible.",
}
