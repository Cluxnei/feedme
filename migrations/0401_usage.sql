-- How much each workspace, person, agent and address uses the instance: counts and nothing else, written once a
-- minute from memory, and forgotten after a while (service/usage.rs). Plain ids, as in 0400.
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

-- The bytes of a workspace's cards, comments and pages, with every version, at the hours it had changed.
CREATE TABLE usage_storage (
    workspace_id TEXT NOT NULL,
    hour         INTEGER NOT NULL,
    bytes        INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, hour)
) STRICT, WITHOUT ROWID;
