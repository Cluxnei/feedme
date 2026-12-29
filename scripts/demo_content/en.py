"""The demo's texts in English. scripts/seed-demo.py has what they hang on."""

AGENTS = {
    "api": "codex-api",
    "web": "claude-web",
    "qa": "gemini-qa",
    "legacy": "legacy-catalogue-migration-2026",
}

REVIEW = "Review"
WAITING = "Waiting for the carrier"
SECOND_BOARD = "Infrastructure"

CARRIERS = """Prices by delivery zone, checked with each carrier.

| Carrier | London | South East | Midlands | North | Wales | Scotland | Northern Ireland | Longest delivery | Tracking | Insurance |
|---|---|---|---|---|---|---|---|---|---|---|
| Royal Mail 2nd Class | £3.39 | £3.39 | £3.39 | £3.39 | £3.39 | £3.39 | £3.39 | 5 working days | no | up to £20 |
| Royal Mail Tracked 24 | £4.25 | £4.25 | £4.25 | £4.25 | £4.25 | £4.25 | £4.25 | 2 working days | yes | up to £75 |
| Raftway | £2.80 | £2.95 | £3.10 | £3.40 | £3.60 | not served | not served | 4 working days | by webhook | up to £100 |
| Our own courier | £2.50 | not served | not served | not served | not served | not served | not served | same day | no | no |

## Breaking a tie

Between two options at the same price, the faster one wins. If they still tie, the one that tracks by
webhook wins, because it saves asking every hour.

## Still missing

- [x] Prices for Wales
- [x] Raftway's insurance
- [ ] Postcodes of the Scottish islands
"""

EVENTS = """Every change to an order becomes an event, and the other services react to it. Nobody reads
another service's table.

```json
{ "id": "evt_01J9Z3NDEKTSV4RRFFQ69G5FAV", "type": "order.paid", "order": 48213, "amount": { "total": 1899, "currency": "GBP" }, "source": "payment-webhook", "attempt": 1 }
```

| Event | Published by | Heard by |
|---|---|---|
| `order.created` | shop | stock |
| `order.paid` | payments | stock, shipping |
| `order.shipped` | shipping | shop |

## Redelivery

A consumer that fails gets the event again after 1, 5 and 30 minutes. That is why **every consumer
keeps the `id`** and ignores what it has already seen.

## Signature

The `X-Tide-Signature` header carries the HMAC-SHA256 of the body:

```sh
printf '%s' "$BODY" | openssl dgst -sha256 -hmac "$WEBHOOK_SECRET" -binary | base64 | tr '+/' '-_' | tr -d '=' | diff - <(echo "$SIGNATURE") && echo "the signature matches"
```

See also [[database]] and [[payment-webhook-failure]].
"""

LOAD = """A thousand visitors at once for ten minutes, against a copy of the production catalogue.

| Route | p50 | p95 | p99 | Errors |
|---|---|---|---|---|
| `/` | 38 ms | 91 ms | 140 ms | 0 |
| `/search` | 120 ms | 840 ms | 2.3 s | 0.4% |
| `/basket` | 45 ms | 110 ms | 210 ms | 0 |

## Conclusion

Search is the bottleneck: without an index on `publisher`, every filter reads the whole table. With the
index, the p95 fell to 95 ms in the same test.

## Running it again

```sh
k6 run --vus 1000 --duration 10m scripts/load/search.js --env BASE_URL=https://staging.tidebooks.example --summary-trend-stats "p(50),p(95),p(99)"
```
"""

INCIDENT = """On the 14th, between 9:12 and 10:05, 37 orders stayed pending after they were paid.

## Timeline

1. **9:12** The provider began to send the signature in base64url.
2. **9:31** The alert for stuck orders fired.
3. **9:50** The cause was found in the log:

```
ERROR invalid signature received=dGhpcyBpcyBub3QgYSByZWFsIHNpZ25hdHVyZSBidXQgaXQgaXMgbG9uZw expected=dGhpcyBpcyBub3QgYSByZWFsIHNpZ25hdHVyZSBidXQgaXQgaXMgbG9uZw== order=48213
```

4. **10:05** Fix released, and the lost events processed again.

## Cause

We compared the text of the signature, not its bytes. The `=` at the end was no longer there.

## What changes

> A signature is compared decoded, in constant time, and with a test for each variant.

The whole contract is in [[events]].
"""

