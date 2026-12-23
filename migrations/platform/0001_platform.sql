-- platform.db: who there is and what they may do, which workspaces there are, and what the instance's admins do. No
-- content, so nothing here says what a workspace has in it.
--
-- Ids are UUIDv7 text (they sort by creation time). Timestamps are Unix milliseconds.

CREATE TABLE users (
    id            TEXT PRIMARY KEY,
    username      TEXT NOT NULL UNIQUE,
    display_name  TEXT NOT NULL,
    password_hash TEXT NOT NULL,
    -- Instance admins create workspaces and users. It grants no access inside a workspace.
    is_admin      INTEGER NOT NULL DEFAULT 0 CHECK (is_admin IN (0, 1)),
    created_at    INTEGER NOT NULL
) STRICT;

-- Each has its content in workspaces/<id>.db. By id, so that a new slug moves no file.
CREATE TABLE workspaces (
    id         TEXT PRIMARY KEY,
    slug       TEXT NOT NULL UNIQUE,
    name       TEXT NOT NULL,
    -- Of what its boards start with. It is data: the web UI speaks each reader's own.
    language   TEXT NOT NULL CHECK (language IN ('en', 'pt-BR')),
    -- `creating` until its file is there: nobody sees it before.
    state      TEXT NOT NULL CHECK (state IN ('creating', 'active')),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE memberships (
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    user_id      TEXT NOT NULL REFERENCES users (id),
    role         TEXT NOT NULL CHECK (role IN ('admin', 'member', 'viewer')),
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, user_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX memberships_by_user ON memberships (user_id);

CREATE TABLE agents (
    id             TEXT PRIMARY KEY,
    workspace_id   TEXT NOT NULL REFERENCES workspaces (id),
    name           TEXT NOT NULL,
    role           TEXT NOT NULL CHECK (role IN ('admin', 'member', 'viewer')),
    -- The human accountable for the agent. An agent created by an agent inherits its creator's.
    created_by     TEXT NOT NULL REFERENCES users (id),
    created_at     INTEGER NOT NULL,
    deactivated_at INTEGER,
    UNIQUE (workspace_id, name)
) STRICT;

CREATE TABLE agent_tokens (
    id           TEXT PRIMARY KEY,
    agent_id     TEXT NOT NULL REFERENCES agents (id),
    label        TEXT NOT NULL,
    -- SHA-256 of the token. Tokens carry 256 random bits, so a fast hash is enough.
    token_hash   BLOB NOT NULL UNIQUE,
    -- The first characters of the token, to tell tokens apart.
    prefix       TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    revoked_at   INTEGER,
    -- When it last came with a request, to within a minute. NULL: never.
    last_used_at INTEGER
) STRICT;
CREATE INDEX agent_tokens_by_agent ON agent_tokens (agent_id);

-- One-time codes that become a token of the agent. A row is deleted when its code is used.
CREATE TABLE agent_codes (
    -- SHA-256 of the code, which carries 128 random bits.
    code_hash  BLOB PRIMARY KEY,
    agent_id   TEXT NOT NULL REFERENCES agents (id),
    -- Who made it. The code is worth nothing once they may no longer create tokens.
    actor_kind TEXT NOT NULL CHECK (actor_kind IN ('user', 'agent')),
    actor_id   TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX agent_codes_by_agent ON agent_codes (agent_id);

CREATE TABLE sessions (
    token_hash BLOB PRIMARY KEY,
    user_id    TEXT NOT NULL REFERENCES users (id),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX sessions_by_user ON sessions (user_id);

-- The browsers that somebody logged in with before: failed logins from elsewhere do not slow these down. It
-- opens nothing by itself. The cookie's SHA-256, as in `sessions`.
CREATE TABLE login_devices (
    token_hash   BLOB PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users (id),
    last_used_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX login_devices_by_user ON login_devices (user_id, last_used_at);

-- What happened to accounts, which is no workspace's to read. Append-only.
CREATE TABLE account_events (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    actor_kind   TEXT NOT NULL CHECK (actor_kind IN ('user', 'agent', 'system')),
    actor_id     TEXT,
    verb         TEXT NOT NULL,
    subject_type TEXT NOT NULL,
    subject_id   TEXT NOT NULL,
    payload      TEXT NOT NULL CHECK (json_valid(payload)),
    created_at   INTEGER NOT NULL
) STRICT;
CREATE TRIGGER account_events_no_update BEFORE UPDATE ON account_events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;
CREATE TRIGGER account_events_no_delete BEFORE DELETE ON account_events
BEGIN SELECT RAISE(ABORT, 'events are append-only'); END;

-- What a decision taken here still has to do in a workspace's file (service/tasks.rs). A row is written with the
-- decision and deleted once it is done there.
CREATE TABLE tasks (
    -- The order in which a workspace's are done.
    number       INTEGER PRIMARY KEY AUTOINCREMENT,
    -- What the file remembers, so that none is done twice. Not the number, which a restored database counts again.
    id           TEXT NOT NULL UNIQUE,
    workspace_id TEXT NOT NULL REFERENCES workspaces (id),
    work         TEXT NOT NULL CHECK (json_valid(work)),
    created_at   INTEGER NOT NULL,
    attempts     INTEGER NOT NULL DEFAULT 0,
    retry_at     INTEGER NOT NULL DEFAULT 0,
    last_error   TEXT
) STRICT;
CREATE INDEX tasks_by_workspace ON tasks (workspace_id, number);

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

-- How much each workspace, person, agent and address uses the instance: counts and nothing else, written once a
-- minute from memory, and forgotten after a while (service/usage.rs). Plain ids: what they are of may be gone.
CREATE TABLE usage (
    -- Whole hours since 1970.
    hour     INTEGER NOT NULL,
    kind     TEXT NOT NULL CHECK (kind IN ('user', 'agent', 'workspace', 'address')),
    id       TEXT NOT NULL,
    requests INTEGER NOT NULL,
    -- Changes, one for each event.
    writes   INTEGER NOT NULL,
    -- Logins, tokens and sessions that were not accepted.
    refused  INTEGER NOT NULL,
    -- Requests answered 429.
    limited  INTEGER NOT NULL,
    PRIMARY KEY (hour, kind, id)
) STRICT, WITHOUT ROWID;
-- Addresses are forgotten before the rest, by the one writer, every minute.
CREATE INDEX usage_addresses ON usage (hour) WHERE kind = 'address';

-- The bytes of a workspace's cards, comments and pages, with every version, at the hours it had changed.
CREATE TABLE usage_storage (
    workspace_id TEXT NOT NULL,
    hour         INTEGER NOT NULL,
    bytes        INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, hour)
) STRICT, WITHOUT ROWID;

-- What people and agents report as abuse, for the instance's admins. A report carries a copy of what it is about,
-- as it was then: the admins judge that, and have no way to look around in the workspace. Plain ids, as above.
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

-- What the instance has to remember about itself, such as the database of 1.x that it was made from (src/split).
CREATE TABLE settings (
    name  TEXT PRIMARY KEY,
    value TEXT NOT NULL CHECK (json_valid(value))
) STRICT, WITHOUT ROWID;
