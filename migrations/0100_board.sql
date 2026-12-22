-- Boards, their columns, and cards. Every workspace starts with one board: the triggers below give it
-- to new workspaces, and the last statement to the ones that exist.

CREATE TABLE board_settings (
    workspace_id     TEXT PRIMARY KEY REFERENCES workspaces (id),
    -- Goes into the key of new cards. Existing keys stay as they are.
    card_prefix      TEXT NOT NULL,
    -- Only grows, whatever the prefix, so a key is never reused.
    last_card_number INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;

CREATE TABLE boards (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    name         TEXT NOT NULL COLLATE NOCASE,
    position     INTEGER NOT NULL,
    created_at   INTEGER NOT NULL,
    UNIQUE (workspace_id, name)
) STRICT;

-- Positions order siblings; they may be negative and have gaps.
CREATE TABLE board_columns (
    id         TEXT PRIMARY KEY,
    board_id   TEXT NOT NULL REFERENCES boards (id),
    name       TEXT NOT NULL COLLATE NOCASE,
    -- What the column means. Never changes, and a board always has one of each.
    kind       TEXT NOT NULL CHECK (kind IN ('todo', 'doing', 'done')),
    position   INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (board_id, name)
) STRICT;

CREATE TABLE cards (
    id            TEXT PRIMARY KEY,
    workspace_id  TEXT NOT NULL REFERENCES workspaces (id),
    key           TEXT NOT NULL,
    column_id     TEXT NOT NULL REFERENCES board_columns (id),
    position      INTEGER NOT NULL,
    title         TEXT NOT NULL,
    description   TEXT NOT NULL,
    -- A JSON array of lowercase strings.
    labels        TEXT NOT NULL CHECK (json_valid(labels)),
    -- 0 none, 1 low, 2 medium, 3 high, 4 urgent.
    priority      INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 4),
    assignee_kind TEXT CHECK (assignee_kind IN ('user', 'agent')),
    assignee_id   TEXT,
    archived_at   INTEGER,
    version       INTEGER NOT NULL DEFAULT 1,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE (workspace_id, key),
    CHECK ((assignee_kind IS NULL) = (assignee_id IS NULL))
) STRICT;
CREATE INDEX cards_by_column ON cards (column_id, position);

CREATE TABLE card_dependencies (
    card_id    TEXT NOT NULL REFERENCES cards (id),
    blocker_id TEXT NOT NULL REFERENCES cards (id),
    PRIMARY KEY (card_id, blocker_id),
    CHECK (card_id <> blocker_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX card_dependencies_by_blocker ON card_dependencies (blocker_id);

-- The latest claim of a card, until it is released, completed or taken over. The primary key is what
-- makes two claims on a card impossible. It is active while expires_at is ahead, whatever else.
CREATE TABLE card_claims (
    card_id       TEXT PRIMARY KEY REFERENCES cards (id),
    agent_id      TEXT NOT NULL REFERENCES agents (id),
    claimed_at    INTEGER NOT NULL,
    lease_seconds INTEGER NOT NULL,
    expires_at    INTEGER NOT NULL,
    -- Whether the event log has the expiry already.
    expiry_logged INTEGER NOT NULL DEFAULT 0 CHECK (expiry_logged IN (0, 1))
) STRICT, WITHOUT ROWID;
CREATE INDEX card_claims_to_expire ON card_claims (expires_at) WHERE expiry_logged = 0;

CREATE TABLE card_comments (
    id          TEXT PRIMARY KEY,
    card_id     TEXT NOT NULL REFERENCES cards (id),
    author_kind TEXT NOT NULL CHECK (author_kind IN ('user', 'agent')),
    author_id   TEXT NOT NULL,
    body        TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    edited_at   INTEGER
) STRICT;
CREATE INDEX card_comments_by_card ON card_comments (card_id, id);

-- One row with a fresh UUIDv7, for the triggers.
CREATE VIEW fresh_uuid (id) AS
WITH parts (ms, rand) AS (
    SELECT printf('%012x', CAST(unixepoch('now', 'subsec') * 1000 AS INTEGER)),
           lower(hex(randomblob(10)))
)
SELECT substr(ms, 1, 8) || '-' || substr(ms, 9, 4) || '-7' || substr(rand, 1, 3)
       || '-a' || substr(rand, 4, 3) || '-' || substr(rand, 7, 12)
FROM parts;

-- The first three letters or digits of the slug, starting with a letter: CAS for casa.
CREATE VIEW default_card_prefixes (workspace_id, card_prefix) AS
SELECT id, substr(iif(slug GLOB '[0-9]*', 'C', '')
                  || upper(replace(replace(slug, '-', ''), '_', '')), 1, 3)
FROM workspaces;

CREATE TRIGGER workspaces_get_board_settings AFTER INSERT ON workspaces BEGIN
    INSERT INTO board_settings (workspace_id, card_prefix)
    SELECT workspace_id, card_prefix FROM default_card_prefixes WHERE workspace_id = new.id;
END;

CREATE TRIGGER board_settings_get_board AFTER INSERT ON board_settings BEGIN
    INSERT INTO boards (id, workspace_id, name, position, created_at)
    SELECT id, new.workspace_id, 'Board', 1, unixepoch() * 1000 FROM fresh_uuid;
    INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
    SELECT u.id, b.id, 'A fazer', 'todo', 1, b.created_at
    FROM fresh_uuid u, boards b WHERE b.workspace_id = new.workspace_id;
    INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
    SELECT u.id, b.id, 'Em andamento', 'doing', 2, b.created_at
    FROM fresh_uuid u, boards b WHERE b.workspace_id = new.workspace_id;
    INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
    SELECT u.id, b.id, 'Feito', 'done', 3, b.created_at
    FROM fresh_uuid u, boards b WHERE b.workspace_id = new.workspace_id;
END;

INSERT INTO board_settings (workspace_id, card_prefix)
SELECT workspace_id, card_prefix FROM default_card_prefixes;
