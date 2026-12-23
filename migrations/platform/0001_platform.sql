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
    -- Of what its boards start with. It is data: the web UI speaks each reader's own. Which ones there are is for the
    -- code to say.
    language   TEXT NOT NULL,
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

-- What `usage` has, added up by day (UTC, whole days since 1970), to say what is usual without reading a month of hours.
-- Kept by the triggers, so that it is what `usage` adds up to, whoever changes that.
CREATE TABLE usage_days (
    kind     TEXT NOT NULL,
    id       TEXT NOT NULL,
    day      INTEGER NOT NULL,
    requests INTEGER NOT NULL,
    writes   INTEGER NOT NULL,
    -- The first hour that is counted in it.
    first    INTEGER NOT NULL,
    -- The last hour with changes, if there was one.
    written  INTEGER,
    -- How many hours are: with the last one, the day goes.
    hours    INTEGER NOT NULL,
    PRIMARY KEY (kind, id, day)
) STRICT, WITHOUT ROWID;

CREATE TRIGGER usage_insert AFTER INSERT ON usage BEGIN
    INSERT INTO usage_days (kind, id, day, requests, writes, first, written, hours)
    VALUES (new.kind, new.id, new.hour / 24, new.requests, new.writes, new.hour, iif(new.writes > 0, new.hour, NULL), 1)
    ON CONFLICT DO UPDATE SET requests = requests + excluded.requests, writes = writes + excluded.writes,
                              first = min(first, excluded.first),
                              written = max(coalesce(written, excluded.written), coalesce(excluded.written, written)),
                              hours = hours + 1;
END;
CREATE TRIGGER usage_update AFTER UPDATE OF requests, writes ON usage BEGIN
    UPDATE usage_days SET requests = requests + new.requests - old.requests, writes = writes + new.writes - old.writes,
                          written = iif(new.writes > old.writes, max(coalesce(written, 0), new.hour), written)
    WHERE kind = new.kind AND id = new.id AND day = new.hour / 24;
END;
-- The oldest hours go first. Those between the one that goes and the next one that counts are quiet ones.
CREATE TRIGGER usage_delete AFTER DELETE ON usage BEGIN
    UPDATE usage_days SET requests = requests - old.requests, writes = writes - old.writes,
                          first = max(first, old.hour + 1), hours = hours - 1
    WHERE kind = old.kind AND id = old.id AND day = old.hour / 24;
    DELETE FROM usage_days
    WHERE kind = old.kind AND id = old.id AND day = old.hour / 24 AND hours = 0;
END;

