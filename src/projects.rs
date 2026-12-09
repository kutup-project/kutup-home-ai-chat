//! Phase 2: Projects — grouped chats with shared instructions and shared knowledge files.
//!
//! Project files are read-only knowledge shared across every chat in the project:
//! - Small text files are auto-inlined up to a hard 6,000-token (~18,000-char) ceiling in a
//!   deterministic order so the system prompt prefix stays KV-cache-friendly across turns and chats.
//! - Larger project files are listed by metadata and accessed on demand via `search_files` (FTS5)
//!   and `read_file`. Editing a project file inside a chat creates a per-chat copy (copy-on-write).

use serde::Serialize;
use sqlx::{FromRow, Row, SqlitePool};

use crate::error::{ApiError, ApiResult};
use crate::files::{
    FileService, extract_text, guess_mime, is_image_mime, safe_ext, sanitize_name, sha256_hex,
};
use crate::now;

/// Hard cap on auto-inlined project file text (~6,000 tokens) to keep KV prefix caches tight.
const MAX_PROJECT_INLINE_CHARS: usize = 18_000;
const MAX_PROJECT_NAME_CHARS: usize = 120;
const MAX_PROJECT_INSTRUCTIONS_CHARS: usize = 20_000;

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Project {
    #[serde(skip)]
    pub id: i64,
    #[serde(rename = "id")]
    pub public_id: String,
    pub name: String,
    pub instructions: Option<String>,
    pub file_count: i64,
    pub conversation_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectFile {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    pub size_bytes: i64,
    pub is_image: bool,
    pub is_text: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

macro_rules! project_select {
    () => {
        "SELECT p.id, p.public_id, p.name, p.instructions,
                (SELECT COUNT(*) FROM project_files pf WHERE pf.project_id = p.id) AS file_count,
                (SELECT COUNT(*) FROM conversations c WHERE c.project_id = p.id) AS conversation_count,
                p.created_at, p.updated_at
         FROM projects p"
    };
}

pub fn clean_name(raw: &str) -> ApiResult<String> {
    let s = raw.trim();
    if s.is_empty() || s.chars().count() > MAX_PROJECT_NAME_CHARS {
        return Err(ApiError::bad(
            "invalid_project_name",
            format!("project name must be 1-{MAX_PROJECT_NAME_CHARS} characters"),
        )
        .param("max", MAX_PROJECT_NAME_CHARS));
    }
    Ok(s.to_string())
}

pub fn clean_instructions(raw: Option<String>) -> ApiResult<Option<String>> {
    let s = raw.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if s.as_ref()
        .is_some_and(|v| v.chars().count() > MAX_PROJECT_INSTRUCTIONS_CHARS)
    {
        return Err(ApiError::bad(
            "project_instructions_too_long",
            format!("project instructions are limited to {MAX_PROJECT_INSTRUCTIONS_CHARS} characters"),
        )
        .param("max", MAX_PROJECT_INSTRUCTIONS_CHARS));
    }
    Ok(s)
}

pub async fn list_projects(pool: &SqlitePool, user_id: i64) -> ApiResult<Vec<Project>> {
    Ok(sqlx::query_as(concat!(
        project_select!(),
        " WHERE p.user_id = ? ORDER BY p.updated_at DESC, p.id DESC"
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await?)
}

pub async fn project_id_for_user(
    pool: &SqlitePool,
    user_id: i64,
    public_id: &str,
) -> ApiResult<Option<i64>> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM projects WHERE user_id = ? AND public_id = ?")
            .bind(user_id)
            .bind(public_id)
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|r| r.0))
}

pub async fn get_project(
    pool: &SqlitePool,
    user_id: i64,
    project_id: i64,
) -> ApiResult<Option<Project>> {
    Ok(sqlx::query_as(concat!(
        project_select!(),
        " WHERE p.user_id = ? AND p.id = ?"
    ))
    .bind(user_id)
    .bind(project_id)
    .fetch_optional(pool)
    .await?)
}

pub async fn create_project(
    pool: &SqlitePool,
    user_id: i64,
    name: &str,
    instructions: Option<&str>,
) -> ApiResult<Project> {
    let pid = crate::auth::new_token()[..16].to_string();
    let ts = now();
    let res = sqlx::query(
        "INSERT INTO projects (public_id, user_id, name, instructions, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&pid)
    .bind(user_id)
    .bind(name)
    .bind(instructions)
    .bind(ts)
    .bind(ts)
    .execute(pool)
    .await?;
    get_project(pool, user_id, res.last_insert_rowid())
        .await?
        .ok_or(ApiError::NotFound)
}

pub async fn update_project(
    pool: &SqlitePool,
    user_id: i64,
    project_id: i64,
    name: Option<&str>,
    instructions: Option<Option<&str>>,
) -> ApiResult<Option<Project>> {
    let ts = now();
    if let Some(n) = name {
        sqlx::query("UPDATE projects SET name = ?, updated_at = ? WHERE id = ? AND user_id = ?")
            .bind(n)
            .bind(ts)
            .bind(project_id)
            .bind(user_id)
            .execute(pool)
            .await?;
    }
    if let Some(inst) = instructions {
        sqlx::query(
            "UPDATE projects SET instructions = ?, updated_at = ? WHERE id = ? AND user_id = ?",
        )
        .bind(inst)
        .bind(ts)
        .bind(project_id)
        .bind(user_id)
        .execute(pool)
        .await?;
    }
    get_project(pool, user_id, project_id).await
}

pub async fn delete_project(
    pool: &SqlitePool,
    files: Option<&FileService>,
    user_id: i64,
    project_id: i64,
) -> ApiResult<bool> {
    let _ = sqlx::query("DELETE FROM project_file_text_fts WHERE project_id = ?")
        .bind(project_id)
        .execute(pool)
        .await;
    if let Some(fs) = files {
        fs.delete_storage_prefix(&format!("u{user_id}/p{project_id}"));
    }
    let res = sqlx::query("DELETE FROM projects WHERE id = ? AND user_id = ?")
        .bind(project_id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() > 0)
}

// --- project files ---

pub async fn list_project_files(
    pool: &SqlitePool,
    user_id: i64,
    project_id: i64,
) -> ApiResult<Vec<ProjectFile>> {
    let rows = sqlx::query(
        "SELECT public_id, name, mime_type, size_bytes, (extracted_text IS NOT NULL) AS is_text,
                created_at, updated_at
         FROM project_files
         WHERE user_id = ? AND project_id = ?
         ORDER BY name ASC",
    )
    .bind(user_id)
    .bind(project_id)
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|r| {
            let mime: String = r.get("mime_type");
            ProjectFile {
                id: r.get("public_id"),
                name: r.get("name"),
                is_image: is_image_mime(&mime),
                is_text: r.get::<i64, _>("is_text") != 0,
                mime_type: mime,
                size_bytes: r.get("size_bytes"),
                created_at: r.get("created_at"),
                updated_at: r.get("updated_at"),
            }
        })
        .collect())
}

