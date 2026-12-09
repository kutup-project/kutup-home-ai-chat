use std::path::Path;
use std::time::Duration;

use kutup_home_oidc_client::{Identity, LinkRefusal, OidcConfig, SignInRefusal};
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
    /// Linked to an account at the sign-in provider ("Sign in with Kutup").
    pub kutup_linked: bool,
}

/// The logged-in user, resolved from a session.
#[derive(Debug, Clone, Serialize, FromRow)]
pub struct SessionUser {
    pub id: i64,
    pub username: String,
    pub is_admin: bool,
    /// Linked to an account at the sign-in provider (reported as `kutup.linked` by /api/me).
    #[serde(skip)]
    pub kutup_linked: bool,
    #[serde(skip)]
    pub last_seen: i64,
    /// Fixed end of the session (sessions that began with Kutup sign-in).
    #[serde(skip)]
    pub absolute_expires_at: Option<i64>,
}

/// What a session that began with Kutup sign-in carries.
#[derive(Debug, Clone, Copy)]
pub struct OidcSession<'a> {
    /// The session is never valid after this, however active it is.
    pub absolute_expires_at: i64,
    /// The ID token as issued; lets signing out end the provider's session too.
    pub id_token: &'a str,
}

macro_rules! user_select {
    () => {
        "SELECT u.id, u.username, u.is_admin, u.disabled, u.created_at, u.last_login_at,
        (SELECT COUNT(*) FROM conversations c WHERE c.user_id = u.id) AS conversations,
        COALESCE((SELECT SUM(e.prompt_tokens) FROM usage_events e WHERE e.user_id = u.id), 0) AS prompt_tokens,
        COALESCE((SELECT SUM(e.completion_tokens) FROM usage_events e WHERE e.user_id = u.id), 0) AS completion_tokens,
        COALESCE((SELECT SUM(e.prompt_tokens + e.completion_tokens) FROM usage_events e
                  WHERE e.user_id = u.id AND e.ts > CAST(strftime('%s', 'now') AS INTEGER) - 86400), 0) AS tokens_24h,
        EXISTS (SELECT 1 FROM limit_profiles l WHERE l.user_id = u.id) AS has_limits,
        u.oidc_sub IS NOT NULL AS kutup_linked
     FROM users u"
    };
}

pub async fn user_count(pool: &SqlitePool) -> sqlx::Result<i64> {
    Ok(sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?
        .0)
}

pub async fn list_users(pool: &SqlitePool) -> sqlx::Result<Vec<User>> {
    sqlx::query_as(concat!(user_select!(), " ORDER BY u.username"))
        .fetch_all(pool)
        .await
}

pub async fn get_user(pool: &SqlitePool, id: i64) -> sqlx::Result<Option<User>> {
    sqlx::query_as(concat!(user_select!(), " WHERE u.id = ?"))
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

/// `oidc` is set for a session that began with Kutup sign-in: it has a fixed end, whatever
/// `expires_at` (the sliding expiry) says, and keeps the ID token.
pub async fn create_session(
    pool: &SqlitePool,
    token_hash: &str,
    user_id: i64,
    now: i64,
    expires_at: i64,
    oidc: Option<OidcSession<'_>>,
) -> sqlx::Result<()> {
    let absolute = oidc.map(|o| o.absolute_expires_at);
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, created_at, last_seen, expires_at, absolute_expires_at, id_token)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(token_hash)
    .bind(user_id)
    .bind(now)
    .bind(now)
    .bind(absolute.map_or(expires_at, |a| a.min(expires_at)))
    .bind(absolute)
    .bind(oidc.map(|o| o.id_token))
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
        "SELECT u.id, u.username, u.is_admin, u.oidc_sub IS NOT NULL AS kutup_linked, s.last_seen, s.absolute_expires_at
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = ?1 AND s.expires_at > ?2
           AND (s.absolute_expires_at IS NULL OR s.absolute_expires_at > ?2) AND u.disabled = 0",
    )
    .bind(token_hash)
    .bind(now)
    .fetch_optional(pool)
    .await
}

