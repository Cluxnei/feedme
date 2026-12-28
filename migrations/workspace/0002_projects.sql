-- A workspace has one project or more, each with its boards, its wiki and the prefix of its cards' keys.
--
-- `project_id` is therefore two things. In `boards`, `pages` and `board_settings` it is the project. In every other table
-- it is the workspace, as it was everywhere: what is found there is the whole workspace's, and stays unique in it (the
-- key of a card, the names of a page). The name stays, because what people have installed asks for it: deploy/bin/sqlite-tool.py
-- reads that of `attachments`. The project of a card is that of its board, and of anything else that of its card or page.
--
-- What a workspace has becomes its first project, which has the workspace's id. So no row there is changes, and
-- however large the file is, this takes no longer.

CREATE TABLE projects (
    id          TEXT PRIMARY KEY,
    -- Null in the first one until somebody changes it: what the workspace is called, which platform.db knows.
    name        TEXT,
    slug        TEXT UNIQUE,
    -- Orders them. Never the same twice.
    position    INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    -- Its boards and pages are archived while it is, and say nothing of it themselves. So bringing it back brings back
    -- what was there, and no more.
    archived_at INTEGER
) STRICT;

-- Whose each prefix is: the project that has it now, or that has made cards with it. Numbers only grow within a project,
-- so while no two of them share a prefix, no key is ever made twice, wherever its cards went since.
CREATE TABLE card_prefixes (
    prefix     TEXT PRIMARY KEY,
    project_id TEXT NOT NULL REFERENCES projects (id)
) STRICT, WITHOUT ROWID;

-- A new file has no `meta` yet, and gets its first project with the rest (service/projects.rs).
INSERT INTO projects (id, position, created_at)
SELECT workspace_id, 1, coalesce((SELECT min(created_at) FROM boards), 0) FROM meta;

INSERT INTO card_prefixes (prefix, project_id)
SELECT prefix, workspace_id FROM meta, (
    SELECT card_prefix AS prefix FROM board_settings
    UNION SELECT substr(key, 1, instr(key, '-') - 1) FROM cards);
