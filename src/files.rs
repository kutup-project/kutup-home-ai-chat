//! Chat file storage, immutable versioning, FTS5 search, document text extraction,
//! and built-in model file tools (`list_files`, `read_file`, `search_files`,
//! `write_file`, `edit_file`).
//!
//! Storage goes through the [`FileStore`] trait so a future Kutup Home Drive backend
//! plugs into the same interface without changing API routes or tools.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use base64::Engine as _;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use tracing::warn;

use crate::config::Files as FilesConfig;
use crate::error::{ApiError, ApiResult};
use crate::now;
use crate::tools::{Outcome, ToolStep};

/// Built-in file tool names (always offered when `[files]` is configured).
pub const TOOL_NAMES: [&str; 5] = [
    "list_files",
    "read_file",
    "search_files",
    "write_file",
    "edit_file",
];

/// Maximum UTF-8 bytes of extracted text stored in SQLite/FTS5 per file version.
const MAX_EXTRACTED_BYTES: usize = 2 * 1024 * 1024;
/// Maximum characters returned by one `read_file` tool call.
const MAX_READ_CHARS: usize = 24_000;
/// Files at or below this size (chars) are inlined into the user turn that attaches them.
const INLINE_TEXT_CHARS: usize = 2_000;

/// Storage backend abstraction (`folder` now; `drive` in Phase 4).
pub trait FileStore: Send + Sync {
    fn put(&self, relpath: &str, bytes: &[u8]) -> Result<()>;
    fn get(&self, relpath: &str) -> Result<Vec<u8>>;
    fn delete_prefix(&self, rel_prefix: &str) -> Result<()>;
}

/// Plain-folder storage backend: immutable version blobs under `root`.
pub struct FolderStore {
    root: PathBuf,
}

impl FolderStore {
    pub fn new(root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&root)
            .with_context(|| format!("could not create files directory {}", root.display()))?;
        Ok(Self { root })
    }

    fn resolve(&self, rel: &str) -> Result<PathBuf> {
        if rel.is_empty()
            || rel.starts_with('/')
            || rel.contains("..")
            || rel.contains('\\')
            || rel.contains('\0')
        {
            anyhow::bail!("invalid storage path");
        }
        Ok(self.root.join(rel))
    }
}