pub async fn save_project_file(
    files: &FileService,
    user_id: i64,
    project_id: i64,
    raw_name: &str,
    bytes: &[u8],
    mime_override: Option<&str>,
) -> ApiResult<ProjectFile> {
    let name = sanitize_name(raw_name)
        .ok_or_else(|| ApiError::bad("file_name_invalid", "invalid file name"))?;
    if bytes.is_empty() {
        return Err(ApiError::bad("file_empty", "file is empty"));
    }
    files.check_quotas(user_id, bytes.len()).await?;

    let mime = mime_override
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "application/octet-stream")
        .map(String::from)
        .unwrap_or_else(|| guess_mime(&name, bytes));
    let extracted = extract_text(&name, &mime, bytes);
    let sha = sha256_hex(bytes);
    let ts = now();

    let existing = sqlx::query(
        "SELECT id, public_id, storage_relpath, created_at FROM project_files
         WHERE project_id = ? AND user_id = ? AND name = ?",
    )
    .bind(project_id)
    .bind(user_id)
    .bind(&name)
    .fetch_optional(files.pool())
    .await?;

    let (file_id, public_id, created_at) = match existing {
        Some(row) => {
            let fid: i64 = row.get("id");
            let pid: String = row.get("public_id");
            let old_rel: String = row.get("storage_relpath");
            let cat: i64 = row.get("created_at");
            let ext = safe_ext(&name);
            let relpath = format!("u{user_id}/p{project_id}/{pid}.{ext}");
            files.put_blob(&relpath, bytes)?;
            if old_rel != relpath {
                files.delete_blob(&old_rel);
            }
            sqlx::query(
                "UPDATE project_files
                 SET mime_type = ?, size_bytes = ?, sha256 = ?, storage_relpath = ?,
                     extracted_text = ?, updated_at = ?
                 WHERE id = ?",
            )
            .bind(&mime)
            .bind(bytes.len() as i64)
            .bind(&sha)
            .bind(&relpath)
            .bind(&extracted)
            .bind(ts)
            .bind(fid)
            .execute(files.pool())
            .await?;
            (fid, pid, cat)
        }
        None => {
            let pid = crate::auth::new_token()[..24].to_string();
            let ext = safe_ext(&name);
            let relpath = format!("u{user_id}/p{project_id}/{pid}.{ext}");
            files.put_blob(&relpath, bytes)?;
            let res = sqlx::query(
                "INSERT INTO project_files
                    (public_id, user_id, project_id, name, mime_type, size_bytes, sha256,
                     storage_relpath, extracted_text, created_at, updated_at)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            )
            .bind(&pid)
            .bind(user_id)
            .bind(project_id)
            .bind(&name)
            .bind(&mime)
            .bind(bytes.len() as i64)
            .bind(&sha)
            .bind(&relpath)
            .bind(&extracted)
            .bind(ts)
            .bind(ts)
            .execute(files.pool())
            .await?;
            (res.last_insert_rowid(), pid, ts)
        }
    };

    let _ = sqlx::query("DELETE FROM project_file_text_fts WHERE file_id = ?")
        .bind(file_id)
        .execute(files.pool())
        .await;
    if let Some(ref text) = extracted {
        sqlx::query(
            "INSERT INTO project_file_text_fts (file_id, project_id, name, content)
             VALUES (?, ?, ?, ?)",
        )
        .bind(file_id)
        .bind(project_id)
        .bind(&name)
        .bind(text)
        .execute(files.pool())
        .await?;
    }

    let _ = sqlx::query("UPDATE projects SET updated_at = ? WHERE id = ?")
        .bind(ts)
        .bind(project_id)
        .execute(files.pool())
        .await;

    Ok(ProjectFile {
        id: public_id,
        name,
        is_image: is_image_mime(&mime),
        is_text: extracted.is_some(),
        mime_type: mime,
        size_bytes: bytes.len() as i64,
        created_at,
        updated_at: ts,
    })
}

