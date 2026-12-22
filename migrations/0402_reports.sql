-- What people and agents report as abuse, for the instance's admins. A report carries a copy of what it is about,
-- as it was then: the admins judge that, and have no way to look around in the workspace. Plain ids, as in 0400.
CREATE TABLE reports (
    id             TEXT PRIMARY KEY,
    workspace_id   TEXT NOT NULL,
    workspace_slug TEXT NOT NULL,
    reporter_kind  TEXT NOT NULL CHECK (reporter_kind IN ('user', 'agent')),
    reporter_id    TEXT NOT NULL,
    -- A username, or `workspace/agent`. Of the author too.
    reporter_name  TEXT NOT NULL,
    subject_type   TEXT NOT NULL CHECK (subject_type IN ('card', 'comment', 'page', 'file', 'workspace')),
    subject_id     TEXT NOT NULL,
    -- Who wrote it, if it is known.
    author_kind    TEXT CHECK (author_kind IN ('user', 'agent')),
    author_id      TEXT,
    author_name    TEXT,
    -- The copy, emptied some time after the report is dealt with.
    title          TEXT NOT NULL,
    body           TEXT NOT NULL,
    reason         TEXT NOT NULL,
    created_at     INTEGER NOT NULL,
    closed_at      INTEGER,
    -- What was done, for the log.
    outcome        TEXT
) STRICT;
CREATE INDEX reports_open ON reports (id) WHERE closed_at IS NULL;
CREATE INDEX reports_by_reporter ON reports (reporter_id, created_at);
CREATE INDEX reports_by_workspace ON reports (workspace_id, created_at);
