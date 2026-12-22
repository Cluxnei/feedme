-- An archived board keeps its columns and cards, and is out of the lists and of the ready cards.
ALTER TABLE boards ADD COLUMN archived_at INTEGER;
