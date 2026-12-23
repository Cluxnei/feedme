-- How agents use the instance, for its admins: counts and nothing else (service/overview/). Never what was asked for
-- or written, nor an address. All of it belongs to the instance and not to a workspace, so ids are plain ones, with no
-- foreign key, as in 0400. `overview::forget` deletes what has the id of a workspace or of an agent.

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

-- The last event of each workspace that is in the counts of work and steps.
CREATE TABLE overview_read (
    workspace_id TEXT PRIMARY KEY,
    event_id     INTEGER NOT NULL
) STRICT, WITHOUT ROWID;

-- The files' part of `bytes`. NULL where it was not measured apart yet.
ALTER TABLE usage_storage ADD COLUMN files INTEGER;
