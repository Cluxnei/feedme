-- A page's title and body live in its versions; `version` is the current one. Placement, slug and
-- labels are not content: changing them saves no version.
CREATE TABLE pages (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    slug         TEXT NOT NULL,
    version      INTEGER NOT NULL,
    -- In the wiki's tree, or loose: outside it, with no parent and no order.
    place        TEXT NOT NULL CHECK (place IN ('wiki', 'loose')),
    parent_id    TEXT REFERENCES pages (id),
    position     INTEGER,
    archived_at  INTEGER,
    -- The page whose archiving archived this one: itself, or an ancestor.
    archive_root TEXT REFERENCES pages (id),
    UNIQUE (workspace_id, slug),
    CHECK ((place = 'wiki') = (position IS NOT NULL)),
    CHECK (place = 'wiki' OR parent_id IS NULL),
    CHECK ((archived_at IS NULL) = (archive_root IS NULL))
) STRICT;
CREATE INDEX pages_by_parent ON pages (parent_id);

-- Everything a page answers to: its id, its slug, and every slug it had. None is ever given to
-- another page, so an old address cannot start to open something else.
CREATE TABLE page_names (
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    name         TEXT NOT NULL,
    page_id      TEXT NOT NULL REFERENCES pages (id),
    PRIMARY KEY (workspace_id, name)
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
    author_id     TEXT,
    created_at    INTEGER NOT NULL,
    -- Last, so that reading the other columns does not read through it.
    body          TEXT NOT NULL,
    PRIMARY KEY (page_id, number)
) STRICT;

CREATE VIEW page_history AS
SELECT v.page_id, v.number, v.title, v.size, v.summary, v.restored_from, v.author_kind, v.author_id,
       coalesce(u.display_name, a.name, 'system') AS author_name, v.created_at, v.body
FROM page_versions v
LEFT JOIN users u ON v.author_kind = 'user' AND u.id = v.author_id
LEFT JOIN agents a ON v.author_kind = 'agent' AND a.id = v.author_id;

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
