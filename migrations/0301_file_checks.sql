-- What is known to say against an attached file (service/attachments/rules.rs). Content of the workspace.

-- A list of codes: `["macros","embedded"]`.
ALTER TABLE attachments ADD COLUMN marks TEXT NOT NULL DEFAULT '[]' CHECK (json_valid(marks));
-- The version of the checks that said so. 0 is from before there were any: those are looked at little by little.
ALTER TABLE attachments ADD COLUMN checked INTEGER NOT NULL DEFAULT 0;
-- What the antivirus said. Null if it was never asked. Until it says of one that waits that it is clean, and always
-- of one that is infected, nobody gets its bytes.
ALTER TABLE attachments ADD COLUMN scan TEXT CHECK (scan IN ('waiting', 'clean', 'infected'));
CREATE INDEX attachments_to_check ON attachments (checked, id);
CREATE INDEX attachments_to_scan ON attachments (id) WHERE scan IS NULL OR scan = 'waiting';
-- To find every copy of a file that an instance's admin removes.
CREATE INDEX attachments_by_content ON attachments (sha256);
