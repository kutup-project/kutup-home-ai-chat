-- Phase 2: Projects (grouped chats with shared instructions and shared knowledge files).

CREATE TABLE projects (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    public_id    TEXT    NOT NULL UNIQUE,
    user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name         TEXT    NOT NULL,
    instructions TEXT,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
);

CREATE INDEX idx_projects_user ON projects(user_id, updated_at DESC);

ALTER TABLE conversations ADD COLUMN project_id INTEGER REFERENCES projects(id) ON DELETE SET NULL;
CREATE INDEX idx_conversations_project ON conversations(project_id, updated_at DESC);

CREATE TABLE project_files (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    public_id       TEXT    NOT NULL UNIQUE,
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    project_id      INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name            TEXT    NOT NULL,
    mime_type       TEXT    NOT NULL,
    size_bytes      INTEGER NOT NULL,
    sha256          TEXT    NOT NULL,
    storage_relpath TEXT    NOT NULL,
    extracted_text  TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(project_id, name)
);

CREATE INDEX idx_project_files_project ON project_files(project_id, name);

CREATE VIRTUAL TABLE project_file_text_fts USING fts5(
    file_id UNINDEXED,
    project_id UNINDEXED,
    name,
    content,
    tokenize='unicode61'
);
