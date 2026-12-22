-- Files attached to cards and pages: what is known about them. Their bytes are in the store (src/store),
-- under workspace_id/id, and a small copy of an image is under workspace_id/id-thumbnail.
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
    -- The type of its small copy, if there is one.
    thumbnail    TEXT,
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

-- What is still in the store but no longer attached, by the attachment's id, and when to delete it. That is
-- some weeks later, so that a database restored from a backup still finds the files it knows.
CREATE TABLE removed_files (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    size         INTEGER NOT NULL,
    delete_after INTEGER NOT NULL
) STRICT;
CREATE INDEX removed_files_by_time ON removed_files (delete_after);
CREATE INDEX removed_files_by_workspace ON removed_files (workspace_id, size);
