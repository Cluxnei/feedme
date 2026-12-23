-- What the server says of its database to `feedme admin database`, which is another process, and how the database
-- grew, to tell when the disk will be full. Counts, sizes and the statements of our own code; nothing that people
-- wrote. Both belong to the instance and refer to nothing.

-- One row, written over every few minutes. The counts in it are those since the server started.
CREATE TABLE database_status (
    id     INTEGER PRIMARY KEY CHECK (id = 1),
    report TEXT NOT NULL CHECK (json_valid(report))
) STRICT;

CREATE TABLE database_sizes (
    file  TEXT NOT NULL,
    -- Whole days since 1970, in UTC.
    day   INTEGER NOT NULL,
    bytes INTEGER NOT NULL,
    PRIMARY KEY (file, day)
) STRICT, WITHOUT ROWID;
