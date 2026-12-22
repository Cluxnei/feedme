-- Who wrote a card's description last, and when. Cards from before learn it from their events.
ALTER TABLE cards ADD COLUMN description_by_kind TEXT CHECK (description_by_kind IN ('user', 'agent', 'system'));
ALTER TABLE cards ADD COLUMN description_by_id TEXT;
ALTER TABLE cards ADD COLUMN description_at INTEGER;
UPDATE cards SET (description_by_kind, description_by_id, description_at) = (
    SELECT e.actor_kind, e.actor_id, e.created_at FROM events e
    WHERE e.workspace_id = cards.workspace_id AND e.subject_type = 'card' AND e.subject_id = cards.id
      AND (e.verb = 'created'
           OR (e.verb = 'updated' AND json_type(e.payload, '$.changes.description') IS NOT NULL))
    ORDER BY e.id DESC LIMIT 1);

-- A comment is an entry of the search index of its own, no longer a part of its card's.
UPDATE search_entries SET body = (
    SELECT c.description || char(10, 10)
           || coalesce((SELECT group_concat(value, ' ') FROM json_each(c.labels)), '')
    FROM cards c WHERE c.id = search_entries.subject_id)
WHERE kind = 'card' AND subject_id IN (SELECT card_id FROM card_comments);
INSERT INTO search_entries (workspace_id, kind, subject_id, title, body, updated_at)
SELECT c.workspace_id, 'comment', cc.id, '', cc.body, coalesce(cc.edited_at, cc.created_at)
FROM card_comments cc JOIN cards c ON c.id = cc.card_id;
