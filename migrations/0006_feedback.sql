-- Feedback sent from the sidebar: bugs, feature requests, anything else.
-- Only administrators read it. Kept (anonymous) when its sender is deleted.
CREATE TABLE feedback (
    id          INTEGER PRIMARY KEY,
    user_id     INTEGER REFERENCES users (id) ON DELETE SET NULL,
    kind        TEXT NOT NULL CHECK (kind IN ('bug', 'feature', 'other')),
    message     TEXT NOT NULL,
    details     TEXT,                   -- JSON object the sender chose to include
    created_at  INTEGER NOT NULL,       -- unix seconds
    resolved_at INTEGER,
    resolution  TEXT CHECK (resolution IN ('done', 'dismissed'))
);
CREATE INDEX feedback_open ON feedback (resolved_at, created_at);
CREATE INDEX feedback_user_ts ON feedback (user_id, created_at);