impl FileStore for FolderStore {
    fn put(&self, relpath: &str, bytes: &[u8]) -> Result<()> {
        let dest = self.resolve(relpath)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = dest.with_extension("tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &dest)?;
        Ok(())
    }

    fn get(&self, relpath: &str) -> Result<Vec<u8>> {
        let path = self.resolve(relpath)?;
        Ok(std::fs::read(&path)?)
    }

    fn delete_prefix(&self, rel_prefix: &str) -> Result<()> {
        let path = self.resolve(rel_prefix)?;
        if path.is_dir() {
            std::fs::remove_dir_all(&path)?;
        } else if path.exists() {
            std::fs::remove_file(&path)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct FileSummary {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub version: i64,
    pub size_bytes: i64,
    pub source: String,
    pub is_text: bool,
    pub is_image: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileVersionInfo {
    pub version: i64,
    pub size_bytes: i64,
    pub sha256: String,
    pub source: String,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct PromptAttachment {
    pub name: String,
    pub mime_type: String,
    pub version: i64,
    pub size_bytes: i64,
    pub image_data_url: Option<String>,
    pub inline_text: Option<String>,
    pub total_lines: Option<usize>,
}

#[derive(Clone)]
pub struct FileService {
    cfg: FilesConfig,
    pool: SqlitePool,
    store: Arc<dyn FileStore>,
}

impl FileService {
    pub fn from_config(cfg: &FilesConfig, pool: SqlitePool) -> Result<Option<Arc<Self>>> {
        let Some(dir) = &cfg.dir else {
            return Ok(None);
        };
        let store: Arc<dyn FileStore> = Arc::new(FolderStore::new(dir.clone())?);
        Ok(Some(Arc::new(Self {
            cfg: cfg.clone(),
            pool,
            store,
        })))
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn check_quotas(&self, user_id: i64, size: usize) -> ApiResult<()> {
        if size > self.cfg.max_file_bytes {
            return Err(
                ApiError::bad("file_too_large", "file exceeds the maximum allowed size")
                    .param("max", self.cfg.max_file_bytes as i64),
            );
        }
        let used = self.user_used_bytes(user_id).await?;
        if used.saturating_add(size as u64) > self.cfg.max_user_bytes {
            return Err(ApiError::bad(
                "file_quota_exceeded",
                "user file storage quota exceeded",
            ));
        }
        let total = self.total_used_bytes().await?;
        if total.saturating_add(size as u64) > self.cfg.max_total_bytes {
            return Err(ApiError::bad(
                "file_app_quota_exceeded",
                "application file storage quota exceeded",
            ));
        }
        Ok(())
    }

    pub fn put_blob(&self, rel: &str, bytes: &[u8]) -> ApiResult<()> {
        self.store.put(rel, bytes).map_err(ApiError::Internal)
    }

    pub fn get_blob(&self, rel: &str) -> ApiResult<Vec<u8>> {
        self.store.get(rel).map_err(ApiError::Internal)
    }

    pub fn delete_blob(&self, rel: &str) {
        if let Err(e) = self.store.delete_prefix(rel) {
            warn!("could not delete blob {rel}: {e}");
        }
    }

    pub fn delete_storage_prefix(&self, prefix: &str) {
        if let Err(e) = self.store.delete_prefix(prefix) {
            warn!("could not delete storage prefix {prefix}: {e}");
        }
    }

    /// Save a new file or a new version of an existing file in a conversation.
    pub async fn save_version(
        &self,
        user_id: i64,
        conv_id: i64,
        raw_name: &str,
        bytes: &[u8],
        mime_override: Option<&str>,
        source: &str,
    ) -> ApiResult<FileSummary> {
        let name = sanitize_name(raw_name)
            .ok_or_else(|| ApiError::bad("file_name_invalid", "invalid file name"))?;
        if bytes.is_empty() {
            return Err(ApiError::bad("file_empty", "file is empty"));
        }
        self.check_quotas(user_id, bytes.len()).await?;

        let mime = mime_override
            .map(str::trim)
            .filter(|m| !m.is_empty() && *m != "application/octet-stream")
            .map(String::from)
            .unwrap_or_else(|| guess_mime(&name, bytes));
        let extracted = extract_text(&name, &mime, bytes);
        let sha = sha256_hex(bytes);
        let ts = now();

        let mut tx = self.pool.begin().await?;
        let existing = sqlx::query(
            "SELECT id, public_id, current_version, created_at FROM files
             WHERE conversation_id = ? AND user_id = ? AND name = ?",
        )
        .bind(conv_id)
        .bind(user_id)
        .bind(&name)
        .fetch_optional(&mut *tx)
        .await?;

        let (file_id, public_id, version, created_at) = match existing {
            Some(row) => {
                let fid: i64 = row.get("id");
                let pid: String = row.get("public_id");
                let cur: i64 = row.get("current_version");
                let cat: i64 = row.get("created_at");
                (fid, pid, cur + 1, cat)
            }
            None => {
                let pid = crate::auth::new_token()[..24].to_string();
                let res = sqlx::query(
                    "INSERT INTO files (public_id, user_id, conversation_id, name, mime_type, current_version, created_at, updated_at)
                     VALUES (?, ?, ?, ?, ?, 1, ?, ?)",
                )
                .bind(&pid)
                .bind(user_id)
                .bind(conv_id)
                .bind(&name)
                .bind(&mime)
                .bind(ts)
                .bind(ts)
                .execute(&mut *tx)
                .await?;
                (res.last_insert_rowid(), pid, 1, ts)
            }
        };

        let ext = safe_ext(&name);
        let relpath = format!("u{user_id}/c{conv_id}/{public_id}/v{version}.{ext}");
        self.store
            .put(&relpath, bytes)
            .map_err(ApiError::Internal)?;

        sqlx::query(
            "INSERT INTO file_versions (file_id, version, size_bytes, sha256, storage_relpath, source, extracted_text, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(file_id)
        .bind(version)
        .bind(bytes.len() as i64)
        .bind(&sha)
        .bind(&relpath)
        .bind(source)
        .bind(&extracted)
        .bind(ts)
        .execute(&mut *tx)
        .await?;

        sqlx::query("UPDATE files SET current_version = ?, mime_type = ?, updated_at = ? WHERE id = ?")
            .bind(version)
            .bind(&mime)
            .bind(ts)
            .bind(file_id)
            .execute(&mut *tx)
            .await?;

        // Update FTS5 index with the latest version's extracted text
        sqlx::query("DELETE FROM file_text_fts WHERE file_id = ?")
            .bind(file_id)
            .execute(&mut *tx)
            .await?;
        if let Some(ref text) = extracted {
            sqlx::query(
                "INSERT INTO file_text_fts (file_id, conversation_id, version, name, content)
                 VALUES (?, ?, ?, ?, ?)",
            )
            .bind(file_id)
            .bind(conv_id)
            .bind(version)
            .bind(&name)
            .bind(text)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;

        Ok(FileSummary {
            id: public_id,
            name,
            is_image: is_image_mime(&mime),
            is_text: extracted.is_some(),
            mime_type: mime,
            version,
            size_bytes: bytes.len() as i64,
            source: source.to_string(),
            created_at,
            updated_at: ts,
        })
    }

    pub async fn list_conversation_files(
        &self,
        user_id: i64,
        conv_id: i64,
    ) -> ApiResult<Vec<FileSummary>> {
        let rows = sqlx::query(
            "SELECT f.public_id, f.name, f.mime_type, f.current_version, f.created_at, f.updated_at,
                    v.size_bytes, v.source, (v.extracted_text IS NOT NULL) AS is_text
             FROM files f
             JOIN file_versions v ON v.file_id = f.id AND v.version = f.current_version
             WHERE f.user_id = ? AND f.conversation_id = ?
             ORDER BY f.updated_at DESC, f.id DESC",
        )
        .bind(user_id)
        .bind(conv_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let mime: String = r.get("mime_type");
                FileSummary {
                    id: r.get("public_id"),
                    name: r.get("name"),
                    is_image: is_image_mime(&mime),
                    is_text: r.get::<i64, _>("is_text") != 0,
                    mime_type: mime,
                    version: r.get("current_version"),
                    size_bytes: r.get("size_bytes"),
                    source: r.get("source"),
                    created_at: r.get("created_at"),
                    updated_at: r.get("updated_at"),
                }
            })
            .collect())
    }

    pub async fn list_versions(
        &self,
        user_id: i64,
        public_id: &str,
    ) -> ApiResult<Vec<FileVersionInfo>> {
        let file_id = self
            .file_id_for_user(user_id, public_id)
            .await?
            .ok_or(ApiError::NotFound)?;
        let rows = sqlx::query(
            "SELECT version, size_bytes, sha256, source, created_at
             FROM file_versions WHERE file_id = ? ORDER BY version DESC",
        )
        .bind(file_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| FileVersionInfo {
                version: r.get("version"),
                size_bytes: r.get("size_bytes"),
                sha256: r.get("sha256"),
                source: r.get("source"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    /// Returns `(name, mime_type, bytes)` for a file version (latest if `version` is `None`).
    pub async fn read_version_bytes(
        &self,
        user_id: i64,
        public_id: &str,
        version: Option<i64>,
    ) -> ApiResult<(String, String, Vec<u8>)> {
        let row = sqlx::query(
            "SELECT f.id, f.name, f.mime_type, f.current_version
             FROM files f WHERE f.user_id = ? AND f.public_id = ?",
        )
        .bind(user_id)
        .bind(public_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
        let fid: i64 = row.get("id");
        let name: String = row.get("name");
        let mime: String = row.get("mime_type");
        let target_ver = version.unwrap_or_else(|| row.get("current_version"));
        let vrow = sqlx::query(
            "SELECT storage_relpath FROM file_versions WHERE file_id = ? AND version = ?",
        )
        .bind(fid)
        .bind(target_ver)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
        let rel: String = vrow.get("storage_relpath");
        let bytes = self.store.get(&rel).map_err(ApiError::Internal)?;
        Ok((name, mime, bytes))
    }

    pub async fn delete_file(&self, user_id: i64, public_id: &str) -> ApiResult<()> {
        let row = sqlx::query(
            "SELECT id, conversation_id FROM files WHERE user_id = ? AND public_id = ?",
        )
        .bind(user_id)
        .bind(public_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(ApiError::NotFound)?;
        let fid: i64 = row.get("id");
        let conv_id: i64 = row.get("conversation_id");
        sqlx::query("DELETE FROM file_text_fts WHERE file_id = ?")
            .bind(fid)
            .execute(&self.pool)
            .await?;
        sqlx::query("DELETE FROM files WHERE id = ?")
            .bind(fid)
            .execute(&self.pool)
            .await?;
        let prefix = format!("u{user_id}/c{conv_id}/{public_id}");
        if let Err(e) = self.store.delete_prefix(&prefix) {
            warn!("could not delete file directory {prefix}: {e}");
        }
        Ok(())
    }

    pub async fn delete_conversation_files(&self, user_id: i64, conv_id: i64) {
        let _ = sqlx::query("DELETE FROM file_text_fts WHERE conversation_id = ?")
            .bind(conv_id)
            .execute(&self.pool)
            .await;
        let prefix = format!("u{user_id}/c{conv_id}");
        if let Err(e) = self.store.delete_prefix(&prefix) {
            warn!("could not delete conversation files {prefix}: {e}");
        }
    }

    /// Link uploaded/existing conversation files to a saved user message.
    pub async fn attach_to_message(
        &self,
        user_id: i64,
        conv_id: i64,
        message_id: i64,
        public_ids: &[String],
    ) -> ApiResult<()> {
        for pid in public_ids {
            let row = sqlx::query(
                "SELECT id, current_version FROM files
                 WHERE user_id = ? AND conversation_id = ? AND public_id = ?",
            )
            .bind(user_id)
            .bind(conv_id)
            .bind(pid)
            .fetch_optional(&self.pool)
            .await?
            .ok_or_else(|| ApiError::bad("file_not_found", "attached file not found"))?;
            let fid: i64 = row.get("id");
            let ver: i64 = row.get("current_version");
            sqlx::query(
                "INSERT OR REPLACE INTO message_files (message_id, file_id, version)
                 VALUES (?, ?, ?)",
            )
            .bind(message_id)
            .bind(fid)
            .bind(ver)
            .execute(&self.pool)
            .await?;
        }
        Ok(())
    }

    /// Fetch attached files for a set of messages (prefix-cache-safe user-turn injection).
    pub async fn prompt_attachments(
        &self,
        conv_id: i64,
    ) -> HashMap<i64, Vec<PromptAttachment>> {
        let Ok(rows) = sqlx::query(
            "SELECT mf.message_id, f.name, f.mime_type, mf.version,
                    v.size_bytes, v.storage_relpath, v.extracted_text
             FROM message_files mf
             JOIN files f ON f.id = mf.file_id
             JOIN file_versions v ON v.file_id = mf.file_id AND v.version = mf.version
             WHERE f.conversation_id = ?
             ORDER BY mf.message_id ASC, f.id ASC",
        )
        .bind(conv_id)
        .fetch_all(&self.pool)
        .await
        else {
            return HashMap::new();
        };

        let mut map: HashMap<i64, Vec<PromptAttachment>> = HashMap::new();
        for r in rows {
            let mid: i64 = r.get("message_id");
            let name: String = r.get("name");
            let mime: String = r.get("mime_type");
            let version: i64 = r.get("version");
            let size_bytes: i64 = r.get("size_bytes");
            let rel: String = r.get("storage_relpath");
            let extracted: Option<String> = r.get("extracted_text");

            let image_data_url = if is_image_mime(&mime)
                && (size_bytes as usize) <= self.cfg.max_inline_image_bytes
            {
                self.store.get(&rel).ok().map(|b| {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&b);
                    format!("data:{mime};base64,{b64}")
                })
            } else {
                None
            };

            let total_lines = extracted.as_ref().map(|t| t.lines().count());
            let inline_text = extracted
                .filter(|t| t.chars().count() <= INLINE_TEXT_CHARS);

            map.entry(mid).or_default().push(PromptAttachment {
                name,
                mime_type: mime,
                version,
                size_bytes,
                image_data_url,
                inline_text,
                total_lines,
            });
        }
        map
    }

    async fn file_id_for_user(&self, user_id: i64, public_id: &str) -> ApiResult<Option<i64>> {
        let row = sqlx::query("SELECT id FROM files WHERE user_id = ? AND public_id = ?")
            .bind(user_id)
            .bind(public_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.map(|r| r.get("id")))
    }

    async fn user_used_bytes(&self, user_id: i64) -> ApiResult<u64> {
        let row = sqlx::query(
            "SELECT
                COALESCE((SELECT SUM(v.size_bytes) FROM file_versions v JOIN files f ON f.id = v.file_id WHERE f.user_id = ?), 0)
                + COALESCE((SELECT SUM(pf.size_bytes) FROM project_files pf WHERE pf.user_id = ?), 0) AS total",
        )
        .bind(user_id)
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get::<i64, _>("total").max(0) as u64)
    }

    async fn total_used_bytes(&self) -> ApiResult<u64> {
        let row = sqlx::query(
            "SELECT
                COALESCE((SELECT SUM(size_bytes) FROM file_versions), 0)
                + COALESCE((SELECT SUM(size_bytes) FROM project_files), 0) AS total",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(row.get::<i64, _>("total").max(0) as u64)
    }
}

/// Returns true if `name` is one of the built-in file tools.
pub fn is_file_tool(name: &str) -> bool {
    TOOL_NAMES.contains(&name)
}

/// Formats a user message with its attached files for the chat-completions payload.
/// Keeps the system prompt untouched for KV prefix-cache reuse:
/// - Non-image files are appended as compact metadata (with inline content for small files).
/// - Images within the inline byte limit are sent as OpenAI `image_url` content parts.
pub fn format_user_turn(text: &str, attachments: &[PromptAttachment]) -> Value {
    if attachments.is_empty() {
        return Value::String(text.to_string());
    }
    let mut text_block = text.to_string();
    let mut images: Vec<&str> = Vec::new();
    let mut meta_lines = Vec::new();
    for a in attachments {
        if let Some(url) = &a.image_data_url {
            images.push(url.as_str());
            meta_lines.push(format!(
                "- {} (v{}, {}, {} bytes, attached image)",
                a.name, a.version, a.mime_type, a.size_bytes
            ));
        } else if let Some(inline) = &a.inline_text {
            meta_lines.push(format!(
                "- {} (v{}, {}, {} bytes):\n```\n{}\n```",
                a.name, a.version, a.mime_type, a.size_bytes, inline
            ));
        } else {
            let lines_note = a
                .total_lines
                .map(|n| format!(", {n} lines — use read_file or search_files"))
                .unwrap_or_else(|| " — binary file".into());
            meta_lines.push(format!(
                "- {} (v{}, {}, {} bytes{})",
                a.name, a.version, a.mime_type, a.size_bytes, lines_note
            ));
        }
    }
    if !meta_lines.is_empty() {
        text_block.push_str("\n\n<attached-files>\n");
        text_block.push_str(&meta_lines.join("\n"));
        text_block.push_str("\n</attached-files>");
    }
    if images.is_empty() {
        Value::String(text_block)
    } else {
        let mut parts = vec![json!({ "type": "text", "text": text_block })];
        for url in images {
            parts.push(json!({ "type": "image_url", "image_url": { "url": url } }));
        }
        Value::Array(parts)
    }
}

impl FileService {
    /// OpenAI-format tool definitions for the 5 built-in file tools.
    pub fn tool_definitions() -> Vec<Value> {
        vec![
            json!({
                "type": "function",
                "function": {
                    "name": "list_files",
                    "description": "List all uploaded and generated files in the current chat with their version, size, and type.",
                    "parameters": { "type": "object", "properties": {} }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "read_file",
                    "description": "Read text or extracted content of a file in this chat (optionally a 1-based line range). Works on text, code, Markdown, CSV, JSON, HTML, SVG, DOCX, and XLSX.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Exact file name from list_files or the user attachment" },
                            "start_line": { "type": "integer", "description": "Optional 1-based start line (inclusive)" },
                            "end_line": { "type": "integer", "description": "Optional 1-based end line (inclusive)" },
                            "version": { "type": "integer", "description": "Optional version number (defaults to latest)" }
                        },
                        "required": ["name"]
                    }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "search_files",
                    "description": "Full-text search across files in this chat. Returns matching file names and excerpts.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string", "description": "Search terms" },
                            "name": { "type": "string", "description": "Optional file name to restrict the search" }
                        },
                        "required": ["query"]
                    }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "write_file",
                    "description": "Create a new text/code/Markdown/CSV/JSON/HTML/SVG file in this chat, or write a new version of an existing file. The user can preview and download it directly.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "File name with extension, e.g. report.md, chart.svg, app.py, data.csv" },
                            "content": { "type": "string", "description": "Full UTF-8 content of the file" }
                        },
                        "required": ["name", "content"]
                    }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "edit_file",
                    "description": "Edit an existing text/code file in this chat by exact string replacement, creating a new version (vN -> vN+1).",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Existing file name" },
                            "old_str": { "type": "string", "description": "Exact existing text to replace (must match uniquely unless replace_all is true)" },
                            "new_str": { "type": "string", "description": "Replacement text" },
                            "replace_all": { "type": "boolean", "description": "Replace every occurrence of old_str (default false)" }
                        },
                        "required": ["name", "old_str", "new_str"]
                    }
                }
            }),
        ]
    }

    /// Execute one file tool call. Returns `(Outcome, files_changed)`.
    pub async fn run_tool(
        &self,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
        name: &str,
        args: &Value,
    ) -> (Outcome, bool) {
        match name {
            "list_files" => (
                self.tool_list_files(user_id, conv_id, project_id, call_id).await,
                false,
            ),
            "read_file" => (
                self.tool_read_file(user_id, conv_id, project_id, call_id, args)
                    .await,
                false,
            ),
            "search_files" => (
                self.tool_search_files(user_id, conv_id, project_id, call_id, args)
                    .await,
                false,
            ),
            "write_file" => self.tool_write_file(user_id, conv_id, call_id, args).await,
            "edit_file" => {
                self.tool_edit_file(user_id, conv_id, project_id, call_id, args)
                    .await
            }
            _ => (
                Outcome {
                    for_model: format!("unknown file tool: {name}"),
                    step: ToolStep {
                        id: call_id.to_string(),
                        name: name.to_string(),
                        input: String::new(),
                        ok: false,
                        summary: "unknown tool".into(),
                        sources: Vec::new(),
                    },
                    images: Vec::new(),
                },
                false,
            ),
        }
    }

    async fn tool_list_files(
        &self,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
    ) -> Outcome {
        let chat_files = match self.list_conversation_files(user_id, conv_id).await {
            Ok(f) => f,
            Err(_) => return err_outcome(call_id, "list_files", "", "could not list files"),
        };
        let proj_files = match project_id {
            Some(pid) => crate::projects::list_project_files(&self.pool, user_id, pid)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let total = chat_files.len() + proj_files.len();
        let mut lines = Vec::new();
        for f in &chat_files {
            lines.push(format!(
                "- [chat] {} (v{}, {} bytes, {}, {})",
                f.name,
                f.version,
                f.size_bytes,
                f.mime_type,
                if f.is_text {
                    "readable"
                } else if f.is_image {
                    "image"
                } else {
                    "binary"
                }
            ));
        }
        for f in &proj_files {
            lines.push(format!(
                "- [project] {} ({} bytes, {}, {})",
                f.name,
                f.size_bytes,
                f.mime_type,
                if f.is_text {
                    "readable"
                } else if f.is_image {
                    "image"
                } else {
                    "binary"
                }
            ));
        }
        let for_model = if lines.is_empty() {
            "No files in this chat yet.".to_string()
        } else {
            lines.join("\n")
        };
        Outcome {
            for_model,
            step: ToolStep {
                id: call_id.to_string(),
                name: "list_files".into(),
                input: String::new(),
                ok: true,
                summary: format!("{total} file(s)"),
                sources: Vec::new(),
            },
            images: Vec::new(),
        }
    }

    async fn tool_read_file(
        &self,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
        args: &Value,
    ) -> Outcome {
        let Some(fname) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return err_outcome(call_id, "read_file", "", "missing required parameter 'name'");
        };
        let start = args["start_line"].as_u64().unwrap_or(1).max(1) as usize;
        let end = args["end_line"].as_u64().map(|n| n as usize);
        let ver = args["version"].as_i64();

        let row = sqlx::query(
            "SELECT f.current_version, f.mime_type, v.version, v.extracted_text, v.storage_relpath
             FROM files f
             JOIN file_versions v ON v.file_id = f.id AND v.version = COALESCE(?, f.current_version)
             WHERE f.user_id = ? AND f.conversation_id = ? AND f.name = ?",
        )
        .bind(ver)
        .bind(user_id)
        .bind(conv_id)
        .bind(fname)
        .fetch_optional(&self.pool)
        .await;

        let (label, mime, extracted, relpath): (String, String, Option<String>, Option<String>) = match row {
            Ok(Some(r)) => (
                format!("v{}", r.get::<i64, _>("version")),
                r.get("mime_type"),
                r.get("extracted_text"),
                Some(r.get("storage_relpath")),
            ),
            _ => {
                // Fall back to shared project knowledge files if this chat belongs to a project
                let proj_row = if let Some(pid) = project_id {
                    sqlx::query(
                        "SELECT mime_type, extracted_text, storage_relpath FROM project_files
                         WHERE user_id = ? AND project_id = ? AND name = ?",
                    )
                    .bind(user_id)
                    .bind(pid)
                    .bind(fname)
                    .fetch_optional(&self.pool)
                    .await
                    .ok()
                    .flatten()
                } else {
                    None
                };
                let Some(r) = proj_row else {
                    return err_outcome(call_id, "read_file", fname, &format!("file '{fname}' not found"));
                };
                (
                    "project".to_string(),
                    r.get("mime_type"),
                    r.get("extracted_text"),
                    Some(r.get("storage_relpath")),
                )
            }
        };
        let Some(text) = extracted else {
            if mime.starts_with("image/") && mime != "image/svg+xml"
                && let Some(rel) = relpath
                && let Ok(bytes) = self.store.get(&rel)
                && bytes.len() <= self.cfg.max_inline_image_bytes
            {
                use base64::Engine as _;
                let data_url = format!(
                    "data:{mime};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&bytes)
                );
                return Outcome {
                    for_model: format!(
                        "Image '{fname}' ({label}, {mime}, {} bytes) is shown to you below.",
                        bytes.len()
                    ),
                    step: ToolStep {
                        id: call_id.to_string(),
                        name: "read_file".into(),
                        input: fname.to_string(),
                        ok: true,
                        summary: format!("viewed image ({label})"),
                        sources: Vec::new(),
                    },
                    images: vec![data_url],
                };
            }
            return err_outcome(
                call_id,
                "read_file",
                fname,
                &format!("'{fname}' ({mime}) is a binary file without extracted text"),
            );
        };

        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let s_idx = start.saturating_sub(1).min(total);
        let e_idx = end.unwrap_or(total).min(total).max(s_idx);
        let mut out = String::new();
        let mut shown_end = s_idx;
        let mut truncated = false;
        for (i, line) in lines[s_idx..e_idx].iter().enumerate() {
            let entry = format!("{}: {line}\n", s_idx + i + 1);
            if out.len() + entry.len() > MAX_READ_CHARS {
                truncated = true;
                break;
            }
            out.push_str(&entry);
            shown_end = s_idx + i + 1;
        }
        let header = format!(
            "File: {fname} ({label}, showing lines {}-{} of {total}{})\n\n",
            if total == 0 { 0 } else { s_idx + 1 },
            shown_end,
            if truncated { ", truncated; pass start_line/end_line for more" } else { "" }
        );
        Outcome {
            for_model: format!("{header}{out}"),
            step: ToolStep {
                id: call_id.to_string(),
                name: "read_file".into(),
                input: fname.to_string(),
                ok: true,
                summary: format!("{label} · {total} lines"),
                sources: Vec::new(),
            },
            images: Vec::new(),
        }
    }

    async fn tool_search_files(
        &self,
        _user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
        args: &Value,
    ) -> Outcome {
        let Some(q) = args["query"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return err_outcome(call_id, "search_files", "", "missing required parameter 'query'");
        };
        let fname = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty());
        // Quote tokens safely for FTS5
        let fts_q = q
            .split_whitespace()
            .map(|w| format!("\"{}\"", w.replace('"', "")))
            .collect::<Vec<_>>()
            .join(" ");
        if fts_q.is_empty() {
            return err_outcome(call_id, "search_files", q, "empty search query");
        }

        let chat_rows = if let Some(f) = fname {
            sqlx::query(
                "SELECT name, version, snippet(file_text_fts, 4, '[', ']', '...', 24) AS snip
                 FROM file_text_fts
                 WHERE conversation_id = ? AND name = ? AND file_text_fts MATCH ?
                 LIMIT 10",
            )
            .bind(conv_id)
            .bind(f)
            .bind(&fts_q)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                "SELECT name, version, snippet(file_text_fts, 4, '[', ']', '...', 24) AS snip
                 FROM file_text_fts
                 WHERE conversation_id = ? AND file_text_fts MATCH ?
                 LIMIT 10",
            )
            .bind(conv_id)
            .bind(&fts_q)
            .fetch_all(&self.pool)
            .await
        };

        let mut hits: Vec<String> = match chat_rows {
            Ok(rows) => rows
                .into_iter()
                .map(|r| {
                    format!(
                        "- [chat] {} (v{}): {}",
                        r.get::<String, _>("name"),
                        r.get::<i64, _>("version"),
                        r.get::<String, _>("snip")
                    )
                })
                .collect(),
            Err(_) => return err_outcome(call_id, "search_files", q, "search query failed"),
        };

        if let Some(pid) = project_id {
            let proj_rows = if let Some(f) = fname {
                sqlx::query(
                    "SELECT name, snippet(project_file_text_fts, 3, '[', ']', '...', 24) AS snip
                     FROM project_file_text_fts
                     WHERE project_id = ? AND name = ? AND project_file_text_fts MATCH ?
                     LIMIT 10",
                )
                .bind(pid)
                .bind(f)
                .bind(&fts_q)
                .fetch_all(&self.pool)
                .await
            } else {
                sqlx::query(
                    "SELECT name, snippet(project_file_text_fts, 3, '[', ']', '...', 24) AS snip
                     FROM project_file_text_fts
                     WHERE project_id = ? AND project_file_text_fts MATCH ?
                     LIMIT 10",
                )
                .bind(pid)
                .bind(&fts_q)
                .fetch_all(&self.pool)
                .await
            };
            if let Ok(rows) = proj_rows {
                for r in rows {
                    hits.push(format!(
                        "- [project] {}: {}",
                        r.get::<String, _>("name"),
                        r.get::<String, _>("snip")
                    ));
                }
            }
        }

        let for_model = if hits.is_empty() {
            format!("No matches found for '{q}'.")
        } else {
            hits.join("\n")
        };
        Outcome {
            for_model,
            step: ToolStep {
                id: call_id.to_string(),
                name: "search_files".into(),
                input: q.to_string(),
                ok: true,
                summary: format!("{} match(es)", hits.len()),
                sources: Vec::new(),
            },
            images: Vec::new(),
        }
    }

