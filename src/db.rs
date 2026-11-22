use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{FromRow, SqlitePool};

pub async fn open(path: &Path) -> anyhow::Result<SqlitePool> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        tokio::fs::create_dir_all(dir).await?;
    }
    let opts = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .synchronous(SqliteSynchronous::Normal)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .connect_with(opts)
        .await?;
    sqlx::migrate!().run(&pool).await?;
    Ok(pool)
}

// --- users ---

#[derive(Debug, Clone, FromRow)]
pub struct UserAuth {
    pub id: i64,
    pub password_hash: String,
    pub disabled: bool,
}

/// A user as shown to admins (never includes the password hash).
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
    pub disabled: bool,
    pub created_at: i64,
    pub last_login_at: Option<i64>,
    pub conversations: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub tokens_24h: i64,
    /// Has its own limit override (custom or unlimited).
    pub has_limits: bool,
    /// Linked to an account at the sign-in provider.
    pub oidc_linked: bool,
    /// An admin allowed the provider account with this username to link at its next sign-in.
    pub oidc_link_ok: bool,
}

/// The logged-in user, resolved from a session.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct SessionUser {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
    /// Linked to an account at the sign-in provider.
    pub oidc_linked: bool,
    #[serde(skip)]
    pub last_seen: i64,
}

const USER_SELECT: &str = "SELECT u.id, u.username, u.is_admin, u.disabled, u.created_at, u.last_login_at,
        (SELECT COUNT(*) FROM conversations c WHERE c.user_id = u.id) AS conversations,
        COALESCE((SELECT SUM(e.prompt_tokens) FROM usage_events e WHERE e.user_id = u.id), 0) AS prompt_tokens,
        COALESCE((SELECT SUM(e.completion_tokens) FROM usage_events e WHERE e.user_id = u.id), 0) AS completion_tokens,
        COALESCE((SELECT SUM(e.prompt_tokens + e.completion_tokens) FROM usage_events e
                  WHERE e.user_id = u.id AND e.ts > CAST(strftime('%s', 'now') AS INTEGER) - 86400), 0) AS tokens_24h,
        EXISTS (SELECT 1 FROM limit_profiles l WHERE l.user_id = u.id) AS has_limits,
        u.oidc_sub IS NOT NULL AS oidc_linked, u.oidc_link_ok
     FROM users u";

pub async fn user_count(pool: &SqlitePool) -> sqlx::Result<i64> {
    Ok(sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?
        .0)
}

pub async fn list_users(pool: &SqlitePool) -> sqlx::Result<Vec<User>> {
    sqlx::query_as(&format!("{USER_SELECT} ORDER BY u.username"))
        .fetch_all(pool)
        .await
}

pub async fn get_user(pool: &SqlitePool, id: i64) -> sqlx::Result<Option<User>> {
    sqlx::query_as(&format!("{USER_SELECT} WHERE u.id = ?"))
        .bind(id)
        .fetch_optional(pool)
        .await
}

