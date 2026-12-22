-- Which pages belong to which cards: a report of the work, its specification. Set on purpose, apart from
-- the `[[links]]` in texts. A link outlives the archiving of either end.
CREATE TABLE card_pages (
    card_id TEXT NOT NULL REFERENCES cards (id),
    page_id TEXT NOT NULL REFERENCES pages (id),
    PRIMARY KEY (card_id, page_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX card_pages_by_page ON card_pages (page_id);
