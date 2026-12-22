-- The language of what a workspace's boards start with. It is data: the web UI speaks each reader's own.
-- The workspaces there were got Portuguese columns; a new one always says its language.
ALTER TABLE workspaces ADD COLUMN language TEXT NOT NULL DEFAULT 'pt-BR' CHECK (language IN ('en', 'pt-BR'));

-- The columns of a new board, for the trigger below and for `boards::create`.
CREATE VIEW default_columns (language, position, name, kind) AS
VALUES ('en', 1, 'To do', 'todo'),
       ('en', 2, 'In progress', 'doing'),
       ('en', 3, 'Done', 'done'),
       ('pt-BR', 1, 'A fazer', 'todo'),
       ('pt-BR', 2, 'Em andamento', 'doing'),
       ('pt-BR', 3, 'Feito', 'done');

-- The same trigger, with the names from there. One insert for each column: `fresh_uuid` has one row.
DROP TRIGGER board_settings_get_board;
CREATE TRIGGER board_settings_get_board AFTER INSERT ON board_settings BEGIN
    INSERT INTO boards (id, workspace_id, name, position, created_at)
    SELECT id, new.workspace_id, 'Board', 1, unixepoch() * 1000 FROM fresh_uuid;
    INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
    SELECT u.id, b.id, d.name, d.kind, d.position, b.created_at
    FROM fresh_uuid u, boards b JOIN workspaces w ON w.id = b.workspace_id
    JOIN default_columns d ON d.language = w.language AND d.position = 1
    WHERE b.workspace_id = new.workspace_id;
    INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
    SELECT u.id, b.id, d.name, d.kind, d.position, b.created_at
    FROM fresh_uuid u, boards b JOIN workspaces w ON w.id = b.workspace_id
    JOIN default_columns d ON d.language = w.language AND d.position = 2
    WHERE b.workspace_id = new.workspace_id;
    INSERT INTO board_columns (id, board_id, name, kind, position, created_at)
    SELECT u.id, b.id, d.name, d.kind, d.position, b.created_at
    FROM fresh_uuid u, boards b JOIN workspaces w ON w.id = b.workspace_id
    JOIN default_columns d ON d.language = w.language AND d.position = 3
    WHERE b.workspace_id = new.workspace_id;
END;