-- The bytes of a workspace's cards, comments, pages, with every version, and files, at the hours it had changed.
CREATE TABLE usage_storage (
    workspace_id TEXT NOT NULL,
    hour         INTEGER NOT NULL,
    bytes        INTEGER NOT NULL,
    -- The files' part of `bytes`. NULL where it was not measured apart yet.
    files        INTEGER,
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

-- What the server says of its databases to `feedme admin database`, which is another process, and how they
-- grew, to tell when the disk will be full. Counts, sizes and the statements of our own code; nothing that people
-- wrote. Both belong to the instance and refer to nothing.

-- One row, written over every minute. The counts in it are those since the server started.
CREATE TABLE database_status (
    id     INTEGER PRIMARY KEY CHECK (id = 1),
    report TEXT NOT NULL CHECK (json_valid(report))
) STRICT;

CREATE TABLE database_sizes (
    -- `platform.db`, or `workspaces/<id>.db`. `database` is what 1.x had.
    file  TEXT NOT NULL,
    -- Whole days since 1970, in UTC.
    day   INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY (file, day)
) STRICT, WITHOUT ROWID;

-- How agents use the instance, for its admins: counts and nothing else (service/overview/). Never what was asked for
-- or written, nor an address. All of it belongs to the instance and not to a workspace, so ids are plain ones, with no
-- foreign key. `overview::forget` deletes what has the id of a workspace or of an agent.

-- Calls by operation: a tool, a command, or a route of the API.
CREATE TABLE overview_calls (
    -- Whole hours since 1970. After a while the first one of a day has the whole day.
    hour      INTEGER NOT NULL,
    surface   TEXT NOT NULL CHECK (surface IN ('mcp', 'cli', 'api')),
    operation TEXT NOT NULL,
    -- As the client names itself, cleaned and cut. Empty if it does not, 'other' past the bounds.
    client    TEXT NOT NULL,
    version   TEXT NOT NULL,
    outcome   TEXT NOT NULL CHECK (outcome IN ('done', 'refused', 'failed')),
    -- Why it was not done, in words of feedme's own source: `not_found:card`.
    reason    TEXT NOT NULL,
    calls     INTEGER NOT NULL,
    -- Of the answers, in all and of the largest. Only of MCP: the agent pays for those.
    bytes     INTEGER NOT NULL,
    largest   INTEGER NOT NULL,
    PRIMARY KEY (hour, surface, operation, client, version, outcome, reason)
) STRICT, WITHOUT ROWID;

-- How many calls took how long, in milliseconds: each less than its column says and not less than the one before.
CREATE TABLE overview_times (
    hour       INTEGER NOT NULL,
    surface    TEXT NOT NULL,
    operation  TEXT NOT NULL,
    under_1    INTEGER NOT NULL,
    under_2    INTEGER NOT NULL,
    under_5    INTEGER NOT NULL,
    under_10   INTEGER NOT NULL,
    under_20   INTEGER NOT NULL,
    under_50   INTEGER NOT NULL,
    under_100  INTEGER NOT NULL,
    under_200  INTEGER NOT NULL,
    under_500  INTEGER NOT NULL,
    under_1000 INTEGER NOT NULL,
    under_2000 INTEGER NOT NULL,
    under_5000 INTEGER NOT NULL,
    longer     INTEGER NOT NULL,
    PRIMARY KEY (hour, surface, operation)
) STRICT, WITHOUT ROWID;

-- What each agent was refused, to find who is in trouble. What it did well is only in `usage`.
CREATE TABLE overview_agent_refusals (
    hour         INTEGER NOT NULL,
    agent_id     TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    surface      TEXT NOT NULL,
    operation    TEXT NOT NULL,
    reason       TEXT NOT NULL,
    calls        INTEGER NOT NULL,
    PRIMARY KEY (hour, agent_id, surface, operation, reason)
) STRICT, WITHOUT ROWID;

-- The clients of each agent. MCP is stateless, so this is also what says who calls after `initialize`.
CREATE TABLE overview_agent_clients (
    agent_id     TEXT NOT NULL,
    surface      TEXT NOT NULL,
    client       TEXT NOT NULL,
    version      TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    first_hour   INTEGER NOT NULL,
    last_hour    INTEGER NOT NULL,
    PRIMARY KEY (agent_id, surface, client, version)
) STRICT, WITHOUT ROWID;

-- How far each new agent got: the hour of each step, NULL before it.
CREATE TABLE overview_agent_steps (
    agent_id     TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL,
    created      INTEGER NOT NULL,
    connected    INTEGER,
    claimed      INTEGER,
    completed    INTEGER
) STRICT, WITHOUT ROWID;

-- What happened to the cards of a workspace on a day, and to how many. Never who did it.
CREATE TABLE overview_work (
    workspace_id TEXT NOT NULL,
    -- Whole days since 1970, UTC.
    day          INTEGER NOT NULL,
    -- 'created', 'claimed', 'completed', 'expired', or how long one took from its claim: 'took_under_15' (minutes).
    what         TEXT NOT NULL,
    cards        INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, day, what)
) STRICT, WITHOUT ROWID;

-- Numbers of the whole instance, one for each day: who was active, new agents and how far they got, bytes.
CREATE TABLE overview_days (
    day   INTEGER NOT NULL,
    name  TEXT NOT NULL,
    value INTEGER NOT NULL,
    PRIMARY KEY (day, name)
) STRICT, WITHOUT ROWID;

-- The last event of each workspace that is in the counts of work and steps: an id of its own file.
CREATE TABLE overview_read (
    workspace_id TEXT PRIMARY KEY,
    event_id     INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- Files that were refused, for the instance's admins. Of the instance and not of a workspace: plain ids.

-- How many and why, and nothing about what they were.
CREATE TABLE file_refusals (
    -- Whole days since 1970.
    day    INTEGER NOT NULL,
    reason TEXT NOT NULL,
    count  INTEGER NOT NULL,
    PRIMARY KEY (day, reason)
) STRICT, WITHOUT ROWID;

-- What the antivirus found, and who attached it: an account that sends malware is likely not its owner's any more.
-- Never the file's name, nor its bytes.
CREATE TABLE infected_files (
    id             TEXT PRIMARY KEY,
    workspace_id   TEXT NOT NULL,
    workspace_slug TEXT NOT NULL,
    -- Of the file, if it was attached already when it was found.
    attachment_id  TEXT,
    author_kind    TEXT NOT NULL CHECK (author_kind IN ('user', 'agent')),
    author_id      TEXT NOT NULL,
    -- A username, or `workspace/agent`.
    author_name    TEXT NOT NULL,
    type           TEXT NOT NULL,
    size           INTEGER NOT NULL,
    sha256         TEXT NOT NULL,
    -- What the antivirus calls it.
    signature      TEXT NOT NULL,
    created_at     INTEGER NOT NULL
) STRICT;
