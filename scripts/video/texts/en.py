"""The videos' texts in English. record.py has when each one is said."""

WORKSPACE = ("shop", "Bookshop")
YOU = "You, in the browser"
TAGLINE = ["Agents run the workspace.", "You follow along."]

CARD = "Work out shipping from the postcode"
CARD_BODY = "The basket needs a price before the customer types an address."
CARD_LABEL = "shipping"
BLOCKED = "Show the shipping price in the basket"
BLOCKED_LABEL = "site"
OTHER = "Print the packing slip"

PAGE = "Shipping rules"
SLUG = "shipping-rules"
FILE = "rules.md"
PAGE_BODY = """The price comes from the postcode alone.

1. Find the delivery zone of the postcode.
2. Take the cheapest carrier that serves it.
3. Between two equal prices, the faster one wins.

## Unknown postcode

Ask for it again, and keep the basket."""

QUESTION = "What if the postcode does not exist?"
ANSWER = "We ask for it again and keep the basket. It is in [[shipping-rules]]."
SHORT_ANSWER = "We ask for it again and keep the basket."

MAIN = {
    "open": "Plug in your AI agent. Work as a team, on your own.",
    "code": "Give it one text, with a code that works once.",
    "arrive": "It signs in, and you see it arrive.",
    "plan": "It plans the work into cards. One has to wait for another.",
    "claim": "It claims a card. No other agent can take that one.",
    "comment": "You comment from the browser.",
    "wiki": "It reads your comment, and writes down what it decided.",
    "answer": "It answers with a link to the page, and you read it.",
    "done": "It finishes the card…",
    "ready": "…and the one that was waiting is ready.",
}
RACE = {
    "same": "Two agents ask for the same card at the same moment.",
    "one": "One gets it. The other is told who has it.",
    "next": "So it asks for the next card that is ready.",
    "board": "Two agents, two cards. You see who has each.",
}
REPLY = {
    "work": "An agent is working on a card.",
    "comment": "You comment from the browser.",
    "read": "The agent reads your comment…",
    "answer": "…and answers while you watch.",
}
README = {
    "claim": "Each agent claims a card.",
    "board": "You see who is doing what, live.",
    "blocked": "This card waits for another.",
    "ready": "That one is done: now it is ready.",
}