pub async fn read_project_file_bytes(
    files: &FileService,
    user_id: i64,
    public_id: &str,
) -> ApiResult<(String, String, Vec<u8>)> {
    let row = sqlx::query(
        "SELECT name, mime_type, storage_relpath FROM project_files
         WHERE user_id = ? AND public_id = ?",
    )
    .bind(user_id)
    .bind(public_id)
    .fetch_optional(files.pool())
    .await?
    .ok_or(ApiError::NotFound)?;
    let name: String = row.get("name");
    let mime: String = row.get("mime_type");
    let rel: String = row.get("storage_relpath");
    let bytes = files.get_blob(&rel)?;
    Ok((name, mime, bytes))
}

pub async fn delete_project_file(
    files: &FileService,
    user_id: i64,
    public_id: &str,
) -> ApiResult<()> {
    let row = sqlx::query(
        "SELECT id, storage_relpath FROM project_files WHERE user_id = ? AND public_id = ?",
    )
    .bind(user_id)
    .bind(public_id)
    .fetch_optional(files.pool())
    .await?
    .ok_or(ApiError::NotFound)?;
    let fid: i64 = row.get("id");
    let rel: String = row.get("storage_relpath");
    files.delete_blob(&rel);
    let _ = sqlx::query("DELETE FROM project_file_text_fts WHERE file_id = ?")
        .bind(fid)
        .execute(files.pool())
        .await;
    sqlx::query("DELETE FROM project_files WHERE id = ?")
        .bind(fid)
        .execute(files.pool())
        .await?;
    Ok(())
}