    async fn tool_write_file(
        &self,
        user_id: i64,
        conv_id: i64,
        call_id: &str,
        args: &Value,
    ) -> (Outcome, bool) {
        let Some(fname) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return (err_outcome(call_id, "write_file", "", "missing required parameter 'name'"), false);
        };
        let Some(content) = args["content"].as_str() else {
            return (
                err_outcome(call_id, "write_file", fname, "missing required parameter 'content'"),
                false,
            );
        };
        match self
            .save_version(user_id, conv_id, fname, content.as_bytes(), None, "assistant")
            .await
        {
            Ok(f) => (
                Outcome {
                    for_model: format!(
                        "Saved '{}' as v{} ({} bytes, {} lines). The user can preview and download it.",
                        f.name,
                        f.version,
                        f.size_bytes,
                        content.lines().count()
                    ),
                    step: ToolStep {
                        id: call_id.to_string(),
                        name: "write_file".into(),
                        input: f.name.clone(),
                        ok: true,
                        summary: format!("Saved v{} ({} B)", f.version, f.size_bytes),
                        sources: Vec::new(),
                    },
                    images: Vec::new(),
                },
                true,
            ),
            Err(e) => (
                err_outcome(call_id, "write_file", fname, &format!("could not save file: {e:?}")),
                false,
            ),
        }
    }

    async fn tool_edit_file(
        &self,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
        args: &Value,
    ) -> (Outcome, bool) {
        let Some(fname) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return (err_outcome(call_id, "edit_file", "", "missing required parameter 'name'"), false);
        };
        let Some(old_str) = args["old_str"].as_str() else {
            return (
                err_outcome(call_id, "edit_file", fname, "missing required parameter 'old_str'"),
                false,
            );
        };
        let Some(new_str) = args["new_str"].as_str() else {
            return (
                err_outcome(call_id, "edit_file", fname, "missing required parameter 'new_str'"),
                false,
            );
        };
        if old_str.is_empty() {
            return (err_outcome(call_id, "edit_file", fname, "old_str must not be empty"), false);
        }
        let replace_all = args["replace_all"].as_bool().unwrap_or(false);

        let row = sqlx::query(
            "SELECT f.public_id, f.current_version, v.storage_relpath
             FROM files f
             JOIN file_versions v ON v.file_id = f.id AND v.version = f.current_version
             WHERE f.user_id = ? AND f.conversation_id = ? AND f.name = ?",
        )
        .bind(user_id)
        .bind(conv_id)
        .bind(fname)
        .fetch_optional(&self.pool)
        .await;

        let rel: String = match row {
            Ok(Some(r)) => r.get("storage_relpath"),
            _ => {
                // Copy-on-write: fall back to a shared project file and save the edited version into this chat
                let proj_rel = if let Some(pid) = project_id {
                    sqlx::query(
                        "SELECT storage_relpath FROM project_files
                         WHERE user_id = ? AND project_id = ? AND name = ?",
                    )
                    .bind(user_id)
                    .bind(pid)
                    .bind(fname)
                    .fetch_optional(&self.pool)
                    .await
                    .ok()
                    .flatten()
                    .map(|r| r.get::<String, _>("storage_relpath"))
                } else {
                    None
                };
                let Some(rel) = proj_rel else {
                    return (
                        err_outcome(call_id, "edit_file", fname, &format!("file '{fname}' not found")),
                        false,
                    );
                };
                rel
            }
        };
        let Ok(raw) = self.store.get(&rel) else {
            return (err_outcome(call_id, "edit_file", fname, "could not read file bytes"), false);
        };
        let Ok(text) = String::from_utf8(raw) else {
            return (
                err_outcome(
                    call_id,
                    "edit_file",
                    fname,
                    "file is binary (not UTF-8 text); cannot edit with edit_file",
                ),
                false,
            );
        };

        let count = text.matches(old_str).count();
        if count == 0 {
            return (
                err_outcome(
                    call_id,
                    "edit_file",
                    fname,
                    &format!(
                        "old_str not found in '{fname}' ({} lines). Call read_file to inspect exact text.",
                        text.lines().count()
                    ),
                ),
                false,
            );
        }
        if count > 1 && !replace_all {
            return (
                err_outcome(
                    call_id,
                    "edit_file",
                    fname,
                    &format!(
                        "old_str matched {count} times in '{fname}'; include more surrounding context or pass replace_all: true"
                    ),
                ),
                false,
            );
        }

        let updated = if replace_all {
            text.replace(old_str, new_str)
        } else {
            text.replacen(old_str, new_str, 1)
        };

        match self
            .save_version(user_id, conv_id, fname, updated.as_bytes(), None, "assistant")
            .await
        {
            Ok(f) => (
                Outcome {
                    for_model: format!(
                        "Updated '{}' to v{} ({} replacement(s), {} bytes).",
                        f.name,
                        f.version,
                        if replace_all { count } else { 1 },
                        f.size_bytes
                    ),
                    step: ToolStep {
                        id: call_id.to_string(),
                        name: "edit_file".into(),
                        input: f.name.clone(),
                        ok: true,
                        summary: format!("Edited → v{}", f.version),
                        sources: Vec::new(),
                    },
                    images: Vec::new(),
                },
                true,
            ),
            Err(e) => (
                err_outcome(call_id, "edit_file", fname, &format!("could not save edit: {e:?}")),
                false,
            ),
        }
    }
}

