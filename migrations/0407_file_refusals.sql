-- Files that were refused, for the instance's admins. Of the instance and not of a workspace: plain ids, as in 0400.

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