/// The ID token of a session that began with Kutup sign-in.
pub async fn session_id_token(pool: &SqlitePool, token_hash: &str) -> sqlx::Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>("SELECT id_token FROM sessions WHERE token_hash = ?")
        .bind(token_hash)
        .fetch_optional(pool)
        .await?
        .flatten())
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
    Ok(sqlx::query("DELETE FROM sessions WHERE expires_at <= ?1 OR absolute_expires_at <= ?1")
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
    #[serde(skip)]
    pub project_id: Option<i64>,
    #[serde(rename = "project_id", skip_serializing_if = "Option::is_none")]
    pub project_public_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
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

macro_rules! conv_select {
    () => {
        "SELECT c.id, c.public_id, c.title, c.model, c.system_prompt,
                c.project_id, p.public_id AS project_public_id, p.name AS project_name,
                c.created_at, c.updated_at
         FROM conversations c
         LEFT JOIN projects p ON p.id = c.project_id"
    };
}
macro_rules! msg_cols {
    () => {
        "id, role, content, reasoning, model, status, error, prompt_tokens, completion_tokens, created_at, tools, context_tokens"
    };
}

pub async fn list_conversations(
    pool: &SqlitePool,
    user_id: i64,
) -> sqlx::Result<Vec<Conversation>> {
    sqlx::query_as(concat!(
        conv_select!(),
        " WHERE c.user_id = ? ORDER BY c.updated_at DESC, c.id DESC"
    ))
    .bind(user_id)
    .fetch_all(pool)
    .await
}

pub async fn list_project_conversations(
    pool: &SqlitePool,
    user_id: i64,
    project_id: i64,
) -> sqlx::Result<Vec<Conversation>> {
    sqlx::query_as(concat!(
        conv_select!(),
        " WHERE c.user_id = ? AND c.project_id = ? ORDER BY c.updated_at DESC, c.id DESC"
    ))
    .bind(user_id)
    .bind(project_id)
    .fetch_all(pool)
    .await
}

pub async fn get_conversation(
    pool: &SqlitePool,
    user_id: i64,
    id: i64,
) -> sqlx::Result<Option<Conversation>> {
    sqlx::query_as(concat!(
        conv_select!(),
        " WHERE c.id = ? AND c.user_id = ?"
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
    create_conversation_in_project(pool, user_id, title, model, system_prompt, None, now).await
}

pub async fn create_conversation_in_project(
    pool: &SqlitePool,
    user_id: i64,
    title: &str,
    model: &str,
    system_prompt: Option<&str>,
    project_id: Option<i64>,
    now: i64,
) -> sqlx::Result<Conversation> {
    let res = sqlx::query(
        "INSERT INTO conversations (public_id, user_id, title, model, system_prompt, project_id, created_at, updated_at)
         VALUES (lower(hex(randomblob(8))), ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(title)
    .bind(model)
    .bind(system_prompt)
    .bind(project_id)
    .bind(now)
    .bind(now)
    .execute(pool)
    .await?;
    sqlx::query_as(concat!(conv_select!(), " WHERE c.id = ?"))
        .bind(res.last_insert_rowid())
        .fetch_one(pool)
        .await
}

pub async fn set_conversation_project(
    pool: &SqlitePool,
    user_id: i64,
    id: i64,
    project_id: Option<i64>,
) -> sqlx::Result<Option<Conversation>> {
    let res = sqlx::query("UPDATE conversations SET project_id = ? WHERE id = ? AND user_id = ?")
        .bind(project_id)
        .bind(id)
        .bind(user_id)
        .execute(pool)
        .await?;
    if res.rows_affected() == 0 {
        return Ok(None);
    }
    get_conversation(pool, user_id, id).await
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
    let conv = sqlx::query_as(concat!(conv_select!(), " WHERE c.id = ?"))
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
    sqlx::query_as(concat!(
        "SELECT ",
        msg_cols!(),
        " FROM messages WHERE conversation_id = ? ORDER BY id"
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
    let msg = sqlx::query_as(concat!(
        "INSERT INTO messages (conversation_id, role, content, created_at) VALUES (?, 'user', ?, ?) RETURNING ",
        msg_cols!()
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
    let msg = sqlx::query_as(concat!(
        "INSERT INTO messages (conversation_id, role, content, reasoning, model, status, error,
                               prompt_tokens, completion_tokens, created_at, tools, context_tokens)
         VALUES (?, 'assistant', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING ",
        msg_cols!()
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

/// Finds or creates the local user for a Kutup sign-in.
///
/// The local user is the one linked to the account's stable subject (`oidc_sub`). The username
/// the provider reports only names a user created here at the first sign-in; it never selects
/// an existing local user, or whoever picks that name at the provider would take the account
/// over. An existing user is linked on purpose: from its own signed-in session, or by an admin
/// ([`link_oidc`]).
pub async fn oidc_user(
    pool: &SqlitePool,
    who: &Identity,
    cfg: &OidcConfig,
    now: i64,
) -> sqlx::Result<Result<i64, SignInRefusal>> {
    if !who.allowed(cfg) {
        return Ok(Err(SignInRefusal::NotAllowed));
    }
    let linked: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub = ?").bind(&who.subject).fetch_optional(pool).await?;
    let id = match linked {
        Some(i) => i,
        None => {
            let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users WHERE username = ?)").bind(&who.username).fetch_one(pool).await?;
            let new = match who.new_user(cfg, crate::auth::check_username(&who.username).is_ok(), taken) {
                Ok(n) => n,
                Err(why) => return Ok(Err(why)),
            };
            // '!' is not a valid hash: no passphrase signs this user in
            let r = sqlx::query(
                "INSERT INTO users (username, password_hash, is_admin, created_at, updated_at, oidc_sub) VALUES (?, '!', ?, ?, ?, ?)
                 ON CONFLICT DO NOTHING",
            )
            .bind(&new.username)
            .bind(new.is_admin)
            .bind(now)
            .bind(now)
            .bind(&who.subject)
            .execute(pool)
            .await?;
            if r.rows_affected() == 0 {
                // lost a race for the username
                return Ok(Err(SignInRefusal::UsernameTaken));
            }
            r.last_insert_rowid()
        }
    };
    if let Some(admin) = who.admin(cfg) {
        sqlx::query("UPDATE users SET is_admin = ? WHERE id = ?").bind(admin).bind(id).execute(pool).await?;
    }
    let disabled: bool = sqlx::query_scalar("SELECT disabled FROM users WHERE id = ?").bind(id).fetch_one(pool).await?;
    Ok(if disabled { Err(SignInRefusal::Disabled) } else { Ok(id) })
}

/// Links the local user `user_id` to the provider account with the subject `subject`. Only
/// called for an explicit request: the user's own signed-in session, or an admin.
pub async fn link_oidc(pool: &SqlitePool, user_id: i64, subject: &str, now: i64) -> sqlx::Result<Result<(), LinkRefusal>> {
    let mut tx = pool.begin().await?;
    let current: Option<Option<String>> = sqlx::query_scalar("SELECT oidc_sub FROM users WHERE id = ?").bind(user_id).fetch_optional(&mut *tx).await?;
    let out = match current {
        None => Err(LinkRefusal::NoSuchUser),
        Some(Some(s)) if s == subject => Ok(()),
        Some(Some(_)) => Err(LinkRefusal::AlreadyLinked),
        Some(None) => {
            let owner: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE oidc_sub = ?").bind(subject).fetch_optional(&mut *tx).await?;
            if owner.is_some() {
                Err(LinkRefusal::InUse)
            } else {
                sqlx::query("UPDATE users SET oidc_sub = ?, updated_at = ? WHERE id = ?").bind(subject).bind(now).bind(user_id).execute(&mut *tx).await?;
                Ok(())
            }
        }
    };
    tx.commit().await?;
    Ok(out)
}

/// The provider subject the user is linked to.
pub async fn user_oidc_subject(pool: &SqlitePool, user_id: i64) -> sqlx::Result<Option<String>> {
    Ok(sqlx::query_scalar::<_, Option<String>>("SELECT oidc_sub FROM users WHERE id = ?").bind(user_id).fetch_optional(pool).await?.flatten())
}

/// Removes the link and ends the user's sessions that began with Kutup sign-in; `false` when
/// the user does not exist or was not linked.
pub async fn unlink_oidc(pool: &SqlitePool, user_id: i64, now: i64) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let res = sqlx::query("UPDATE users SET oidc_sub = NULL, updated_at = ? WHERE id = ? AND oidc_sub IS NOT NULL")
        .bind(now)
        .bind(user_id)
        .execute(&mut *tx)
        .await?;
    let unlinked = res.rows_affected() == 1;
    if unlinked {
        sqlx::query("DELETE FROM sessions WHERE user_id = ? AND absolute_expires_at IS NOT NULL").bind(user_id).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    Ok(unlinked)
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

    fn who(subject: &str, username: &str, groups: &[&str]) -> Identity {
        Identity { subject: subject.into(), username: username.into(), groups: groups.iter().map(|g| g.to_string()).collect(), ..Default::default() }
    }

    fn oidc_cfg(admin_group: &str, auto_create: bool) -> OidcConfig {
        OidcConfig {
            issuer: "https://account.example.com".into(),
            client_id: "chat".into(),
            client_secret_file: "/nonexistent".into(),
            label: "Kutup".into(),
            password_login: true,
            auto_create,
            admin_group: admin_group.into(),
            allowed_groups: vec![],
            session_hours: 24,
            ca_file: None,
        }
    }

    async fn sub_of(pool: &SqlitePool, id: i64) -> Option<String> {
        sqlx::query_scalar("SELECT oidc_sub FROM users WHERE id = ?").bind(id).fetch_one(pool).await.unwrap()
    }

    #[tokio::test]
    async fn oidc_sign_in_never_takes_over_a_local_user() {
        let pool = test_pool().await;
        let cfg = oidc_cfg("admins", true);
        let admin = create_user(&pool, "admin", "h", true, 1).await.unwrap().unwrap();

        // a provider account that merely has the same username (any case) is refused, with or
        // without auto_create
        for cfg in [&cfg, &oidc_cfg("admins", false), &oidc_cfg("", true)] {
            for name in ["admin", "ADMIN"] {
                assert_eq!(oidc_user(&pool, &who("sub-evil", name, &["admins"]), cfg, 2).await.unwrap(), Err(SignInRefusal::UsernameTaken));
            }
        }
        assert_eq!(sub_of(&pool, admin).await, None);
        assert_eq!(user_count(&pool).await.unwrap(), 1);

        // a new username is created and found again by its subject, whatever it is called later
        let c = who("sub-carol", "carol", &[]);
        let carol = oidc_user(&pool, &c, &cfg, 2).await.unwrap().unwrap();
        assert_ne!(carol, admin);
        let u = get_user(&pool, carol).await.unwrap().unwrap();
        assert!(!u.is_admin && u.kutup_linked);
        assert!(user_auth(&pool, "carol").await.unwrap().is_some_and(|u| u.password_hash == "!"), "no passphrase signs this user in");
        let renamed = who("sub-carol", "admin", &["admins"]);
        assert_eq!(oidc_user(&pool, &renamed, &cfg, 3).await.unwrap(), Ok(carol));
        assert!(get_user(&pool, carol).await.unwrap().unwrap().is_admin, "group sync");
        // admin_group = "": admin rights stay as they are here
        assert_eq!(oidc_user(&pool, &c, &oidc_cfg("", true), 3).await.unwrap(), Ok(carol));
        assert!(get_user(&pool, carol).await.unwrap().unwrap().is_admin);
        assert_eq!(oidc_user(&pool, &c, &cfg, 3).await.unwrap(), Ok(carol));
        assert!(!get_user(&pool, carol).await.unwrap().unwrap().is_admin);
        // a first sign-in of a member of the admin group creates an admin
        let erin = oidc_user(&pool, &who("sub-erin", "erin", &["admins"]), &cfg, 3).await.unwrap().unwrap();
        assert!(get_user(&pool, erin).await.unwrap().unwrap().is_admin);

        // without auto_create an unknown account is refused; names that cannot be usernames too
        let off = oidc_cfg("admins", false);
        assert_eq!(oidc_user(&pool, &who("sub-dave", "dave", &[]), &off, 4).await.unwrap(), Err(SignInRefusal::NotLinked));
        for name in ["", "has space", "a/b", &"x".repeat(33)] {
            assert_eq!(oidc_user(&pool, &who("sub-x", name, &[]), &cfg, 4).await.unwrap(), Err(SignInRefusal::UsernameInvalid), "{name:?}");
        }

        // allowed_groups
        let mut only = oidc_cfg("admins", true);
        only.allowed_groups = vec!["family".into()];
        assert_eq!(oidc_user(&pool, &c, &only, 4).await.unwrap(), Err(SignInRefusal::NotAllowed));
        assert_eq!(oidc_user(&pool, &who("sub-new", "new", &[]), &only, 4).await.unwrap(), Err(SignInRefusal::NotAllowed));

        // disabled users stay out
        set_flags(&pool, carol, None, Some(true), 5).await.unwrap();
        assert_eq!(oidc_user(&pool, &c, &cfg, 5).await.unwrap(), Err(SignInRefusal::Disabled));
    }

    #[tokio::test]
    async fn oidc_links_are_explicit() {
        let pool = test_pool().await;
        let cfg = oidc_cfg("admins", false);
        let alice = create_user(&pool, "alice", "h", false, 1).await.unwrap().unwrap();
        let bob = create_user(&pool, "bob", "h", false, 1).await.unwrap().unwrap();

        assert_eq!(link_oidc(&pool, alice, "sub-a", 2).await.unwrap(), Ok(()));
        assert_eq!(link_oidc(&pool, alice, "sub-a", 2).await.unwrap(), Ok(()), "again is fine");
        assert_eq!(link_oidc(&pool, bob, "sub-a", 2).await.unwrap(), Err(LinkRefusal::InUse));
        assert_eq!(link_oidc(&pool, alice, "sub-a2", 2).await.unwrap(), Err(LinkRefusal::AlreadyLinked));
        assert_eq!(link_oidc(&pool, 999, "sub-x", 2).await.unwrap(), Err(LinkRefusal::NoSuchUser));
        assert_eq!(oidc_user(&pool, &who("sub-a", "whatever", &[]), &cfg, 3).await.unwrap(), Ok(alice));
        assert!(get_user(&pool, alice).await.unwrap().unwrap().kutup_linked);

        // the name alone never links, however often the account tries
        let b = who("sub-b", "bob", &[]);
        assert_eq!(oidc_user(&pool, &b, &cfg, 3).await.unwrap(), Err(SignInRefusal::UsernameTaken));
        assert_eq!(sub_of(&pool, bob).await, None);
        assert_eq!(link_oidc(&pool, bob, "sub-b", 3).await.unwrap(), Ok(()));
        assert_eq!(oidc_user(&pool, &b, &cfg, 4).await.unwrap(), Ok(bob));
        assert_eq!(oidc_user(&pool, &who("sub-b2", "bob", &[]), &cfg, 5).await.unwrap(), Err(SignInRefusal::UsernameTaken));

        // unlinking ends the sessions that began with Kutup sign-in, and only those
        create_session(&pool, "kutup", bob, 5, 1000, Some(OidcSession { absolute_expires_at: 900, id_token: "h.c.s" })).await.unwrap();
        create_session(&pool, "passphrase", bob, 5, 1000, None).await.unwrap();
        assert!(unlink_oidc(&pool, bob, 6).await.unwrap());
        assert!(!unlink_oidc(&pool, bob, 6).await.unwrap(), "not linked any more");
        assert!(!unlink_oidc(&pool, 999, 6).await.unwrap());
        assert_eq!(sub_of(&pool, bob).await, None);
        assert!(session_user(&pool, "kutup", 6).await.unwrap().is_none());
        assert!(session_user(&pool, "passphrase", 6).await.unwrap().is_some_and(|u| !u.kutup_linked));
        assert_eq!(oidc_user(&pool, &b, &cfg, 7).await.unwrap(), Err(SignInRefusal::UsernameTaken));
        assert_eq!(link_oidc(&pool, alice, "sub-b", 7).await.unwrap(), Err(LinkRefusal::AlreadyLinked));
    }

    #[tokio::test]
    async fn kutup_sessions_have_a_fixed_end() {
        let pool = test_pool().await;
        let u = create_user(&pool, "alice", "h", false, 1).await.unwrap().unwrap();
        create_session(&pool, "pw", u, 100, 1000, None).await.unwrap();
        create_session(&pool, "oidc", u, 100, 1000, Some(OidcSession { absolute_expires_at: 500, id_token: "h.c.s" })).await.unwrap();
        let s = session_user(&pool, "oidc", 499).await.unwrap().unwrap();
        assert_eq!(s.absolute_expires_at, Some(500));
        assert_eq!(session_user(&pool, "pw", 499).await.unwrap().unwrap().absolute_expires_at, None);
        assert_eq!(session_id_token(&pool, "oidc").await.unwrap().as_deref(), Some("h.c.s"));
        assert_eq!(session_id_token(&pool, "pw").await.unwrap(), None);
        assert_eq!(session_id_token(&pool, "nope").await.unwrap(), None);
        // a touch that would slide past the fixed end does not keep the session alive
        touch_session(&pool, "oidc", 400, 5000).await.unwrap();
        touch_session(&pool, "pw", 400, 5000).await.unwrap();
        assert!(session_user(&pool, "oidc", 500).await.unwrap().is_none());
        assert!(session_user(&pool, "pw", 500).await.unwrap().is_some());
        assert_eq!(prune_sessions(&pool, 500).await.unwrap(), 1);
        assert!(session_user(&pool, "pw", 600).await.unwrap().is_some());
    }

    /// A database as version 0009 left it migrates: links stay, the one-time permission to link
    /// by name is gone, Kutup-only users' sessions get a fixed end.
    #[tokio::test]
    async fn migrates_from_the_link_flag() {
        use sqlx::migrate::Migrator;
        let opts = SqliteConnectOptions::new().in_memory(true).foreign_keys(true);
        let pool = SqlitePoolOptions::new().max_connections(1).connect_with(opts).await.unwrap();
        let all = sqlx::migrate!();
        let old = Migrator {
            migrations: std::borrow::Cow::Owned(all.iter().filter(|m| m.version <= 9).cloned().collect()),
            ..Migrator::DEFAULT
        };
        old.run(&pool).await.unwrap();
        for (name, hash, sub, ok) in [("linked", "h", Some("sub-1"), 0), ("allowed", "h", None, 1), ("kutuponly", "!", Some("sub-3"), 0)] {
            sqlx::query("INSERT INTO users (username, password_hash, is_admin, created_at, updated_at, oidc_sub, oidc_link_ok) VALUES (?, ?, 0, 1, 1, ?, ?)")
                .bind(name)
                .bind(hash)
                .bind(sub)
                .bind(ok)
                .execute(&pool)
                .await
                .unwrap();
        }
        let far = crate::now() + 30 * 86_400;
        for (token, user) in [("s-linked", "linked"), ("s-kutuponly", "kutuponly")] {
            sqlx::query("INSERT INTO sessions (token_hash, user_id, created_at, last_seen, expires_at) SELECT ?, id, 1, 1, ? FROM users WHERE username = ?")
                .bind(token)
                .bind(far)
                .bind(user)
                .execute(&pool)
                .await
                .unwrap();
        }
        all.run(&pool).await.unwrap();

        let users = list_users(&pool).await.unwrap();
        let linked: Vec<_> = users.iter().map(|u| (u.username.as_str(), u.kutup_linked)).collect();
        assert_eq!(linked, [("allowed", false), ("kutuponly", true), ("linked", true)]);
        let cfg = oidc_cfg("", true);
        let id = |name: &str| users.iter().find(|u| u.username == name).unwrap().id;
        assert_eq!(oidc_user(&pool, &who("sub-1", "x", &[]), &cfg, 2).await.unwrap(), Ok(id("linked")));
        // the permission an admin gave by name is gone: the account links by subject or not at all
        assert_eq!(oidc_user(&pool, &who("sub-2", "allowed", &[]), &cfg, 2).await.unwrap(), Err(SignInRefusal::UsernameTaken));
        assert_eq!(link_oidc(&pool, id("allowed"), "sub-2", 2).await.unwrap(), Ok(()));
        let now = crate::now();
        let s = session_user(&pool, "s-linked", now).await.unwrap().unwrap();
        assert_eq!(s.absolute_expires_at, None, "a user with a passphrase keeps a sliding session");
        let s = session_user(&pool, "s-kutuponly", now).await.unwrap().unwrap();
        assert!(s.absolute_expires_at.is_some_and(|a| a > now && a <= now + 86_400 + 5));
        assert_eq!(session_id_token(&pool, "s-kutuponly").await.unwrap(), None);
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
        create_session(&pool, "s1", u, 100, 200, None).await.unwrap();
        create_session(&pool, "s2", u, 100, 200, None).await.unwrap();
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
