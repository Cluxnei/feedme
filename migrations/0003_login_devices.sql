-- The browsers that somebody logged in with before: failed logins from elsewhere do not slow these down. It
-- opens nothing by itself. The cookie's SHA-256, as in `sessions`.
CREATE TABLE login_devices (
    token_hash   BLOB PRIMARY KEY,
    user_id      TEXT NOT NULL REFERENCES users (id),
    last_used_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
CREATE INDEX login_devices_by_user ON login_devices (user_id, last_used_at);