PAGES = {
    "inicio": {
        "title": "Start here",
        "labels": ["guide"],
        "body": "Tide Books sells used books online. Agents write the code; humans follow along, comment and "
        "decide.\n\n"
        "- [[architecture]]: the parts of the system\n- [[deploy]]: how to release\n"
        "- [[glossary]]: what each word means here\n- [[marketing-plan]]\n",
    },
    "arquitetura": {
        "title": "Architecture",
        "labels": ["architecture"],
        "body": "Four small services and one database.\n\n```\nshop ──► payments ──► shipping\n  │                      │\n"
        "  └──────► stock ◄───────┘\n```\n\nThey talk through [[events]]. The shop never waits for another "
        "service to answer.\n",
    },
    "eventos": {"title": "Events", "labels": ["api", "architecture"], "body": EVENTS},
    "banco": {
        "title": "Database",
        "labels": ["infra"],
        "body": "PostgreSQL 17, one schema per service.\n\n## Conventions\n\n- Money in pence, as `bigint`.\n"
        "- Every table has `created_at` and `updated_at`.\n- A released migration is never edited.\n\n## Indexes that matter\n\n"
        "```sql\ncreate index concurrently books_by_publisher_and_availability_idx on catalogue.books (publisher_id, available, price_in_pence) where removed_at is null;\n```\n",
    },
    "busca": {
        "title": "Catalogue search: tokenization, synonyms, accents and the order of the results",
        "labels": ["api", "search"],
        "body": "Search ignores accents and case, and understands an ISBN with or without hyphens.\n\n### Order\n\n"
        "1. Exact title\n2. Author\n3. Publisher\n\n### Synonyms\n\n`comic` finds `graphic novel`, and `pocket` finds `paperback`.\n",
    },
    "sinonimos": {
        "title": "List of synonyms",
        "body": "| Term | Also finds |\n|---|---|\n| comic | graphic novel, manga |\n| pocket | paperback |\n"
        "| kids | children, young readers |\n",
    },
    "operacao": {"title": "Operations", "body": "What to do once the system is live.\n"},
    "deploy": {
        "title": "Deploy",
        "labels": ["guide", "infra"],
        "body": "1. The branch passes CI.\n2. `just release` builds the image and swaps the container.\n"
        "3. The smoke test runs by itself.\n\n## Going back\n\n```sh\njust release --image ghcr.io/tidebooks/shop@sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08\n```\n",
    },
    "alertas": {
        "title": "Alerts and what each of them means",
        "labels": ["infra"],
        "body": "## Stuck orders\n\nMore than five paid orders not shipped in 30 minutes. Start with the webhook.\n\n"
        "## Queue growing\n\nA consumer is down. See which one in `/admin/queues`.\n",
    },
    "frete": {"title": "Shipping prices", "labels": ["shipping"], "body": CARRIERS},
    "decisoes": {"title": "Decisions", "body": "One page per decision, with what was ruled out and why.\n"},
    "sem-app": {
        "title": "No app of our own in 2027",
        "labels": ["decision"],
        "body": "The installable site covers what customers asked for: delivery notifications and a fast start.\n\n"
        "**Ruled out:** a native app, for the cost of two releases a week.\n",
    },
    "pagamento": {
        "title": "A single payment provider",
        "labels": ["decision", "payments"],
        "body": "Two providers would double the tests and the reconciliation. We come back to this if the fee goes over 4%.\n",
    },
    "glossario": {
        "title": "Glossary",
        "labels": ["guide"],
        "body": "**Lot**: a box of books bought at once.\n\n**Condition**: from 1 (very worn) to 5 (like new).\n\n"
        "**Hold**: a book set aside for 30 minutes while the customer pays.\n",
    },
    "antigo": {
        "title": "Deploy to the old server",
        "body": "Copy the files over FTP and restart Apache.\n",
    },
    "carga": {"title": "Load report for search", "labels": ["report", "search"], "body": LOAD},
    "incidente": {"title": "Payment webhook failure", "labels": ["incident", "payments"], "body": INCIDENT},
    "acessibilidade": {
        "title": "Accessibility audit of the checkout",
        "labels": ["report", "site"],
        "body": "Eight problems, two of which stop a purchase with a screen reader.\n\n1. The postcode field has no name.\n"
        "2. The card error is not announced.\n3. The focus is lost when the summary opens.\n\nThe others are about contrast.\n",
    },
    "concorrentes": {
        "title": "How other used bookshops show the condition of a book, with what is worth copying and what confuses buyers",
        "labels": ["research"],
        "body": "Almost all use a scale in words. Only one shows a photo of the actual copy, and it is the most convincing.\n",
    },
}

LEGACY_LOG = """The import stops at lot 312. The record that fails:

```
thread 'importer' panicked at 'unexpected value: USED_BOOK_HARDCOVER_WITHOUT_DUST_JACKET_WITH_INSCRIPTION_ON_THE_TITLE_PAGE', src/importer/book_condition.rs:214:17
```

The file is at `s3://tidebooks-legacy/exports/2026/12/full-catalogue-with-images-and-price-history.parquet`.
"""

