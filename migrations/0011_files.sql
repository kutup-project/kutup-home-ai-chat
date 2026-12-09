-- Phase 1: chat files, immutable versions, FTS5 search index, and message attachments.

CREATE TABLE files (
    id              INTEGER PRIMARY KEY,
    public_id       TEXT    NOT NULL UNIQUE,
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    conversation_id INTEGER NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    name            TEXT    NOT NULL,
    mime_type       TEXT    NOT NULL,
    current_version INTEGER NOT NULL DEFAULT 1,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(conversation_id, name)
);

CREATE INDEX files_conv_idx ON files(conversation_id, updated_at DESC);
CREATE INDEX files_user_idx ON files(user_id);

CREATE TABLE file_versions (
    id              INTEGER PRIMARY KEY,
    file_id         INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    version         INTEGER NOT NULL,
    size_bytes      INTEGER NOT NULL,
    sha256          TEXT    NOT NULL,
    storage_relpath TEXT    NOT NULL,
    source          TEXT    NOT NULL CHECK (source IN ('upload', 'assistant', 'sandbox')),
    extracted_text  TEXT,
    created_at      INTEGER NOT NULL,
    UNIQUE(file_id, version)
);

CREATE INDEX file_versions_file_idx ON file_versions(file_id, version DESC);

CREATE VIRTUAL TABLE file_text_fts USING fts5(
    file_id UNINDEXED,
    conversation_id UNINDEXED,
    version UNINDEXED,
    name,
    content,
    tokenize = 'unicode61'
);

CREATE TABLE message_files (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    file_id    INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    version    INTEGER NOT NULL,
    PRIMARY KEY (message_id, file_id)
);

CREATE INDEX message_files_file_idx ON message_files(file_id);
