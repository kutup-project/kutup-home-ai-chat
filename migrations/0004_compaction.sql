-- Prompt + completion tokens of the last model round of a reply: the size of the
-- context the model actually saw (the base for deciding when to compact).
ALTER TABLE messages ADD COLUMN context_tokens INTEGER;

-- Consecutive failed automatic compactions; at 3, auto-compaction pauses until a
-- manual compaction succeeds.
ALTER TABLE conversations ADD COLUMN compact_failures INTEGER NOT NULL DEFAULT 0;

-- Summaries of the older part of a conversation. The newest row is in effect:
-- the model gets its summary plus the messages after `upto_message_id`.
-- The original messages are never deleted.
CREATE TABLE compactions (
    id              INTEGER PRIMARY KEY,
    conversation_id INTEGER NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    upto_message_id INTEGER NOT NULL,        -- last message folded into the summary
    summary         TEXT    NOT NULL,
    tokens_before   INTEGER NOT NULL,        -- estimated context before
    tokens_after    INTEGER NOT NULL,        -- estimated context after
    auto            INTEGER NOT NULL,        -- 1 = automatic, 0 = manual
    created_at      INTEGER NOT NULL
);
CREATE INDEX compactions_conversation ON compactions (conversation_id, id);
