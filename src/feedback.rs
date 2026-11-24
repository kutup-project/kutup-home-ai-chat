//! Feedback from the sidebar ("Send feedback"): a bug, a feature request or
//! anything else, for this server's administrators, who mark it done,
//! dismiss it or delete it. Nothing is sent anywhere else.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{FromRow, SqlitePool};

use crate::api::AppState;
use crate::auth::{AdminUser, CurrentUser};
use crate::error::{ApiError, ApiResult};
use crate::now;

const KINDS: [&str; 3] = ["bug", "feature", "other"];
const MAX_MESSAGE_CHARS: usize = 5000;
/// What the form may add; each is shown to the sender before sending.
const DETAIL_KEYS: [&str; 4] = ["version", "browser", "language", "screen"];
const MAX_DETAIL_CHARS: usize = 300;
/// At most this many sent per user per hour.
const PER_HOUR: i64 = 10;

#[derive(Deserialize)]
pub struct SendFeedback {
    kind: String,
    message: String,
    #[serde(default)]
    details: Option<Map<String, Value>>,
}

fn clean_details(details: Option<Map<String, Value>>) -> ApiResult<Option<String>> {
    let Some(details) = details else {
        return Ok(None);
    };
    let mut kept = Map::new();
    for (key, value) in details {
        if !DETAIL_KEYS.contains(&key.as_str()) {
            return Err(ApiError::bad("feedback_unknown_detail", "unknown detail"));
        }
        let Value::String(text) = value else {
            return Err(ApiError::bad("feedback_detail_not_text", "details are text"));
        };
        if text.chars().count() > MAX_DETAIL_CHARS {
            return Err(ApiError::bad("feedback_detail_too_long", "a detail is too long").param("max", MAX_DETAIL_CHARS));
        }
        kept.insert(key, Value::String(text));
    }
    Ok((!kept.is_empty()).then(|| Value::Object(kept).to_string()))
}

/// `POST /api/feedback`
pub async fn send(
    u: CurrentUser,
    State(st): State<AppState>,
    Json(req): Json<SendFeedback>,
) -> ApiResult<StatusCode> {
    if !KINDS.contains(&req.kind.as_str()) {
        return Err(ApiError::bad("feedback_unknown_kind", "unknown kind"));
    }
    let message = req.message.trim();
    if message.is_empty() {
        return Err(ApiError::bad("feedback_empty", "the message is empty"));
    }
    if message.chars().count() > MAX_MESSAGE_CHARS {
        return Err(ApiError::bad("feedback_too_long", "the message is too long").param("max", MAX_MESSAGE_CHARS));
    }
    let details = clean_details(req.details)?;
    let t = now();
    let recent: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM feedback WHERE user_id = ?1 AND created_at > ?2")
            .bind(u.user.id)
            .bind(t - 3600)
            .fetch_one(&st.pool)
            .await?;
    if recent >= PER_HOUR {
        return Err(ApiError::TooManyRequests);
    }
    sqlx::query(
        "INSERT INTO feedback (user_id, kind, message, details, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
    )
    .bind(u.user.id)
    .bind(&req.kind)
    .bind(message)
    .bind(details)
    .bind(t)
    .execute(&st.pool)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, FromRow)]
pub struct Item {
    id: i64,
    user_id: Option<i64>,
    username: Option<String>,
    kind: String,
    message: String,
    /// Stored as JSON text, sent as an object.
    #[serde(serialize_with = "as_json")]
    details: Option<String>,
    created_at: i64,
    resolved_at: Option<i64>,
    resolution: Option<String>,
}

fn as_json<S: serde::Serializer>(text: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
    let value: Option<Value> = text.as_deref().and_then(|t| serde_json::from_str(t).ok());
    value.serialize(s)
}

#[derive(Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    status: Option<String>,
}

async fn list(pool: &SqlitePool, resolved: bool) -> sqlx::Result<Vec<Item>> {
    sqlx::query_as(
        "SELECT f.id, f.user_id, u.username, f.kind, f.message, f.details, f.created_at,
                f.resolved_at, f.resolution
         FROM feedback f LEFT JOIN users u ON u.id = f.user_id
         WHERE (f.resolved_at IS NOT NULL) = ?1
         ORDER BY COALESCE(f.resolved_at, f.created_at) DESC
         LIMIT 500",
    )
    .bind(resolved)
    .fetch_all(pool)
    .await
}

/// `GET /api/admin/feedback?status=open|resolved`
pub async fn admin_list(
    _a: AdminUser,
    State(st): State<AppState>,
    Query(q): Query<ListQuery>,
) -> ApiResult<Json<Vec<Item>>> {
    let resolved = match q.status.as_deref() {
        None | Some("open") => false,
        Some("resolved") => true,
        Some(_) => return Err(ApiError::bad("feedback_unknown_status", "unknown status")),
    };
    Ok(Json(list(&st.pool, resolved).await?))
}

#[derive(Deserialize)]
pub struct Resolve {
    resolution: String,
}

/// `POST /api/admin/feedback/{id}/resolve` with `done` or `dismissed`.
pub async fn admin_resolve(
    _a: AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(r): Json<Resolve>,
) -> ApiResult<StatusCode> {
    if !["done", "dismissed"].contains(&r.resolution.as_str()) {
        return Err(ApiError::bad("feedback_unknown_resolution", "unknown resolution"));
    }
    let done = sqlx::query(
        "UPDATE feedback SET resolved_at = ?1, resolution = ?2 WHERE id = ?3 AND resolved_at IS NULL",
    )
    .bind(now())
    .bind(&r.resolution)
    .bind(id)
    .execute(&st.pool)
    .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/admin/feedback/{id}`
pub async fn admin_delete(
    _a: AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let done = sqlx::query("DELETE FROM feedback WHERE id = ?1")
        .bind(id)
        .execute(&st.pool)
        .await?;
    if done.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn details_are_checked() {
        let ok: Map<String, Value> = serde_json::from_str(r#"{"browser":"Firefox"}"#).unwrap();
        assert_eq!(
            clean_details(Some(ok)).unwrap().as_deref(),
            Some(r#"{"browser":"Firefox"}"#)
        );
        let unknown: Map<String, Value> = serde_json::from_str(r#"{"url":"x"}"#).unwrap();
        assert!(clean_details(Some(unknown)).is_err());
        let not_text: Map<String, Value> = serde_json::from_str(r#"{"screen":5}"#).unwrap();
        assert!(clean_details(Some(not_text)).is_err());
        assert_eq!(clean_details(Some(Map::new())).unwrap(), None);
    }

    #[tokio::test]
    async fn lists_open_and_resolved_and_survives_user_deletion() {
        let pool = db::test_pool().await;
        let a = db::create_user(&pool, "a", "h", false, 1)
            .await
            .unwrap()
            .unwrap();
        sqlx::query("INSERT INTO feedback (user_id, kind, message, details, created_at) VALUES (?1, 'bug', 'broken', '{\"screen\":\"1x1\"}', 5)")
            .bind(a)
            .execute(&pool)
            .await
            .unwrap();
        let open = list(&pool, false).await.unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].username.as_deref(), Some("a"));
        let json = serde_json::to_value(&open[0]).unwrap();
        assert_eq!(json["details"]["screen"], "1x1");
        assert!(list(&pool, true).await.unwrap().is_empty());

        sqlx::query("UPDATE feedback SET resolved_at = 9, resolution = 'done'")
            .execute(&pool)
            .await
            .unwrap();
        db::delete_user(&pool, a).await.unwrap();
        let resolved = list(&pool, true).await.unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].user_id, None, "kept without its sender");
    }
}
