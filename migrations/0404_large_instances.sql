-- What a workspace of ten thousand cards, and an instance of a thousand workspaces, are slow without.

-- As before to count the cards of a column, and now with them in the order in which `claim` hands them out: it looks
-- for the next one while it holds the only writer.
DROP INDEX cards_by_archiving;
CREATE INDEX cards_by_archiving ON cards (column_id, archived_at, priority DESC, position);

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

INSERT INTO usage_days (kind, id, day, requests, writes, first, written, hours)
SELECT kind, id, hour / 24, sum(requests), sum(writes), min(hour), max(iif(writes > 0, hour, NULL)), count(*)
FROM usage GROUP BY kind, id, hour / 24;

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
