-- Canvases: free surfaces with frames side by side, each a live page that agents publish. Its text is code that somebody
-- wrote: nothing here runs it, and nothing serves it as a page of ours.

CREATE TABLE canvases (
    id          TEXT PRIMARY KEY,
    -- Its project, as in `boards` and `pages`: not the workspace.
    project_id  TEXT NOT NULL,
    name        TEXT NOT NULL,
    -- Unique in the workspace.
    slug        TEXT NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL,
    -- Its frames are archived while it is, or while its project is, and say nothing of it themselves.
    archived_at INTEGER
) STRICT;
CREATE INDEX canvases_by_project ON canvases (project_id, id);

-- What a frame shows is in its versions; `version` is the current one. Its title, place and size are not content: changing
-- them saves no version.
CREATE TABLE frames (
    id          TEXT PRIMARY KEY,
    canvas_id   TEXT NOT NULL REFERENCES canvases (id),
    title       TEXT NOT NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('html', 'svg')),
    version     INTEGER NOT NULL,
    -- On the canvas, whose units are CSS pixels. `x` and `y` are of the top left corner, and may be negative.
    x           INTEGER NOT NULL,
    y           INTEGER NOT NULL,
    width       INTEGER NOT NULL CHECK (width > 0),
    height      INTEGER NOT NULL CHECK (height > 0),
    created_at  INTEGER NOT NULL,
    archived_at INTEGER
) STRICT;
CREATE INDEX frames_by_canvas ON frames (canvas_id, id);

CREATE TABLE frame_versions (
    frame_id      TEXT NOT NULL REFERENCES frames (id),
    number        INTEGER NOT NULL,
    -- The body's length in bytes.
    size          INTEGER NOT NULL,
    summary       TEXT,
    restored_from INTEGER,
    author_kind   TEXT NOT NULL CHECK (author_kind IN ('user', 'agent', 'system')),
    author_id     TEXT REFERENCES actors (id),
    created_at    INTEGER NOT NULL,
    -- Last, so that reading the other columns does not read through it.
    body          TEXT NOT NULL,
    PRIMARY KEY (frame_id, number)
) STRICT;
-- What a frame's versions take, and all of the workspace's, is summed from the index alone.
CREATE INDEX frame_versions_by_size ON frame_versions (frame_id, size);

CREATE VIEW frame_history AS
SELECT v.frame_id, v.number, v.size, v.summary, v.restored_from, v.author_kind, v.author_id,
       coalesce(a.name, 'system') AS author_name, v.created_at, v.body
FROM frame_versions v LEFT JOIN actors a ON a.id = v.author_id;

-- A comment on a frame, or an answer to one, which has neither a point nor a state of its own.
CREATE TABLE frame_comments (
    id               TEXT PRIMARY KEY,
    frame_id         TEXT NOT NULL REFERENCES frames (id),
    -- Never an answer itself.
    reply_to         TEXT REFERENCES frame_comments (id),
    -- The version that its author was looking at.
    version          INTEGER NOT NULL,
    -- Where it points at, as fractions of the frame's width and height, so that resizing it moves nothing.
    x                REAL CHECK (x BETWEEN 0 AND 1),
    y                REAL CHECK (y BETWEEN 0 AND 1),
    author_kind      TEXT NOT NULL CHECK (author_kind IN ('user', 'agent')),
    author_id        TEXT NOT NULL REFERENCES actors (id),
    body             TEXT NOT NULL,
    created_at       INTEGER NOT NULL,
    edited_at        INTEGER,
    -- Null while it is open.
    resolved_at      INTEGER,
    resolved_by_kind TEXT CHECK (resolved_by_kind IN ('user', 'agent', 'system')),
    resolved_by_id   TEXT REFERENCES actors (id),
    FOREIGN KEY (frame_id, version) REFERENCES frame_versions (frame_id, number),
    CHECK ((x IS NULL) = (y IS NULL)),
    CHECK ((resolved_at IS NULL) = (resolved_by_kind IS NULL)),
    CHECK (reply_to IS NULL OR (x IS NULL AND resolved_at IS NULL))
) STRICT;
CREATE INDEX frame_comments_by_frame ON frame_comments (frame_id, id) WHERE reply_to IS NULL;
CREATE INDEX frame_comments_open ON frame_comments (frame_id, id) WHERE reply_to IS NULL AND resolved_at IS NULL;
CREATE INDEX frame_comments_by_thread ON frame_comments (reply_to, id) WHERE reply_to IS NOT NULL;

-- Which frames belong to which cards. Set on purpose, as `card_pages` is, and it outlives the archiving of either end.
CREATE TABLE card_frames (
    card_id  TEXT NOT NULL REFERENCES cards (id),
    frame_id TEXT NOT NULL REFERENCES frames (id),
    PRIMARY KEY (card_id, frame_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX card_frames_by_frame ON card_frames (frame_id);

-- A comment on a frame may cite cards too. SQLite changes no CHECK, so the table is made again, with all its rows.
CREATE TABLE card_mentions_with_frames (
    project_id  TEXT NOT NULL,
    -- As the text says it, whether there is such a card or not yet: `page_links` does the same.
    card_key    TEXT NOT NULL,
    -- The card, page or frame where the text is read. For a comment, what it is on.
    place_id    TEXT NOT NULL,
    source_kind TEXT NOT NULL CHECK (source_kind IN ('description', 'comment', 'page', 'frame_comment')),
    -- The card, the comment or the page that has the text.
    source_id   TEXT NOT NULL,
    PRIMARY KEY (project_id, card_key, place_id, source_id)
) STRICT, WITHOUT ROWID;
INSERT INTO card_mentions_with_frames (project_id, card_key, place_id, source_kind, source_id)
SELECT project_id, card_key, place_id, source_kind, source_id FROM card_mentions;
DROP TABLE card_mentions;
ALTER TABLE card_mentions_with_frames RENAME TO card_mentions;
CREATE INDEX card_mentions_by_source ON card_mentions (source_id);
