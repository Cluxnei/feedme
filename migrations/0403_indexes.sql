-- What a large workspace is slow without.

-- A subject by its id alone, which is all that whoever asks for its history gives. Ids are unique across types.
DROP INDEX events_by_subject;
CREATE INDEX events_by_subject ON events (workspace_id, subject_id, id);

-- To count the cards of a column, as every page of the board and every change to it does, without reading them.
CREATE INDEX cards_by_archiving ON cards (column_id, archived_at);

-- Addresses are forgotten before the rest, by the one writer, every minute.
CREATE INDEX usage_addresses ON usage (hour) WHERE kind = 'address';
