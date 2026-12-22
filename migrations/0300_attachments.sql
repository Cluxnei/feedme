-- Files attached to cards and pages. The bytes are in the database so that every copy of it, a backup or
-- the one a rollback returns to, has them too; and in tables of their own, so that no query over
-- attachments reads through them.
CREATE TABLE attachments (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    card_id      TEXT REFERENCES cards (id),
    page_id      TEXT REFERENCES pages (id),
    name         TEXT NOT NULL,
    -- Told from the bytes, never by who sent them.
    type         TEXT NOT NULL,
    size         INTEGER NOT NULL,
    -- Of the bytes as they are kept, in hexadecimal.
    sha256       TEXT NOT NULL,
    -- Of an image that can be shown, as it is seen; null for any other file.
    width        INTEGER,
    height       INTEGER,
    author_kind  TEXT NOT NULL CHECK (author_kind IN ('user', 'agent')),
    author_id    TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    CHECK ((card_id IS NULL) <> (page_id IS NULL)),
    CHECK ((width IS NULL) = (height IS NULL))
) STRICT;
-- With the size, so that what a workspace holds is summed from the index alone.
CREATE INDEX attachments_by_workspace ON attachments (workspace_id, id, size);
CREATE INDEX attachments_by_card ON attachments (card_id, id) WHERE card_id IS NOT NULL;
CREATE INDEX attachments_by_page ON attachments (page_id, id) WHERE page_id IS NOT NULL;

-- In pieces of one size but the last, so that a download holds one of them in memory at a time.
CREATE TABLE attachment_chunks (
    attachment_id TEXT NOT NULL REFERENCES attachments (id),
    number        INTEGER NOT NULL,
    bytes         BLOB NOT NULL,
    PRIMARY KEY (attachment_id, number)
) STRICT;

-- A small copy of an image that is not small itself.
CREATE TABLE attachment_thumbnails (
    attachment_id TEXT PRIMARY KEY REFERENCES attachments (id),
    type          TEXT NOT NULL,
    bytes         BLOB NOT NULL
) STRICT;
