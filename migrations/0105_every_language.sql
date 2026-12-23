-- A workspace can be in any language of the web UI, and no longer in English or Portuguese alone. Which ones there are
-- is for the code to say: the next one is a new `default_columns` and `default_board`, and no change of this table.
DROP TRIGGER board_settings_get_board;
DROP VIEW default_columns;

-- A CHECK goes only with its column, and other tables refer to this one, so it is not made again.
ALTER TABLE workspaces ADD COLUMN any_language TEXT NOT NULL DEFAULT 'pt-BR';
UPDATE workspaces SET any_language = language;
ALTER TABLE workspaces DROP COLUMN language;
ALTER TABLE workspaces RENAME COLUMN any_language TO language;

-- What texts/ has for the board (shell.board) and for the kinds of column (settings.kind_*), with a capital letter.
-- `tests/board.rs` compares them. Portuguese keeps the names it had.
CREATE VIEW default_board (language, name) AS
VALUES ('en', 'Board'),
       ('pt-BR', 'Board'),
       ('es', 'Tablero'),
       ('fr', 'Tableau'),
       ('de', 'Board'),
       ('it', 'Bacheca'),
       ('nl', 'Bord'),
       ('pl', 'Tablica'),
       ('tr', 'Pano'),
       ('ru', 'Доска'),
       ('uk', 'Дошка'),
       ('id', 'Papan'),
       ('vi', 'Bảng'),
       ('hi', 'बोर्ड'),
       ('ar', 'اللوحة'),
       ('ja', 'ボード'),
       ('ko', '보드'),
       ('zh-Hans', '看板'),
       ('zh-Hant', '看板');

CREATE VIEW default_columns (language, position, name, kind) AS
VALUES ('en', 1, 'To do', 'todo'),
       ('en', 2, 'In progress', 'doing'),
       ('en', 3, 'Done', 'done'),
       ('pt-BR', 1, 'A fazer', 'todo'),
       ('pt-BR', 2, 'Em andamento', 'doing'),
       ('pt-BR', 3, 'Feito', 'done'),
       ('es', 1, 'Por hacer', 'todo'),
       ('es', 2, 'En curso', 'doing'),
       ('es', 3, 'Terminado', 'done'),
       ('fr', 1, 'À faire', 'todo'),
       ('fr', 2, 'En cours', 'doing'),
       ('fr', 3, 'Terminé', 'done'),
       ('de', 1, 'Zu erledigen', 'todo'),
       ('de', 2, 'In Arbeit', 'doing'),
       ('de', 3, 'Fertig', 'done'),
       ('it', 1, 'Da fare', 'todo'),
       ('it', 2, 'In corso', 'doing'),
       ('it', 3, 'Fatto', 'done'),
       ('nl', 1, 'Te doen', 'todo'),
       ('nl', 2, 'Bezig', 'doing'),
       ('nl', 3, 'Klaar', 'done'),
       ('pl', 1, 'Do zrobienia', 'todo'),
       ('pl', 2, 'W toku', 'doing'),
       ('pl', 3, 'Gotowe', 'done'),
       ('tr', 1, 'Yapılacak', 'todo'),
       ('tr', 2, 'Devam ediyor', 'doing'),
       ('tr', 3, 'Tamamlandı', 'done'),
       ('ru', 1, 'К выполнению', 'todo'),
       ('ru', 2, 'В работе', 'doing'),
       ('ru', 3, 'Готово', 'done'),
       ('uk', 1, 'До виконання', 'todo'),
       ('uk', 2, 'У роботі', 'doing'),
       ('uk', 3, 'Готово', 'done'),
       ('id', 1, 'Akan dikerjakan', 'todo'),
       ('id', 2, 'Sedang dikerjakan', 'doing'),
       ('id', 3, 'Selesai', 'done'),
       ('vi', 1, 'Cần làm', 'todo'),
       ('vi', 2, 'Đang làm', 'doing'),
       ('vi', 3, 'Đã xong', 'done'),
       ('hi', 1, 'करना है', 'todo'),
       ('hi', 2, 'जारी', 'doing'),
       ('hi', 3, 'पूरा', 'done'),
       ('ar', 1, 'للتنفيذ', 'todo'),
       ('ar', 2, 'قيد التنفيذ', 'doing'),
       ('ar', 3, 'منجزة', 'done'),
       ('ja', 1, '未着手', 'todo'),
       ('ja', 2, '進行中', 'doing'),
       ('ja', 3, '完了', 'done'),
       ('ko', 1, '할 일', 'todo'),
       ('ko', 2, '진행 중', 'doing'),
       ('ko', 3, '완료', 'done'),
       ('zh-Hans', 1, '待办', 'todo'),
       ('zh-Hans', 2, '进行中', 'doing'),
       ('zh-Hans', 3, '已完成', 'done'),
       ('zh-Hant', 1, '待辦', 'todo'),
       ('zh-Hant', 2, '進行中', 'doing'),
       ('zh-Hant', 3, '已完成', 'done');

-- The same trigger, with the board's name from there too.
CREATE TRIGGER board_settings_get_board AFTER INSERT ON board_settings BEGIN
    INSERT INTO boards (id, workspace_id, name, position, created_at)
    SELECT u.id, w.id, d.name, 1, unixepoch() * 1000
    FROM fresh_uuid u, workspaces w JOIN default_board d ON d.language = w.language
    WHERE w.id = new.workspace_id;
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
