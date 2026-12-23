-- The search index of words as service::search folds them, so that other spellings of a word find it, and a word
-- inside a sentence in Chinese or Japanese. It has no texts of its own, and no tokenizer of ours: any SQLite from 3.43
-- can check and copy the file. `ascii` splits at the spaces that service::search writes, and leaves everything else
-- alone.
CREATE VIRTUAL TABLE search_words USING fts5 (
    title, body,
    -- What a text says without showing it: where its links lead.
    unseen,
    content = '', contentless_delete = 1,
    tokenize = 'ascii', prefix = '2 3'
);

-- Entries whose words are not in search_words yet. The server adds them little by little (search::catch_up), and until
-- then finds these in search_fts, the index of before, which is emptied after the last. A migration that changes
-- entries, or a change of how words are folded, puts them here.
CREATE TABLE search_pending (
    id INTEGER PRIMARY KEY
) STRICT;
INSERT INTO search_pending (id) SELECT id FROM search_entries;

DROP TRIGGER search_entries_insert;
DROP TRIGGER search_entries_update;
DROP TRIGGER search_entries_delete;
CREATE TRIGGER search_entries_delete AFTER DELETE ON search_entries BEGIN
    DELETE FROM search_words WHERE rowid = old.id;
    DELETE FROM search_pending WHERE id = old.id;
END;
