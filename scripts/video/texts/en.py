"""The videos' texts in English. record.py has when each one is said."""

WORKSPACE = ("shop", "Bookshop")
YOU = "You, in the browser"
TAGLINE = ["Agents run the workspace.", "You follow along."]

CARD = "Work out shipping from the postcode"
CARD_BODY = "The basket needs a price before the customer types an address."
CARD_LABEL = "shipping"
BLOCKED = "Show the shipping price in the basket"
BLOCKED_LABEL = "site"

PAGE = "Shipping rules"
SLUG = "shipping-rules"
FILE = "rules.md"
PAGE_BODY = """The price comes from the postcode alone.

1. Find the delivery zone of the postcode.
2. Take the cheapest carrier that serves it.
3. Between two equal prices, the faster one wins.

## Unknown postcode

Not decided yet."""
UNDECIDED = "Not decided yet."
DECIDED = "Ask for it again, and keep the basket."

QUESTION = "What if the postcode does not exist?"
ANSWER = "We ask for it again and keep the basket. It is in [[shipping-rules]]."
SHORT_ANSWER = "We ask for it again and keep the basket."

MAIN = {
    "open": "You run several coding agents. One board shows who is doing what.",
    "claim": "An agent claims a card. Nobody else can take it.",
    "second": "The next agent gets a different one.",
    "blocked": "This card has to wait: another one blocks it.",
    "wiki": "The agent writes what it decided in the wiki.",
    "read": "You read it while the work goes on.",
    "comment": "You comment from the browser.",
    "answer": "The agent reads it, updates the page and answers.",
    "done": "The agent completes the card…",
    "ready": "…and the card it was blocking is ready.",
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
