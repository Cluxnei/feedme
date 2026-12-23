-- Which cards are cited, by their keys, in the text of what: a card's description, a comment, or the current
-- version of a page. Not a link that somebody chose (card_pages), nor a blocker (card_dependencies).
CREATE TABLE card_mentions (
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    -- As the text says it, of this workspace, whether there is such a card or not yet: `page_links` does the same.
    card_key     TEXT NOT NULL,
    -- The card or page where the text is read. For a comment, its card.
    place_id     TEXT NOT NULL,
    source_kind  TEXT NOT NULL CHECK (source_kind IN ('description', 'comment', 'page')),
    -- The card, the comment or the page that has the text.
    source_id    TEXT NOT NULL,
    PRIMARY KEY (workspace_id, card_key, place_id, source_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX card_mentions_by_source ON card_mentions (source_id);

-- A text tells of each card that it cites only once, even if it stops citing it and does so again.
CREATE INDEX events_of_mentions ON events (workspace_id, subject_id, json_extract(payload, '$.source_id'))
WHERE verb = 'mentioned';

-- The workspaces with texts older than this table. SQL does not read markdown: `mentions::catch_up` does, once
-- the server is running, and takes each off the list.
CREATE TABLE card_mentions_pending (
    workspace_id TEXT PRIMARY KEY REFERENCES workspaces (id)
) STRICT, WITHOUT ROWID;
INSERT INTO card_mentions_pending (workspace_id) SELECT id FROM workspaces;