pub async fn user_auth(pool: &SqlitePool, username: &str) -> sqlx::Result<Option<UserAuth>> {
    sqlx::query_as("SELECT id, password_hash, disabled FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(pool)
        .await
}

pub async fn user_auth_by_id(pool: &SqlitePool, id: i64) -> sqlx::Result<Option<UserAuth>> {
    sqlx::query_as("SELECT id, password_hash, disabled FROM users WHERE id = ?")
        .bind(id)
        .fetch_optional(pool)
        .await
}

/// Returns None if the username is taken (case-insensitive).
pub async fn create_user(
    pool: &SqlitePool,
    username: &str,
    password_hash: &str,
    is_admin: bool,
    now: i64,
) -> sqlx::Result<Option<i64>> {
    let res = sqlx::query(
        "INSERT INTO users (username, password_hash, is_admin, created_at, updated_at) VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (username) DO NOTHING",
    )
    .bind(username)
    .bind(password_hash)
    .bind(is_admin)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    Ok((res.rows_affected() == 1).then(|| res.last_insert_rowid()))
}

pub async fn set_password(
    pool: &SqlitePool,
    id: i64,
    password_hash: &str,
    now: i64,
) -> sqlx::Result<bool> {
    let res = sqlx::query("UPDATE users SET password_hash = ?, updated_at = ? WHERE id = ?")
        .bind(password_hash)
        .bind(now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn set_flags(
    pool: &SqlitePool,
    id: i64,
    is_admin: Option<bool>,
    disabled: Option<bool>,
    now: i64,
) -> sqlx::Result<bool> {
    let res = sqlx::query(
        "UPDATE users SET is_admin = COALESCE(?, is_admin), disabled = COALESCE(?, disabled), updated_at = ?
         WHERE id = ?",
    )
    .bind(is_admin)
    .bind(disabled)
    .bind(now)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(res.rows_affected() == 1)
}

pub async fn delete_user(pool: &SqlitePool, id: i64) -> sqlx::Result<bool> {
    Ok(sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?
        .rows_affected()
        == 1)
}

/// Active (not disabled) admins other than `except`.
pub async fn other_active_admins(pool: &SqlitePool, except: i64) -> sqlx::Result<i64> {
    let row: (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM users WHERE is_admin = 1 AND disabled = 0 AND id != ?",
    )
    .bind(except)
    .fetch_one(pool)
    .await?;
    Ok(row.0)
}

pub async fn touch_login(pool: &SqlitePool, id: i64, now: i64) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET last_login_at = ? WHERE id = ?")
        .bind(now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

// --- sessions ---

pub async fn create_session(
    pool: &SqlitePool,
    token_hash: &str,
    user_id: i64,
    now: i64,
    expires_at: i64,
) -> sqlx::Result<()> {
    sqlx::query("INSERT INTO sessions (token_hash, user_id, created_at, last_seen, expires_at) VALUES (?, ?, ?, ?, ?)")
        .bind(token_hash)
        .bind(user_id)
        .bind(now)
        .bind(now)
        .bind(expires_at)
        .execute(pool)
        .await?;
    Ok(())
}

/// The session's user, if the session is valid and the user is not disabled.
pub async fn session_user(
    pool: &SqlitePool,
    token_hash: &str,
    now: i64,
) -> sqlx::Result<Option<SessionUser>> {
    sqlx::query_as(
        "SELECT u.id, u.username, u.is_admin, u.oidc_sub IS NOT NULL AS oidc_linked, s.last_seen FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = ? AND s.expires_at > ? AND u.disabled = 0",
    )
    .bind(token_hash)
    .bind(now)
    .fetch_optional(pool)
    .await
}

pub async fn touch_session(
    pool: &SqlitePool,
    token_hash: &str,
    now: i64,
    expires_at: i64,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE sessions SET last_seen = ?, expires_at = ? WHERE token_hash = ?")
        .bind(now)
        .bind(expires_at)
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn delete_session(pool: &SqlitePool, token_hash: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM sessions WHERE token_hash = ?")
        .bind(token_hash)
        .execute(pool)
        .await?;
    Ok(())
}

/// Logs a user out everywhere, optionally keeping one session (the caller's own).
pub async fn delete_user_sessions(
    pool: &SqlitePool,
    user_id: i64,
    keep: Option<&str>,
) -> sqlx::Result<u64> {
    let res =
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND token_hash != COALESCE(?, '')")
            .bind(user_id)
            .bind(keep)
            .execute(pool)
            .await?;
    Ok(res.rows_affected())
}

pub async fn prune_sessions(pool: &SqlitePool, now: i64) -> sqlx::Result<u64> {
    Ok(sqlx::query("DELETE FROM sessions WHERE expires_at <= ?")
        .bind(now)
        .execute(pool)
        .await?
        .rows_affected())
}

// --- conversations (always scoped to one user) ---

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Conversation {
    /// Internal only; clients see `public_id` under the name `id`.
    #[serde(skip)]
    pub id: i64,
    #[serde(rename = "id")]
    pub public_id: String,
    pub title: String,
    pub model: String,
    pub system_prompt: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Message {
    pub id: i64,
    pub role: String,
    pub content: String,
    pub reasoning: Option<String>,
    pub model: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    pub created_at: i64,
    /// Tool steps (stored as JSON text, sent to the client as JSON).
    #[serde(serialize_with = "json_text")]
    pub tools: Option<String>,
    /// Size of this reply's context as the next request will carry it: the first round's
    /// prompt plus the stored answer (tool results and reasoning are not sent again).
    pub context_tokens: Option<i64>,
}

fn json_text<S: serde::Serializer>(v: &Option<String>, s: S) -> Result<S::Ok, S::Error> {
    use serde::Serialize as _;
    v.as_deref()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .serialize(s)
}

/// A finished assistant reply, ready to store.
#[derive(Debug, Default)]
pub struct NewReply {
    pub content: String,
    pub reasoning: Option<String>,
    pub model: String,
    pub status: &'static str,
    pub error: Option<String>,
    pub prompt_tokens: Option<i64>,
    pub completion_tokens: Option<i64>,
    /// JSON array of tool steps, if tools were used.
    pub tools: Option<String>,
    pub context_tokens: Option<i64>,
}

const CONV_COLS: &str = "id, public_id, title, model, system_prompt, created_at, updated_at";
const MSG_COLS: &str = "id, role, content, reasoning, model, status, error, prompt_tokens, completion_tokens, created_at, tools, context_tokens";

pub async fn list_conversations(
    pool: &SqlitePool,
    user_id: i64,
) -> sqlx::Result<Vec<Conversation>> {
    sqlx::query_as(&format!(
        "SELECT {CONV_COLS} FROM conversations WHERE user_id = ? ORDER BY updated_at DESC, id DESC"
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn get_conversation(
    pool: &SqlitePool,
    user_id: i64,
    id: i64,
) -> sqlx::Result<Option<Conversation>> {
    sqlx::query_as(&format!(
        "SELECT {CONV_COLS} FROM conversations WHERE id = ? AND user_id = ?"
    ))
    .bind(id)
    .bind(user_id)
    .fetch_optional(pool)
    .await
}

/// The internal id of a user's conversation, from the public id in its address.
pub async fn conversation_id(
    pool: &SqlitePool,
    user_id: i64,
    public_id: &str,
) -> sqlx::Result<Option<i64>> {
    let row: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM conversations WHERE public_id = ? AND user_id = ?")
            .bind(public_id)
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(row.map(|r| r.0))
}

pub async fn create_conversation(
    pool: &SqlitePool,
    user_id: i64,
    title: &str,
    model: &str,
    system_prompt: Option<&str>,
    now: i64,
) -> sqlx::Result<Conversation> {
    sqlx::query_as(&format!(
        "INSERT INTO conversations (public_id, user_id, title, model, system_prompt, created_at, updated_at)
         VALUES (lower(hex(randomblob(8))), ?, ?, ?, ?, ?, ?) RETURNING {CONV_COLS}"
    ))
    .bind(user_id)
    .bind(title)
    .bind(model)
    .bind(system_prompt)
    .bind(now)
    .bind(now)
    .fetch_one(pool)
    .await
}

/// Updates the given fields; `system_prompt: Some(None)` clears it back to the default.
pub async fn update_conversation(
    pool: &SqlitePool,
    user_id: i64,
    id: i64,
    title: Option<&str>,
    model: Option<&str>,
    system_prompt: Option<Option<&str>>,
) -> sqlx::Result<Option<Conversation>> {
    let mut tx = pool.begin().await?;
    let exists: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM conversations WHERE id = ? AND user_id = ?")
            .bind(id)
            .bind(user_id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Ok(None);
    }
    if let Some(t) = title {
        sqlx::query("UPDATE conversations SET title = ? WHERE id = ?")
            .bind(t)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(m) = model {
        sqlx::query("UPDATE conversations SET model = ? WHERE id = ?")
            .bind(m)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    if let Some(p) = system_prompt {
        sqlx::query("UPDATE conversations SET system_prompt = ? WHERE id = ?")
            .bind(p)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    let conv = sqlx::query_as(&format!(
        "SELECT {CONV_COLS} FROM conversations WHERE id = ?"
    ))
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(conv)
}

pub async fn delete_conversation(pool: &SqlitePool, user_id: i64, id: i64) -> sqlx::Result<bool> {
    let res = sqlx::query("DELETE FROM conversations WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() > 0)
}

/// Conversation ids of a user (used to cancel running replies before deleting the user).
pub async fn conversation_ids(pool: &SqlitePool, user_id: i64) -> sqlx::Result<Vec<i64>> {
    let rows: Vec<(i64,)> = sqlx::query_as("SELECT id FROM conversations WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(pool)
        .await?;
    Ok(rows.into_iter().map(|r| r.0).collect())
}

// The message functions below take a conversation id that the caller has already checked
// belongs to the current user (via get_conversation).

pub async fn messages(pool: &SqlitePool, conversation_id: i64) -> sqlx::Result<Vec<Message>> {
    sqlx::query_as(&format!(
        "SELECT {MSG_COLS} FROM messages WHERE conversation_id = ? ORDER BY id"
    ))
    .bind(conversation_id)
    .fetch_all(pool)
    .await
}

pub async fn add_user_message(
    pool: &SqlitePool,
    conversation_id: i64,
    content: &str,
    now: i64,
) -> sqlx::Result<Message> {
    let mut tx = pool.begin().await?;
    let msg = sqlx::query_as(&format!(
        "INSERT INTO messages (conversation_id, role, content, created_at) VALUES (?, 'user', ?, ?) RETURNING {MSG_COLS}"
    ))
    .bind(conversation_id)
    .bind(content)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE conversations SET updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(conversation_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(msg)
}

pub async fn add_reply(
    pool: &SqlitePool,
    conversation_id: i64,
    r: &NewReply,
    now: i64,
) -> sqlx::Result<Message> {
    let mut tx = pool.begin().await?;
    let msg = sqlx::query_as(&format!(
        "INSERT INTO messages (conversation_id, role, content, reasoning, model, status, error,
                               prompt_tokens, completion_tokens, created_at, tools, context_tokens)
         VALUES (?, 'assistant', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING {MSG_COLS}"
    ))
    .bind(conversation_id)
    .bind(&r.content)
    .bind(&r.reasoning)
    .bind(&r.model)
    .bind(r.status)
    .bind(&r.error)
    .bind(r.prompt_tokens)
    .bind(r.completion_tokens)
    .bind(now)
    .bind(&r.tools)
    .bind(r.context_tokens)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE conversations SET updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(conversation_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(msg)
}

/// Deletes one message and everything after it in the same conversation (used by "edit"/"retry").
pub async fn truncate_from(
    pool: &SqlitePool,
    conversation_id: i64,
    message_id: i64,
) -> sqlx::Result<u64> {
    let res = sqlx::query("DELETE FROM messages WHERE conversation_id = ? AND id >= ?")
        .bind(conversation_id)
        .bind(message_id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected())
}

/// Why a provider account may not sign in (or be linked) here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OidcRefusal {
    /// Not in `allowed_groups`.
    NotAllowed,
    /// A local user with the account's username exists and is not linked to it.
    UsernameTaken,
    /// No local user and `auto_create` is off (or the account has no username).
    NoLocalUser,
    Disabled,
    /// Linking: the provider account already belongs to another local user.
    LinkedElsewhere,
    /// Linking: the local user is already linked to a provider account.
    AlreadyLinked,
}

impl OidcRefusal {
    /// Value of `login_error` / `kutup_link` in the redirect back to the frontend.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotAllowed | Self::NoLocalUser | Self::Disabled => "denied",
            Self::UsernameTaken => "username_taken",
            Self::LinkedElsewhere => "linked_elsewhere",
            Self::AlreadyLinked => "already_linked",
        }
    }
}

/// Finds or creates the local user for a Kutup sign-in.
///
/// The local user is the one linked to the account's stable subject (`sub`). The username the
/// provider reports never selects an existing local user by itself: anyone who can pick that
/// username at the provider would take the local account over. An unlinked local user with the
/// same username is linked only when an admin allowed it ([`allow_oidc_link`]); otherwise the
/// sign-in is refused, and the user links the account from a signed-in session ([`link_oidc`]).
pub async fn oidc_user(
    pool: &SqlitePool,
    c: &crate::oidc_client::Claims,
    cfg: &crate::oidc_client::OidcConfig,
    now: i64,
) -> sqlx::Result<Result<i64, OidcRefusal>> {
    if !c.allowed(cfg) {
        return Ok(Err(OidcRefusal::NotAllowed));
    }
    let mut id: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub = ?").bind(&c.sub).fetch_optional(pool).await?;
    if id.is_none() && !c.username.is_empty() {
        // one-time link an admin allowed for this username
        id = sqlx::query_scalar(
            "UPDATE OR IGNORE users SET oidc_sub = ?, oidc_link_ok = 0, updated_at = ?
             WHERE username = ? AND oidc_sub IS NULL AND oidc_link_ok = 1 RETURNING id",
        )
        .bind(&c.sub)
        .bind(now)
        .bind(&c.username)
        .fetch_optional(pool)
        .await?;
    }
    let id = match id {
        Some(i) => i,
        None if c.username.is_empty() => return Ok(Err(OidcRefusal::NoLocalUser)),
        None => {
            let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = ?)").bind(&c.username).fetch_one(pool).await?;
            if taken {
                return Ok(Err(OidcRefusal::UsernameTaken));
            }
            if !cfg.auto_create {
                return Ok(Err(OidcRefusal::NoLocalUser));
            }
            // '!' is not a valid hash: no passphrase signs this user in
            let r = sqlx::query(
                "INSERT INTO users (username, password_hash, is_admin, created_at, updated_at, oidc_sub) VALUES (?, '!', 0, ?, ?, ?)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&c.username)
            .bind(now)
            .bind(now)
            .bind(&c.sub)
            .execute(pool)
            .await?;
            if r.rows_affected() == 0 {
                // lost a race for the username
                return Ok(Err(OidcRefusal::UsernameTaken));
            }
            r.last_insert_rowid()
        }
    };
    if let Some(admin) = c.is_admin(cfg) {
        sqlx::query("UPDATE users SET is_admin = ? WHERE id = ?").bind(admin).bind(id).execute(pool).await?;
    }
    let disabled: bool = sqlx::query_scalar("SELECT disabled FROM users WHERE id = ?").bind(id).fetch_one(pool).await?;
    Ok(if disabled { Err(OidcRefusal::Disabled) } else { Ok(id) })
}

/// Links a local user to a provider account, on that user's request from a signed-in session.
pub async fn link_oidc(
    pool: &SqlitePool,
    user_id: i64,
    c: &crate::oidc_client::Claims,
    cfg: &crate::oidc_client::OidcConfig,
    now: i64,
) -> sqlx::Result<Result<(), OidcRefusal>> {
    if !c.allowed(cfg) {
        return Ok(Err(OidcRefusal::NotAllowed));
    }
    let owner: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub = ?").bind(&c.sub).fetch_optional(pool).await?;
    match owner {
        Some(o) if o == user_id => return Ok(Ok(())),
        Some(_) => return Ok(Err(OidcRefusal::LinkedElsewhere)),
        None => {}
    }
    let res = sqlx::query("UPDATE OR IGNORE users SET oidc_sub = ?, oidc_link_ok = 0, updated_at = ? WHERE id = ? AND oidc_sub IS NULL")
        .bind(&c.sub)
        .bind(now)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(if res.rows_affected() == 1 { Ok(()) } else { Err(OidcRefusal::AlreadyLinked) })
}

/// Admin action: lets the provider account with this user's username link at its next sign-in
/// (`true`), or takes that permission back (`false`). No effect on a user that is linked.
pub async fn allow_oidc_link(pool: &SqlitePool, id: i64, allow: bool, now: i64) -> sqlx::Result<bool> {
    let res = sqlx::query("UPDATE users SET oidc_link_ok = ?, updated_at = ? WHERE id = ? AND oidc_sub IS NULL")
        .bind(allow)
        .bind(now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() == 1)
}

/// Admin action: removes the link to the provider account.
pub async fn unlink_oidc(pool: &SqlitePool, id: i64, now: i64) -> sqlx::Result<bool> {
    let res = sqlx::query("UPDATE users SET oidc_sub = NULL, oidc_link_ok = 0, updated_at = ? WHERE id = ?")
        .bind(now)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(res.rows_affected() == 1)
}

#[cfg(test)]
pub async fn test_pool() -> SqlitePool {
    let opts = SqliteConnectOptions::new()
        .in_memory(true)
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await
        .unwrap();
    sqlx::migrate!().run(&pool).await.unwrap();
    pool
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(sub: &str, username: &str, groups: &[&str]) -> crate::oidc_client::Claims {
        crate::oidc_client::Claims {
            sub: sub.into(),
            username: username.into(),
            groups: groups.iter().map(|g| g.to_string()).collect(),
            ..Default::default()
        }
    }

    fn oidc_cfg(auto_create: bool) -> crate::oidc_client::OidcConfig {
        crate::oidc_client::OidcConfig {
            issuer: "https://accounts.example.com".into(),
            client_id: "chat".into(),
            client_secret_file: "/nonexistent".into(),
            label: "Kutup".into(),
            password_login: true,
            auto_create,
            admin_group: Some("admins".into()),
            allowed_groups: vec![],
        }
    }

    async fn sub_of(pool: &SqlitePool, id: i64) -> Option<String> {
        sqlx::query_scalar("SELECT oidc_sub FROM users WHERE id = ?").bind(id).fetch_one(pool).await.unwrap()
    }

    #[tokio::test]
    async fn oidc_sign_in_never_takes_over_a_local_user() {
        let pool = test_pool().await;
        let cfg = oidc_cfg(true);
        let admin = create_user(&pool, "admin", "h", true, 1).await.unwrap().unwrap();

        // a provider account that merely has the same username (any case) is refused
        for name in ["admin", "ADMIN"] {
            let c = claims("sub-evil", name, &["admins"]);
            assert_eq!(oidc_user(&pool, &c, &cfg, 2).await.unwrap(), Err(OidcRefusal::UsernameTaken));
        }
        assert_eq!(sub_of(&pool, admin).await, None);
        assert_eq!(user_count(&pool).await.unwrap(), 1);

        // a new username is created and found again by its subject, whatever it is called later
        let c = claims("sub-carol", "carol", &[]);
        let carol = oidc_user(&pool, &c, &cfg, 2).await.unwrap().unwrap();
        assert_ne!(carol, admin);
        assert!(!get_user(&pool, carol).await.unwrap().unwrap().is_admin);
        assert!(user_auth(&pool, "carol").await.unwrap().is_some_and(|u| u.password_hash == "!"));
        let renamed = claims("sub-carol", "admin", &["admins"]);
        assert_eq!(oidc_user(&pool, &renamed, &cfg, 3).await.unwrap(), Ok(carol));
        assert!(get_user(&pool, carol).await.unwrap().unwrap().is_admin, "group sync");

        // without auto_create an unknown account is refused, and so is one without a username
        let off = oidc_cfg(false);
        assert_eq!(oidc_user(&pool, &claims("sub-dave", "dave", &[]), &off, 4).await.unwrap(), Err(OidcRefusal::NoLocalUser));
        assert_eq!(oidc_user(&pool, &claims("sub-x", "", &[]), &cfg, 4).await.unwrap(), Err(OidcRefusal::NoLocalUser));

        // allowed_groups
        let mut only = oidc_cfg(true);
        only.allowed_groups = vec!["family".into()];
        assert_eq!(oidc_user(&pool, &c, &only, 4).await.unwrap(), Err(OidcRefusal::NotAllowed));

        // disabled users stay out
        set_flags(&pool, carol, None, Some(true), 5).await.unwrap();
        assert_eq!(oidc_user(&pool, &c, &cfg, 5).await.unwrap(), Err(OidcRefusal::Disabled));
    }

    #[tokio::test]
    async fn oidc_links_are_explicit() {
        let pool = test_pool().await;
        let cfg = oidc_cfg(false);
        let alice = create_user(&pool, "alice", "h", false, 1).await.unwrap().unwrap();
        let bob = create_user(&pool, "bob", "h", false, 1).await.unwrap().unwrap();

        // by the user, from a signed-in session
        let a = claims("sub-a", "whatever", &[]);
        assert_eq!(link_oidc(&pool, alice, &a, &cfg, 2).await.unwrap(), Ok(()));
        assert_eq!(link_oidc(&pool, alice, &a, &cfg, 2).await.unwrap(), Ok(()), "again is fine");
        assert_eq!(link_oidc(&pool, bob, &a, &cfg, 2).await.unwrap(), Err(OidcRefusal::LinkedElsewhere));
        assert_eq!(link_oidc(&pool, alice, &claims("sub-a2", "alice", &[]), &cfg, 2).await.unwrap(), Err(OidcRefusal::AlreadyLinked));
        assert_eq!(oidc_user(&pool, &a, &cfg, 3).await.unwrap(), Ok(alice));
        assert!(get_user(&pool, alice).await.unwrap().unwrap().oidc_linked);
        assert!(!allow_oidc_link(&pool, alice, true, 3).await.unwrap(), "already linked");

        // by an admin: the next sign-in with that username links, once
        let b = claims("sub-b", "bob", &[]);
        assert_eq!(oidc_user(&pool, &b, &cfg, 3).await.unwrap(), Err(OidcRefusal::UsernameTaken));
        assert!(allow_oidc_link(&pool, bob, true, 3).await.unwrap());
        assert!(get_user(&pool, bob).await.unwrap().unwrap().oidc_link_ok);
        assert_eq!(oidc_user(&pool, &b, &cfg, 4).await.unwrap(), Ok(bob));
        let u = get_user(&pool, bob).await.unwrap().unwrap();
        assert!(u.oidc_linked && !u.oidc_link_ok);
        assert_eq!(oidc_user(&pool, &claims("sub-b2", "bob", &[]), &cfg, 5).await.unwrap(), Err(OidcRefusal::UsernameTaken));

        // unlinking
        assert!(unlink_oidc(&pool, bob, 6).await.unwrap());
        assert_eq!(sub_of(&pool, bob).await, None);
        assert_eq!(oidc_user(&pool, &b, &cfg, 7).await.unwrap(), Err(OidcRefusal::UsernameTaken));
    }

    #[tokio::test]
    async fn users_and_isolation() {
        let pool = test_pool().await;
        let a = create_user(&pool, "Alice", "h", true, 1)
            .await
            .unwrap()
            .unwrap();
        let b = create_user(&pool, "bob", "h", false, 1)
            .await
            .unwrap()
            .unwrap();
        assert!(
            create_user(&pool, "alice", "h", false, 1)
                .await
                .unwrap()
                .is_none(),
            "usernames are case-insensitive"
        );
        assert_eq!(user_auth(&pool, "ALICE").await.unwrap().unwrap().id, a);

        let c = create_conversation(&pool, a, "New chat", "m", None, 10)
            .await
            .unwrap();
        assert!(
            get_conversation(&pool, b, c.id).await.unwrap().is_none(),
            "bob cannot see alice's chat"
        );
        assert!(
            update_conversation(&pool, b, c.id, Some("x"), None, None)
                .await
                .unwrap()
                .is_none()
        );
        assert!(!delete_conversation(&pool, b, c.id).await.unwrap());
        assert!(list_conversations(&pool, b).await.unwrap().is_empty());

        add_user_message(&pool, c.id, "hi", 11).await.unwrap();
        let r = NewReply {
            content: "yo".into(),
            model: "m".into(),
            status: "done",
            prompt_tokens: Some(7),
            completion_tokens: Some(3),
            ..Default::default()
        };
        add_reply(&pool, c.id, &r, 12).await.unwrap();
        crate::limits::record(&pool, a, 12, 7, 3, "m")
            .await
            .unwrap();
        let alice = get_user(&pool, a).await.unwrap().unwrap();
        assert_eq!(
            (
                alice.conversations,
                alice.prompt_tokens,
                alice.completion_tokens
            ),
            (1, 7, 3)
        );

        assert_eq!(other_active_admins(&pool, a).await.unwrap(), 0);
        set_flags(&pool, b, Some(true), None, 20).await.unwrap();
        assert_eq!(other_active_admins(&pool, a).await.unwrap(), 1);
        set_flags(&pool, b, None, Some(true), 21).await.unwrap();
        assert_eq!(
            other_active_admins(&pool, a).await.unwrap(),
            0,
            "disabled admins do not count"
        );

        assert!(delete_user(&pool, a).await.unwrap());
        assert!(
            get_conversation(&pool, a, c.id).await.unwrap().is_none(),
            "chats are deleted with the user"
        );
        assert!(messages(&pool, c.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn sessions() {
        let pool = test_pool().await;
        let u = create_user(&pool, "u", "h", false, 1)
            .await
            .unwrap()
            .unwrap();
        create_session(&pool, "s1", u, 100, 200).await.unwrap();
        create_session(&pool, "s2", u, 100, 200).await.unwrap();
        assert_eq!(
            session_user(&pool, "s1", 150)
                .await
                .unwrap()
                .unwrap()
                .username,
            "u"
        );
        assert!(
            session_user(&pool, "s1", 200).await.unwrap().is_none(),
            "expired"
        );

        set_flags(&pool, u, None, Some(true), 150).await.unwrap();
        assert!(
            session_user(&pool, "s1", 150).await.unwrap().is_none(),
            "disabled user"
        );
        set_flags(&pool, u, None, Some(false), 150).await.unwrap();

        assert_eq!(delete_user_sessions(&pool, u, Some("s1")).await.unwrap(), 1);
        assert!(session_user(&pool, "s1", 150).await.unwrap().is_some());
        assert_eq!(delete_user_sessions(&pool, u, None).await.unwrap(), 1);
        assert_eq!(prune_sessions(&pool, 1000).await.unwrap(), 0);
    }
}
