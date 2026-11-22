-- Usage ledger: one row per reply that reached the model. Kept when chats are
-- deleted (so deleting a chat does not reset usage); removed with the user.
CREATE TABLE usage_events (
    id                INTEGER PRIMARY KEY,
    user_id           INTEGER NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    ts                INTEGER NOT NULL,        -- unix seconds
    prompt_tokens     INTEGER NOT NULL DEFAULT 0,
    completion_tokens INTEGER NOT NULL DEFAULT 0,
    model             TEXT
);
CREATE INDEX usage_events_user_ts ON usage_events (user_id, ts);

-- Replies stored before this migration count as usage too.
INSERT INTO usage_events (user_id, ts, prompt_tokens, completion_tokens, model)
SELECT c.user_id, m.created_at, COALESCE(m.prompt_tokens, 0), COALESCE(m.completion_tokens, 0), m.model
FROM messages m JOIN conversations c ON c.id = m.conversation_id
WHERE m.role = 'assistant' AND m.status IN ('done', 'stopped');

-- Usage limits. The row with user_id NULL is the default for every user;
-- a row with a user_id overrides it for that user. NULL fields: no limit
-- (default row) or "use the default" (user row). Admins are never limited.
CREATE TABLE limit_profiles (
    id                INTEGER PRIMARY KEY,
    user_id           INTEGER UNIQUE REFERENCES users (id) ON DELETE CASCADE,
    unlimited         INTEGER NOT NULL DEFAULT 0,   -- user rows only: ignore every limit
    hour_tokens       INTEGER,
    day_tokens        INTEGER,
    week_tokens       INTEGER,
    month_tokens      INTEGER,                      -- rolling 30 days
    hour_messages     INTEGER,
    day_messages      INTEGER,
    week_messages     INTEGER,
    month_messages    INTEGER,
    max_output_tokens INTEGER                       -- passed to the model as max_tokens
);
CREATE UNIQUE INDEX limit_profiles_one_default ON limit_profiles ((user_id IS NULL)) WHERE user_id IS NULL;
INSERT INTO limit_profiles (user_id) VALUES (NULL);