/// Builds a deterministic, KV-prefix-cache-safe prompt section for a project:
/// includes project instructions + a manifest of project files + auto-inlined small text files
/// up to `MAX_PROJECT_INLINE_CHARS` (~6,000 tokens).
pub async fn project_prompt_block(
    pool: &SqlitePool,
    user_id: i64,
    project_id: i64,
) -> Option<String> {
    let proj = get_project(pool, user_id, project_id).await.ok()??;
    let rows = sqlx::query(
        "SELECT name, mime_type, size_bytes, extracted_text
         FROM project_files
         WHERE user_id = ? AND project_id = ?
         ORDER BY name ASC",
    )
    .bind(user_id)
    .bind(project_id)
    .fetch_all(pool)
    .await
    .ok()?;

    let mut sections: Vec<String> = Vec::new();
    if let Some(inst) = proj.instructions.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        sections.push(format!("### Project: {}\n{}", proj.name, inst));
    } else if !rows.is_empty() {
        sections.push(format!("### Project: {}", proj.name));
    } else {
        return None;
    }

    if !rows.is_empty() {
        let mut manifest = Vec::new();
        let mut inlined = Vec::new();
        let mut used_chars = 0usize;
        for r in &rows {
            let name: String = r.get("name");
            let mime: String = r.get("mime_type");
            let size: i64 = r.get("size_bytes");
            let text: Option<String> = r.get("extracted_text");
            if let Some(ref t) = text {
                let chars = t.chars().count();
                let lines = t.lines().count();
                if used_chars + chars <= MAX_PROJECT_INLINE_CHARS {
                    used_chars += chars;
                    manifest.push(format!("- {name} ({mime}, {size} bytes, {lines} lines — inlined below)"));
                    inlined.push(format!("#### Project file: {name}\n```\n{t}\n```"));
                } else {
                    manifest.push(format!(
                        "- {name} ({mime}, {size} bytes, {lines} lines — use read_file or search_files)"
                    ));
                }
            } else {
                manifest.push(format!("- {name} ({mime}, {size} bytes — binary)"));
            }
        }
        sections.push(format!(
            "Shared project knowledge files (read-only; editing one creates a chat copy):\n{}",
            manifest.join("\n")
        ));
        if !inlined.is_empty() {
            sections.push(inlined.join("\n\n"));
        }
    }

    Some(sections.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Files as FilesConfig;

    #[tokio::test]
    async fn project_crud_files_and_prefix_block() {
        let pool = crate::db::test_pool().await;
        let uid = crate::db::create_user(&pool, "alice", "hash", false, 1)
            .await
            .unwrap()
            .unwrap();
        let dir = std::env::temp_dir()
            .join(format!("kutup-proj-test-{}", &crate::auth::new_token()[..16]));
        let svc = FileService::from_config(
            &FilesConfig {
                dir: Some(dir.clone()),
                ..Default::default()
            },
            pool.clone(),
        )
        .unwrap()
        .unwrap();

        let p = create_project(&pool, uid, "Architecture", Some("Always be concise."))
            .await
            .unwrap();
        assert_eq!(p.name, "Architecture");
        assert_eq!(p.file_count, 0);

        let f = save_project_file(&svc, uid, p.id, "spec.md", b"# Spec\nUse traits.\n", None)
            .await
            .unwrap();
        assert!(f.is_text && !f.is_image);

        let block = project_prompt_block(&pool, uid, p.id).await.unwrap();
        assert!(block.contains("Always be concise."));
        assert!(block.contains("spec.md"));
        assert!(block.contains("Use traits."));

        assert!(delete_project(&pool, Some(&svc), uid, p.id).await.unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