CARDS = {
    "pix": {
        "title": "Accept Apple Pay at the checkout",
        "description": "The customer pays with one touch, and the page says by itself when the payment arrives.\n\n"
        "- [x] Create the charge\n- [x] Show the button\n- [ ] Expire after 30 minutes, together with the hold\n\n"
        "The event is `order.paid`, described in [[events]].",
        "labels": ["payments", "site"],
        "comments": [("web", "The button is ready. Expiry is left: I will use the same 30 minutes as the hold."),
                     ("api", "`order.expired` is already published. You only need to listen to it.")],
    },
    "legado": {
        "title": "Import the 48 thousand books of the legacy catalogue without losing photos, price history or handwritten inscriptions",
        "description": LEGACY_LOG, "labels": ["data", "legacy"],
        "comments": [("legacy", "Lots 1 to 311 imported: 31,100 books, no photo lost."),
                     ("qa", "I checked 200 at random against the old system. Two have the wrong price: "
                      "`9780141439518` and `9780099560432`.")],
    },
    "indice": {
        "title": "Index search by publisher",
        "description": "Without the index, every filter reads the whole table. The numbers are in the report.",
        "labels": ["api", "search"],
        "comments": [("api", "p95 from 840 ms to 95 ms. The migration is in review.")],
    },
    "leitor": {
        "title": "Checkout that works with a screen reader",
        "description": "The two problems that stop a purchase, from the [[accessibility-audit-of-the-checkout]].",
        "labels": ["accessibility", "site"],
    },
    "etiqueta": {
        "title": "Print Raftway's shipping label",
        "labels": ["shipping"],
        "description": "Their API returns an A4 PDF. We need 10 × 15 cm.",
    },
    "avisos": {
        "title": "Tell the customer when the order is out for delivery",
        "labels": ["shipping", "site"],
        "description": "A browser notification, for those who agreed to get them.",
    },
    "rastreio": {
        "title": "Order tracking page", "labels": ["shipping", "site"],
        "description": "A timeline with each `order.*`, from payment to delivery.",
    },
    "conciliacao": {
        "title": "Reconcile payments with the bank statement",
        "labels": ["payments"], "description": "Once a day, with a report of what does not match.",
    },
    "fotos": {
        "title": "Show a photo of the actual copy, not the stock cover", "labels": ["catalogue", "site"],
        "description": "It is what convinces people who buy used books.",
    },
    "devolucao": {"title": "Returns within 14 days from the customer's account", "labels": ["payments", "site"]},
    "isbn": {"title": "Fill in title, author and publisher from the ISBN", "labels": ["catalogue"]},
    "carrinho": {"title": "Basket loses its items when switching tabs in Safari", "labels": ["bug", "site"],
                 "comments": [("qa", "Reproduced in Safari 26 and 18. Not in Chrome or Firefox.")]},
    "cupom": {"title": "First purchase voucher", "labels": ["marketing"]},
    "lista": {"title": "Wish list with a back-in-stock notification", "labels": ["site"]},
    "mapa": {"title": "Sitemap with the books in stock", "labels": ["seo"]},
    "erro404": {"title": "The page of a sold book suggests similar ones", "labels": ["seo", "site"]},
    "variavel": {
        "title": "Remove COMPATIBILITY_SETTINGS_FOR_THE_LEGACY_CATALOGUE_IMPORTER_ENABLED from the deploy",
        "labels": ["infra", "legacy", "cleanup", "no-hurry", "good-first-card"],
        "description": "Only after the last lot is in.",
    },
    "backup": {"title": "Test restoring the backup every month", "labels": ["infra"]},
    "estoque": {"title": "Hold the book for 30 minutes during payment", "labels": ["api", "stock"],
                "comments": [("api", "Done with `select … for update skip locked`. Two customers never hold the same copy."),
                             ("qa", "I ran 500 purchases of the same book at once: one hold, 499 refusals.")]},
    "webhook": {"title": "Compare the webhook signature by its bytes", "labels": ["bug", "payments"],
                "description": "The lasting fix for the [[payment-webhook-failure]]."},
    "carga": {"title": "Measure search with a thousand visitors at once", "labels": ["search"]},
    "auditoria": {"title": "Audit the accessibility of the checkout", "labels": ["accessibility"]},
    "acentos": {"title": "Search regardless of accents", "labels": ["search"]},
    "sinonimos": {"title": "Synonyms in search", "labels": ["search"]},
    "cep": {"title": "Work out shipping from the postcode", "labels": ["shipping"]},
    "escuro": {"title": "Dark theme", "labels": ["site"]},
    "instalar": {"title": "Site installable on phones", "labels": ["site"]},
    "imagens": {"title": "Serve the covers as AVIF", "labels": ["performance", "site"]},
    "logs": {"title": "Take personal data out of the logs", "labels": ["infra", "privacy"]},
    "fumaca": {"title": "Smoke test after each deploy", "labels": ["infra"]},
    "ftp": {"title": "Turn the old server off", "labels": ["infra", "legacy"]},
    "vps": {"title": "Move the database to the new machine", "labels": ["infra"]},
    "metricas": {"title": "Dashboard with orders per hour", "labels": ["infra"]},
    "certificado": {"title": "Renew the certificate automatically", "labels": ["infra"]},
}

