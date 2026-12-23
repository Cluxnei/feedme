-- workspaces/<id>.db: all of one workspace's content, and nothing of any other. It grants nothing: whether somebody
-- may see or change it is for platform.db to say, before this file is opened.
--
-- `project_id` is the workspace's id, for now: each has one project. Ids are UUIDv7 text (they sort by creation
-- time). Timestamps are Unix milliseconds.

-- One row: whose file this is, so that one under another's name is refused.
CREATE TABLE meta (
    one              INTEGER PRIMARY KEY CHECK (one = 1),
    workspace_id     TEXT NOT NULL,
    -- The last event that came from a database of 1.x, where ids were not one workspace's alone. Going back to 1.x
    -- keeps the ids up to here (src/split/undo.rs).
    last_event_of_1x INTEGER
) STRICT;

-- Who is named in this file, as they were called when they last did something here. For names alone: whether
-- somebody still is in the workspace, and as what, is not here.
CREATE TABLE actors (
    id       TEXT PRIMARY KEY,
    kind     TEXT NOT NULL CHECK (kind IN ('user', 'agent')),
    -- A person's display name, or an agent's name.
    name     TEXT NOT NULL,
    -- Of a person.
    username TEXT
) STRICT, WITHOUT ROWID;

-- The tasks of the platform that were done here (service/tasks.rs), with what came of each. Kept for some weeks: a
-- platform.db from a backup may ask for one again.
CREATE TABLE applied_tasks (
    id         TEXT PRIMARY KEY,
    result     TEXT NOT NULL CHECK (json_valid(result)),
    applied_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- The append-only event log. AUTOINCREMENT: an id is never reused, so it is a safe resume point.
CREATE TABLE events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- May be null, for what will concern the workspace and none of its projects.
    project_id   TEXT,
    actor_kind   TEXT NOT NULL CHECK (actor_kind IN ('user', 'agent', 'system')),
    actor_id     TEXT REFERENCES actors (id),
    verb         TEXT NOT NULL,
    subject_type TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    payload      TEXT NOT NULL CHECK (json_valid(payload)),
    created_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX events_by_project ON events (project_id, id);
-- A subject by its id alone, which is all that whoever asks for its history gives. Ids are unique across types.
CREATE INDEX events_by_subject ON events (project_id, subject_id, id);
CREATE INDEX events_by_actor ON events (project_id, actor_id, id);
-- A text tells of each card that it cites only once, even if it stops citing it and does so again.
CREATE INDEX events_of_mentions ON events (project_id, subject_id, json_extract(payload, '$.source_id'))
WHERE verb = 'mentioned';

CREATE TRIGGER events_no_update BEFORE UPDATE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER events_no_delete BEFORE DELETE ON events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

-- What can be searched: modules write entries through service::search, with their words.
CREATE TABLE search_entries (
    id         INTEGER PRIMARY KEY,
    project_id TEXT NOT NULL,
    kind       TEXT NOT NULL,
    subject_id TEXT NOT NULL,
    title      TEXT NOT NULL,
    body       TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (project_id, kind, subject_id)
) STRICT;

-- The words of each entry as service::search folds them, so that other spellings of a word find it, and a word
-- inside a sentence in Chinese or Japanese. It has no texts of its own, and no tokenizer of ours: any SQLite from 3.43
-- can check and copy the file. `ascii` splits at the spaces that service::search writes, and leaves everything else
-- alone.
CREATE VIRTUAL TABLE search_words USING fts5 (
    title, body,
    -- What a text says without showing it: where its links lead.
    unseen,
    content = '', contentless_delete = 1,
    tokenize = 'ascii', prefix = '2 3'
);
CREATE TRIGGER search_entries_delete AFTER DELETE ON search_entries BEGIN
    DELETE FROM search_words WHERE rowid = old.id;
END;

-- ---- The board ----

CREATE TABLE board_settings (
    project_id       TEXT PRIMARY KEY,
    -- Goes into the key of new cards. Existing keys stay as they are.
    card_prefix      TEXT NOT NULL,
    -- Only grows, whatever the prefix, so a key is never reused.
    last_card_number INTEGER NOT NULL DEFAULT 0
) STRICT, WITHOUT ROWID;

CREATE TABLE boards (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL,
    name        TEXT NOT NULL COLLATE NOCASE,
    position    INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    -- An archived board keeps its columns and cards, and is out of the lists and of the ready cards.
    archived_at INTEGER,
    UNIQUE (project_id, name)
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
    id                  TEXT PRIMARY KEY,
    project_id          TEXT NOT NULL,
    key                 TEXT NOT NULL,
    column_id           TEXT NOT NULL REFERENCES board_columns (id),
    position            INTEGER NOT NULL,
    title               TEXT NOT NULL,
    description         TEXT NOT NULL,
    -- A JSON array of lowercase strings.
    labels              TEXT NOT NULL CHECK (json_valid(labels)),
    -- 0 none, 1 low, 2 medium, 3 high, 4 urgent.
    priority            INTEGER NOT NULL CHECK (priority BETWEEN 0 AND 4),
    assignee_kind       TEXT CHECK (assignee_kind IN ('user', 'agent')),
    assignee_id         TEXT REFERENCES actors (id),
    archived_at         INTEGER,
    version             INTEGER NOT NULL DEFAULT 1,
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    -- Who wrote the description last, and when.
    description_by_kind TEXT CHECK (description_by_kind IN ('user', 'agent', 'system')),
    description_by_id   TEXT REFERENCES actors (id),
    description_at      INTEGER,
    UNIQUE (project_id, key),
    CHECK ((assignee_kind IS NULL) = (assignee_id IS NULL))
) STRICT;
CREATE INDEX cards_by_column ON cards (column_id, position);
-- To count the cards of a column, as every page of the board and every change to it does, without reading them.
CREATE INDEX cards_by_archiving ON cards (column_id, archived_at, priority DESC, position);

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
    agent_id      TEXT NOT NULL REFERENCES actors (id),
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
    author_id   TEXT NOT NULL REFERENCES actors (id),
    body        TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    edited_at   INTEGER
) STRICT;
CREATE INDEX card_comments_by_card ON card_comments (card_id, id);