fn err_outcome(call_id: &str, name: &str, input: &str, msg: &str) -> Outcome {
    Outcome {
        for_model: format!("Error: {msg}"),
        step: ToolStep {
            id: call_id.to_string(),
            name: name.to_string(),
            input: input.to_string(),
            ok: false,
            summary: msg.chars().take(120).collect(),
            sources: Vec::new(),
        },
        images: Vec::new(),
    }
}

/// Strictly sanitize a logical filename (no path traversal, control chars, or directory components).
pub fn sanitize_name(raw: &str) -> Option<String> {
    let base = raw
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim();
    if base.is_empty() || base == "." || base == ".." || base.starts_with('.') {
        return None;
    }
    let clean: String = base
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\' && *c != '\0')
        .take(180)
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        None
    } else {
        Some(clean)
    }
}

pub(crate) fn safe_ext(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            e.chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .take(12)
                .collect::<String>()
                .to_ascii_lowercase()
        })
        .filter(|e| !e.is_empty())
        .unwrap_or_else(|| "bin".to_string())
}

pub fn is_image_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

pub fn guess_mime(name: &str, bytes: &[u8]) -> String {
    match safe_ext(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "html" | "htm" => "text/html",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "json" => "application/json",
        "xml" => "application/xml",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "txt" | "log" | "py" | "rs" | "ts" | "tsx" | "js" | "jsx" | "sh" | "toml" | "yaml"
        | "yml" | "css" | "sql" | "c" | "cpp" | "h" | "hpp" | "go" | "java" | "kt" => "text/plain",
        _ => {
            if std::str::from_utf8(&bytes[..bytes.len().min(8192)]).is_ok()
                && !bytes[..bytes.len().min(8192)].contains(&0)
            {
                "text/plain"
            } else {
                "application/octet-stream"
            }
        }
    }
    .to_string()
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Extract searchable UTF-8 text from plain text/code, `.docx`, and `.xlsx` files.
pub fn extract_text(name: &str, mime: &str, bytes: &[u8]) -> Option<String> {
    let ext = safe_ext(name);
    let raw = if ext == "docx" {
        extract_docx_text(bytes)?
    } else if ext == "xlsx" {
        extract_xlsx_text(bytes)?
    } else if mime.starts_with("text/")
        || matches!(
            mime,
            "application/json" | "application/xml" | "image/svg+xml"
        )
    {
        std::str::from_utf8(bytes).ok()?.to_string()
    } else {
        return None;
    };
    Some(cap_utf8(raw, MAX_EXTRACTED_BYTES))
}

fn cap_utf8(mut s: String, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
    s
}

/// Pure-Rust `.docx` text extraction from `word/document.xml` (zero subprocesses).
fn extract_docx_text(bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut file = archive.by_name("word/document.xml").ok()?;
    let mut xml = String::new();
    file.read_to_string(&mut xml).ok()?;
    Some(strip_xml_tags(&xml, &["</w:p>", "</w:tr>", "<w:br/>"]))
}

/// Pure-Rust `.xlsx` text extraction from `xl/sharedStrings.xml` + `xl/worksheets/sheet*.xml`.
fn extract_xlsx_text(bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut shared = Vec::new();
    if let Ok(mut ss) = archive.by_name("xl/sharedStrings.xml") {
        let mut xml = String::new();
        if ss.read_to_string(&mut xml).is_ok() {
            for part in xml.split("<si").skip(1) {
                if let Some(end) = part.find("</si>") {
                    shared.push(strip_xml_tags(&part[..end], &[]).trim().to_string());
                }
            }
        }
    }
    let mut sheet_names: Vec<String> = (0..archive.len())
        .filter_map(|i| archive.by_index(i).ok().map(|f| f.name().to_string()))
        .filter(|n| n.starts_with("xl/worksheets/sheet") && n.ends_with(".xml"))
        .collect();
    sheet_names.sort();

    let mut out = String::new();
    for sname in sheet_names {
        let Ok(mut f) = archive.by_name(&sname) else {
            continue;
        };
        let mut xml = String::new();
        if f.read_to_string(&mut xml).is_err() {
            continue;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&format!("--- {sname} ---\n"));
        for row in xml.split("<row ").skip(1) {
            let Some(row_end) = row.find("</row>") else {
                continue;
            };
            let mut cells = Vec::new();
            for cell in row[..row_end].split("<c ").skip(1) {
                let is_shared = cell.contains("t=\"s\"");
                let val = if let Some(vs) = cell.find("<v>") {
                    let rest = &cell[vs + 3..];
                    rest.find("</v>").map(|ve| &rest[..ve]).unwrap_or("")
                } else {
                    ""
                };
                if is_shared {
                    if let Ok(idx) = val.trim().parse::<usize>()
                        && let Some(s) = shared.get(idx)
                    {
                        cells.push(s.clone());
                        continue;
                    }
                }
                if !val.is_empty() {
                    cells.push(decode_xml_entities(val));
                }
            }
            if !cells.is_empty() {
                out.push_str(&cells.join("\t"));
                out.push('\n');
            }
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn strip_xml_tags(xml: &str, newlines: &[&str]) -> String {
    let mut s = xml.to_string();
    for nl in newlines {
        s = s.replace(nl, "\n");
    }
    let mut out = String::with_capacity(s.len() / 2);
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    decode_xml_entities(&out)
}

fn decode_xml_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_rejects_traversal() {
        assert_eq!(sanitize_name("report.md").as_deref(), Some("report.md"));
        assert_eq!(sanitize_name("a/b/notes.txt").as_deref(), Some("notes.txt"));
        assert_eq!(sanitize_name(".."), None);
        assert_eq!(sanitize_name(".hidden"), None);
        assert_eq!(sanitize_name("   "), None);
    }

    #[tokio::test]
    async fn save_version_search_and_edit_roundtrip() {
        let pool = crate::db::test_pool().await;
        let uid = crate::db::create_user(&pool, "alice", "hash", false, 1)
            .await
            .unwrap()
            .unwrap();
        let conv = crate::db::create_conversation(&pool, uid, "Test", "m", None, 1)
            .await
            .unwrap();
        let dir = std::env::temp_dir().join(format!("kutup-files-test-{}", &crate::auth::new_token()[..16]));
        let cfg = FilesConfig {
            dir: Some(dir.clone()),
            ..Default::default()
        };
        let svc = FileService::from_config(&cfg, pool).unwrap().unwrap();

        let f1 = svc
            .save_version(uid, conv.id, "notes.md", b"Hello world\nSecond line\n", None, "upload")
            .await
            .unwrap();
        assert_eq!((f1.version, f1.is_text, f1.is_image), (1, true, false));

        // Search FTS5
        let (out, changed) = svc
            .run_tool(uid, conv.id, None, "c1", "search_files", &json!({"query": "Second"}))
            .await;
        assert!(!changed && out.step.ok && out.for_model.contains("notes.md"));

        // Edit file -> creates v2
        let (out, changed) = svc
            .run_tool(
                uid,
                conv.id,
                None,
                "c2",
                "edit_file",
                &json!({"name": "notes.md", "old_str": "Second line", "new_str": "Updated line"}),
            )
            .await;
        assert!(changed && out.step.ok && out.for_model.contains("v2"));

        let versions = svc.list_versions(uid, &f1.id).await.unwrap();
        assert_eq!(versions.len(), 2);
        let (_, _, v2_bytes) = svc.read_version_bytes(uid, &f1.id, Some(2)).await.unwrap();
        assert_eq!(v2_bytes, b"Hello world\nUpdated line\n");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
