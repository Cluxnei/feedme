-- For service/analytics.rs: who did what, and when, out of the index alone. The other indexes of `events` begin with
-- whom or what an event is about, and counting through them reads the log in no order at all: seconds, where there
-- are many. Only what is counted, and what the columns were called: the last two verbs are of `column`, for a card
-- that was moved says only the name of the column.
CREATE INDEX events_counted ON events (project_id, subject_type, verb, created_at, actor_id, subject_id)
WHERE verb IN ('created', 'commented', 'edited', 'restored', 'moved', 'completed', 'renamed', 'deleted');