-- ---- The wiki ----

-- A page's title and body live in its versions; `version` is the current one. Placement, slug and
-- labels are not content: changing them saves no version.
CREATE TABLE pages (
    id           TEXT PRIMARY KEY,
    project_id   TEXT NOT NULL,
    slug         TEXT NOT NULL,
    version      INTEGER NOT NULL,
    -- In the wiki's tree, or loose: outside it, with no parent and no order.
    place        TEXT NOT NULL CHECK (place IN ('wiki', 'loose')),
    parent_id    TEXT REFERENCES pages (id),
    position     INTEGER,
    archived_at  INTEGER,
    -- The page whose archiving archived this one: itself, or an ancestor.
    archive_root TEXT REFERENCES pages (id),
    UNIQUE (project_id, slug),
    CHECK ((place = 'wiki') = (position IS NOT NULL)),
    CHECK (place = 'wiki' OR parent_id IS NULL),
    CHECK ((archived_at IS NULL) = (archive_root IS NULL))
) STRICT;
CREATE INDEX pages_by_parent ON pages (parent_id);

-- Everything a page answers to: its id, its slug, and every slug it had. None is ever given to
-- another page, so an old address cannot start to open something else.
CREATE TABLE page_names (
    project_id TEXT NOT NULL,
    name       TEXT NOT NULL,
    page_id    TEXT NOT NULL REFERENCES pages (id),
    PRIMARY KEY (project_id, name)
) STRICT, WITHOUT ROWID;
CREATE INDEX page_names_by_page ON page_names (page_id);

CREATE TABLE page_versions (
    page_id       TEXT NOT NULL REFERENCES pages (id),
    number        INTEGER NOT NULL,
    title         TEXT NOT NULL,
    -- The body's length in characters.
    size          INTEGER NOT NULL,
    summary       TEXT,
    restored_from INTEGER,
    author_kind   TEXT NOT NULL CHECK (author_kind IN ('user', 'agent', 'system')),
    author_id     TEXT REFERENCES actors (id),
    created_at    INTEGER NOT NULL,
    -- Last, so that reading the other columns does not read through it.
    body          TEXT NOT NULL,
    PRIMARY KEY (page_id, number)
) STRICT;

CREATE VIEW page_history AS
SELECT v.page_id, v.number, v.title, v.size, v.summary, v.restored_from, v.author_kind, v.author_id,
       coalesce(a.name, 'system') AS author_name, v.created_at, v.body
FROM page_versions v LEFT JOIN actors a ON a.id = v.author_id;

CREATE TABLE page_labels (
    page_id TEXT NOT NULL REFERENCES pages (id),
    label   TEXT NOT NULL,
    PRIMARY KEY (page_id, label)
) STRICT, WITHOUT ROWID;

-- What the current body of each page links to, as names, which may belong to no page yet.
CREATE TABLE page_links (
    source_id TEXT NOT NULL REFERENCES pages (id),
    target    TEXT NOT NULL,
    PRIMARY KEY (source_id, target)
) STRICT, WITHOUT ROWID;
CREATE INDEX page_links_by_target ON page_links (target);

