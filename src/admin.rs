//! Admin-only user management under /api/admin.
//!
//! Rules: admins cannot demote, disable or delete themselves (so there is always someone who can
//! fix things), and the last active admin can never be removed. Disabling a user or resetting their
//! passphrase logs them out everywhere.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::AppState;
use crate::auth::{self, AdminUser};
use crate::db::{self, User};
use crate::error::{ApiError, ApiResult};
use crate::limits::{self, Limits};
use crate::now;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/users", get(list_users).post(create_user))
        .route("/users/{id}", patch(update_user).delete(delete_user))
        .route("/users/{id}/kutup-link", put(link_user).delete(unlink_user))
        .route("/limits", get(get_default_limits).put(put_default_limits))
        .route(
            "/users/{id}/limits",
            get(get_user_limits)
                .put(put_user_limits)
                .delete(delete_user_limits),
        )
        .route("/feedback", get(crate::feedback::admin_list))
        .route(
            "/feedback/{id}/resolve",
            post(crate::feedback::admin_resolve),
        )
        .route("/feedback/{id}", delete(crate::feedback::admin_delete))
}

async fn list_users(_a: AdminUser, State(st): State<AppState>) -> ApiResult<Json<Vec<User>>> {
    Ok(Json(db::list_users(&st.pool).await?))
}

#[derive(Deserialize)]
struct CreateBody {
    username: String,
    password: String,
    #[serde(default)]
    is_admin: bool,
}

async fn create_user(
    _a: AdminUser,
    State(st): State<AppState>,
    Json(b): Json<CreateBody>,
) -> ApiResult<(StatusCode, Json<User>)> {
    let username = b.username.trim();
    auth::check_username(username)?;
    auth::check_new_password(&b.password)?;
    let hash = auth::hash_password_async(b.password).await?;
    let id = db::create_user(&st.pool, username, &hash, b.is_admin, now())
        .await?
        .ok_or(ApiError::conflict("username_taken", "username is taken"))?;
    let user = db::get_user(&st.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok((StatusCode::CREATED, Json(user)))
}

#[derive(Deserialize)]
struct UpdateBody {
    is_admin: Option<bool>,
    disabled: Option<bool>,
    /// New passphrase set by the admin (the user should change it after logging in).
    password: Option<String>,
}

async fn update_user(
    AdminUser(me): AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(b): Json<UpdateBody>,
) -> ApiResult<Json<User>> {
    let target = db::get_user(&st.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    if id == me.user.id && (b.is_admin == Some(false) || b.disabled == Some(true)) {
        return Err(ApiError::conflict(
            "cannot_demote_self",
            "you cannot remove your own admin rights or disable yourself",
        ));
    }
    let loses_admin = target.is_admin
        && !target.disabled
        && (b.is_admin == Some(false) || b.disabled == Some(true));
    if loses_admin && db::other_active_admins(&st.pool, id).await? == 0 {
        return Err(ApiError::conflict("last_admin", "at least one active admin must remain"));
    }

    let now = now();
    if let Some(p) = b.password {
        if id == me.user.id {
            return Err(ApiError::bad(
                "own_passphrase_in_settings",
                "change your own passphrase in your account settings",
            ));
        }
        auth::check_new_password(&p)?;
        let hash = auth::hash_password_async(p).await?;
        db::set_password(&st.pool, id, &hash, now).await?;
        db::delete_user_sessions(&st.pool, id, None).await?;
    }
    if b.is_admin.is_some() || b.disabled.is_some() {
        db::set_flags(&st.pool, id, b.is_admin, b.disabled, now).await?;
    }
    if b.disabled == Some(true) {
        db::delete_user_sessions(&st.pool, id, None).await?;
        cancel_running(&st, id).await?;
    }
    Ok(Json(
        db::get_user(&st.pool, id)
            .await?
            .ok_or(ApiError::NotFound)?,
    ))
}

async fn delete_user(
    AdminUser(me): AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if id == me.user.id {
        return Err(ApiError::conflict("cannot_delete_self", "you cannot delete yourself"));
    }
    let target = db::get_user(&st.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    if target.is_admin && !target.disabled && db::other_active_admins(&st.pool, id).await? == 0 {
        return Err(ApiError::conflict("last_admin", "at least one active admin must remain"));
    }
    cancel_running(&st, id).await?;
    // sessions, chats and messages go with the user (ON DELETE CASCADE)
    db::delete_user(&st.pool, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct LinkBody {
    /// The account's stable subject (`sub`) at the provider.
    subject: String,
}

/// Links a local user to a Kutup account by its subject.
async fn link_user(
    AdminUser(me): AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(b): Json<LinkBody>,
) -> ApiResult<StatusCode> {
    if st.oidc.is_none() {
        return Err(ApiError::NotFound);
    }
    let subject = b.subject.trim();
    if subject.is_empty() || subject.chars().count() > 255 || subject.chars().any(char::is_control) {
        return Err(ApiError::bad("invalid_subject", "subject: 1-255 characters").param("max", 255));
    }
    match db::link_oidc(&st.pool, id, subject, now()).await? {
        Ok(()) => {
            tracing::info!(user_id = id, sub = %subject, admin = %me.user.username, "user linked to a Kutup account by an admin");
            Ok(StatusCode::NO_CONTENT)
        }
        Err(why) => Err(ApiError::link_refused(why)),
    }
}

/// Removes a user's link: their Kutup sessions end and their next Kutup sign-in is refused
/// until they are linked again.
async fn unlink_user(
    AdminUser(me): AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    if st.oidc.is_none() || !db::unlink_oidc(&st.pool, id, now()).await? {
        return Err(ApiError::NotFound);
    }
    tracing::info!(user_id = id, admin = %me.user.username, "Kutup account link removed by an admin");
    Ok(StatusCode::NO_CONTENT)
}

/// Stops replies that are still streaming for one user's conversations.
async fn cancel_running(st: &AppState, user_id: i64) -> ApiResult<()> {
    let ids = db::conversation_ids(&st.pool, user_id).await?;
    let running = st.running.lock().unwrap();
    for id in ids {
        if let Some(token) = running.get(&id) {
            token.cancel();
        }
    }
    Ok(())
}

// --- usage limits ---

async fn get_default_limits(_a: AdminUser, State(st): State<AppState>) -> ApiResult<Json<Limits>> {
    Ok(Json(limits::default_limits(&st.pool).await?))
}

async fn put_default_limits(
    _a: AdminUser,
    State(st): State<AppState>,
    Json(l): Json<Limits>,
) -> ApiResult<Json<Limits>> {
    l.validate()?;
    limits::set_default(&st.pool, &l).await?;
    Ok(Json(limits::default_limits(&st.pool).await?))
}

/// A user's override (null when they use the defaults), what applies to them, and their usage.
async fn get_user_limits(
    _a: AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<Json<Value>> {
    let user = db::get_user(&st.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let over = limits::user_override(&st.pool, id).await?;
    let eff = limits::effective(&st.pool, id, user.is_admin).await?;
    let usage = limits::usage(&st.pool, id, now()).await?;
    Ok(Json(
        json!({ "override": over, "effective": eff, "usage": usage, "is_admin": user.is_admin }),
    ))
}

async fn put_user_limits(
    _a: AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
    Json(l): Json<Limits>,
) -> ApiResult<StatusCode> {
    db::get_user(&st.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    l.validate()?;
    limits::set_override(&st.pool, id, &l).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_user_limits(
    _a: AdminUser,
    State(st): State<AppState>,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    db::get_user(&st.pool, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    limits::clear_override(&st.pool, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
