-- What the instance's admins do about abuse. About accounts, not content: subjects are plain ids, with no
-- foreign key, so that these tables can live apart from the workspaces.

-- One row for each time that somebody was stopped. Whether it holds is judged by the clock: nobody lifted it
-- (`lifted_at`) and its end, if it has one, is still to come. A change to one lifts it and adds another.
CREATE TABLE suspensions (
    id           TEXT PRIMARY KEY,
    subject_type TEXT NOT NULL CHECK (subject_type IN ('user', 'agent', 'workspace')),
    subject_id   TEXT NOT NULL,
    -- As it was called then: a username, `workspace/agent`, or a slug.
    subject_name TEXT NOT NULL,
    -- Of a person, and without an end: also keeps the username from being used again.
    ban          INTEGER NOT NULL CHECK (ban IN (0, 1)),
    -- For who is suspended to read.
    reason       TEXT NOT NULL,
    -- For the instance's admins only.
    note         TEXT,
    created_at   INTEGER NOT NULL,
    until        INTEGER,
    lifted_at    INTEGER,
    CHECK (NOT ban OR (subject_type = 'user' AND until IS NULL))
) STRICT;
CREATE UNIQUE INDEX suspensions_standing ON suspensions (subject_type, subject_id) WHERE lifted_at IS NULL;
CREATE INDEX suspensions_by_subject ON suspensions (subject_type, subject_id, created_at);
CREATE INDEX suspensions_bans ON suspensions (subject_name) WHERE ban AND lifted_at IS NULL;

-- Who did what to whom, when and why. Append-only, like the events, which are the workspaces'.
CREATE TABLE audit (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    -- `system` is the operator at the command line who did not say which admin they are.
    actor_kind   TEXT NOT NULL CHECK (actor_kind IN ('user', 'system')),
    actor_id     TEXT,
    actor_name   TEXT NOT NULL,
    -- At the command line, `actor_*` is who the operator said they were.
    via          TEXT NOT NULL CHECK (via IN ('cli', 'web')),
    action       TEXT NOT NULL,
    subject_type TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    subject_name TEXT NOT NULL,
    reason       TEXT NOT NULL,
    details      TEXT NOT NULL CHECK (json_valid(details)),
    created_at   INTEGER NOT NULL
) STRICT;
CREATE INDEX audit_by_subject ON audit (subject_type, subject_id, id);

CREATE TRIGGER audit_no_update BEFORE UPDATE ON audit
BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
CREATE TRIGGER audit_no_delete BEFORE DELETE ON audit
BEGIN SELECT RAISE(ABORT, 'the audit log is append-only'); END;