-- Which pages belong to which cards: a report of the work, its specification. Set on purpose, apart from
-- the `[[links]]` in texts. A link outlives the archiving of either end.
CREATE TABLE card_pages (
    card_id TEXT NOT NULL REFERENCES cards (id),
    page_id TEXT NOT NULL REFERENCES pages (id),
    PRIMARY KEY (card_id, page_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX card_pages_by_page ON card_pages (page_id);

-- Which cards are cited, by their keys, in the text of what: a card's description, a comment, or the current
-- version of a page. Not a link that somebody chose (card_pages), nor a blocker (card_dependencies).
CREATE TABLE card_mentions (
    project_id  TEXT NOT NULL,
    -- As the text says it, whether there is such a card or not yet: `page_links` does the same.
    card_key    TEXT NOT NULL,
    -- The card or page where the text is read. For a comment, its card.
    place_id    TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('description', 'comment', 'page')),
    -- The card, the comment or the page that has the text.
    source_id   TEXT NOT NULL,
    PRIMARY KEY (project_id, card_key, place_id, source_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX card_mentions_by_source ON card_mentions (source_id);

-- Has a row while there are texts older than that table, from 1.1 or before. SQL does not read markdown:
-- `mentions::catch_up` does, once the server is running.
CREATE TABLE card_mentions_pending (
    project_id TEXT PRIMARY KEY
) STRICT, WITHOUT ROWID;

-- ---- Files ----

-- Files attached to cards and pages: what is known about them. Their bytes are in the store (src/store),
-- under workspace_id/id, and a small copy of an image is under workspace_id/id-thumbnail.
CREATE TABLE attachments (
    id          TEXT PRIMARY KEY,
    project_id  TEXT NOT NULL,
    card_id     TEXT REFERENCES cards (id),
    page_id     TEXT REFERENCES pages (id),
    name        TEXT NOT NULL,
    -- Told from the bytes, never by who sent them.
    type        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    -- Of the bytes as they are kept, in hexadecimal.
    sha256      TEXT NOT NULL,
    -- Of an image that can be shown, as it is seen; null for any other file.
    width       INTEGER,
    height      INTEGER,
    -- The type of its small copy, if there is one.
    thumbnail   TEXT,
    author_kind TEXT NOT NULL CHECK (author_kind IN ('user', 'agent')),
    author_id   TEXT NOT NULL REFERENCES actors (id),
    created_at  INTEGER NOT NULL,
    -- What is known to say against it (service/attachments/rules.rs), a list of codes: `["macros","embedded"]`.
    marks       TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(marks)),
    -- The version of the checks that said so. 0 is from before there were any: those are looked at little by little.
    checked     INTEGER NOT NULL DEFAULT 0,
    -- What the antivirus said. Null if it was never asked. Until it says of one that waits that it is clean, and always
    -- of one that is infected, nobody gets its bytes.
    scan        TEXT CHECK (scan IN ('waiting', 'clean', 'infected')),
    CHECK ((card_id IS NULL) <> (page_id IS NULL)),
    CHECK ((width IS NULL) = (height IS NULL))
) STRICT;
-- With the size, so that what the files take is summed from the index alone.
CREATE INDEX attachments_by_project ON attachments (project_id, id, size);
CREATE INDEX attachments_by_card ON attachments (card_id, id) WHERE card_id IS NOT NULL;
CREATE INDEX attachments_by_page ON attachments (page_id, id) WHERE page_id IS NOT NULL;
CREATE INDEX attachments_to_check ON attachments (checked, id);
CREATE INDEX attachments_to_scan ON attachments (id) WHERE scan IS NULL OR scan = 'waiting';
-- To find every copy of a file that an instance's admin removes.
CREATE INDEX attachments_by_content ON attachments (sha256);

-- What may be in the store without being attached, by the attachment's id, and when to delete it: an upload,
-- from before its bytes are sent until its row is written, and a removed file. Both wait for some weeks, so that a
-- database restored from a backup, and the one it took the place of, still find the files that they know.
CREATE TABLE unattached_files (
    id           TEXT PRIMARY KEY,
    project_id   TEXT NOT NULL,
    size         INTEGER NOT NULL,
    delete_after INTEGER NOT NULL,
    -- When an upload began. Null for anything else, and for an upload that was given up: only one that has it
    -- can still be attached, and it is not deleted until it is far too old for that.
    uploading    INTEGER
) STRICT;
CREATE INDEX unattached_files_by_time ON unattached_files (delete_after);
CREATE INDEX unattached_files_by_project ON unattached_files (project_id, size);