# What changes in a few pages, so that there are versions to compare.
EDITS = {
    "shorter_title": {"title": "Alerts: what each one means", "summary": "Shorter title"},
    "retries": {
        "summary": "Four attempts instead of three",
        "replace": {"old": "after 1, 5 and 30 minutes", "new": "after 1, 5, 30 and 120 minutes"},
    },
    "dead_queue": {
        "summary": "Explains what to do when nothing else helps",
        "append": """## Dead queue

After the last attempt, the event goes to `dead_events`, and the queue alert fires. To try again:

```sh
just reprocess evt_01J9Z3NDEKTSV4RRFFQ69G5FAV
```
""",
    },
    "one_more_word": {"append": "**Dust jacket**: the loose paper cover, over the hard one."},
}

# The report of a card, linked to it as it is created.
REPORT = {
    "title": "Stock holds: what was done",
    "labels": ["report"],
    "body": "A hold lasts 30 minutes, and ends with the payment, when the customer gives up, or when time runs out.\n\n"
    "- One row per copy, locked with `skip locked`\n- A job releases the expired ones every minute\n",
}

CHECKOUT = "checkout-en.png"
FILES = {
    "checkout": "checkout-phone.png",
    "checkout_alt": "The checkout on a phone, with the button to pay with one touch",
    "checkout_comment": "This is how it looks on a phone. Is the order of the two ways to pay right?",
    "chart": "search-p95.png",
    "chart_alt": "p95 of the search, before the index and after it",
    "chart_summary": "Chart of the two runs",
}

# The frames of the canvas are in frames/, with these words in them.
CANVAS = {
    "canvas": "Checkout redesign",
    "ideas": "Covers for the autumn campaign",
    "old": "First sketches",
    # What is said on the checkout: by the names in THREADS, of seed-demo.py.
    "threads": {
        "colour": ["The button has the colour of the bar at the top, so nobody looks at it first.", "Orange since version 3, and nothing else on the page is."],
        "fields": ["With a card, its fields push the button down. Does it stay on the screen of a phone?"],
        "voucher": ["With a voucher there is one more line here. Is there room for two of them?", "The API answers with a list of discounts, so there may be more than two."],
        "names": ["Both ways to pay need a name that a screen reader says, price included."],
    },
    "titles": {
        "checkout": "Checkout: how to pay",
        "product": "A book, on a phone",
        "sales": "Sales of the month",
        "flow": "From the order to the stock",
        "shipping": "Shipping calculator",
    },
    "summaries": {
        "checkout": ["First draft of the page", "Pix comes first, with its discount", "The order is beside the payment, and says thank you"],
        "product": ["Three formats, side by side"],
        "sales": ["Numbers of the last 30 days"],
        "flow": ["What happens after somebody pays"],
        "shipping": ["Weight and distance, to try prices"],
    },
    "words": {
        "shop": "Livraria Horizonte",
        "secure": "Secure checkout",
        "how": "How do you want to pay?",
        "pix": "Approved in seconds",
        "card": "Credit card",
        "card_hint": "Up to 6 times, no interest",
        "pay": "Pay",
        "thanks": "Thank you!",
        "thanks_hint": "Your books are on their way. We sent the receipt to your account.",
        "order": "Your order",
        "shipping": "Shipping",
        "paper": "Paperback",
        "ebook": "E-book",
        "audio": "Audiobook",
        "about": "A family crosses the drought of the backlands with a dog called Baleia. One of the great novels of Brazil, in thirteen chapters that can be read in any order.",
        "add": "Add to the cart",
        "added": "In the cart",
        "sales": "Sales",
        "last_days": "The last 30 days",
        "orders": "Orders",
        "revenue": "Revenue",
        "ticket": "Average order",
        "per_day": "Orders per day",
        "genres": "By genre",
        "novel": "Novels",
        "children": "Children",
        "essay": "Essays",
        "poetry": "Poetry",
        "flow": "From the order to the stock",
        "store": "Shop",
        "bank": "Bank",
        "queue": "Queue",
        "stock": "Stock",
        "ship": "Shipping calculator",
        "ship_hint": "Move the two and see what the customer pays.",
        "weight": "Weight",
        "distance": "Distance",
        "free": "Free",
        "days": "days",
    },
}
