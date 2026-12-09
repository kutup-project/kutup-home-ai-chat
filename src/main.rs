//! kutup-ai-chat: a small self-hosted chat UI backend.
//!
//! Serves a JSON + SSE API under /api for the static frontend in `web/` (and, optionally, the built
//! frontend itself), forwards chats to an OpenAI-compatible upstream and keeps history in SQLite.
//!
//! Usage:
//!   kutup-ai-chat [CONFIG]                          run the server (default /etc/kutup-ai-chat/config.toml)
//!   kutup-ai-chat create-admin USERNAME [CONFIG]    create an admin (prompts for the passphrase)
//!   kutup-ai-chat reset-password USERNAME [CONFIG]  set a new passphrase, log out everywhere, re-enable
//!   kutup-ai-chat link-oidc USERNAME SUBJECT [CONFIG]  link a user to a Kutup account (its `sub`)
//!   kutup-ai-chat unlink-oidc USERNAME [CONFIG]     remove that link and end the user's Kutup sessions
//!   kutup-ai-chat --help | --version

mod admin;
mod api;
mod auth;
mod compaction;
#[cfg(test)]
mod compat_tests;
mod config;
mod db;
mod error;
mod feedback;
mod files;
mod i18n;
#[cfg(test)]
mod kutup_tests;
mod limits;
mod llm;
mod projects;
mod prompt;
mod sandbox;
mod search;
mod tools;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};
use tokio::net::TcpListener;
use tokio::signal::unix::{SignalKind, signal};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// "Rust: async & SQLite!" -> "rust-async-sqlite"; `fallback` when nothing is left.
pub fn slug(s: &str, fallback: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= 60 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        fallback.to_string()
    } else {
        out.to_string()
    }
}

const USAGE: &str = "usage: kutup-ai-chat [CONFIG]
       kutup-ai-chat create-admin USERNAME [CONFIG]
       kutup-ai-chat reset-password USERNAME [CONFIG]
       kutup-ai-chat link-oidc USERNAME SUBJECT [CONFIG]
       kutup-ai-chat unlink-oidc USERNAME [CONFIG]
       kutup-ai-chat --help | --version";

fn config_path(arg: Option<String>) -> PathBuf {
    arg.map(PathBuf::from)
        .or_else(|| std::env::var_os("KUTUP_AI_CHAT_CONFIG").map(PathBuf::from))
        .unwrap_or_else(|| "/etc/kutup-ai-chat/config.toml".into())
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rt = || {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
    };
    match args.first().map(String::as_str) {
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some("-V" | "--version") => {
            println!("kutup-ai-chat {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some(cmd @ ("create-admin" | "reset-password")) => {
            let Some(username) = args.get(1).cloned() else {
                bail!("{USAGE}");
            };
            let path = config_path(args.get(2).cloned());
            let password = prompt_new_password()?;
            rt()?.block_on(user_command(
                cmd == "create-admin",
                username,
                password,
                path,
            ))
        }
        Some("link-oidc") => {
            let (Some(username), Some(subject)) = (args.get(1).cloned(), args.get(2).cloned()) else {
                bail!("{USAGE}");
            };
            rt()?.block_on(oidc_link_command(username, Some(subject), config_path(args.get(3).cloned())))
        }
        Some("unlink-oidc") => {
            let Some(username) = args.get(1).cloned() else {
                bail!("{USAGE}");
            };
            rt()?.block_on(oidc_link_command(username, None, config_path(args.get(2).cloned())))
        }
        _ => rt()?.block_on(serve(config_path(args.first().cloned()))),
    }
}

fn prompt_new_password() -> anyhow::Result<String> {
    let p1 = rpassword::prompt_password("Passphrase: ")?;
    if let Err(e) = auth::check_new_password(&p1) {
        bail!("{e:?}");
    }
    let p2 = rpassword::prompt_password("Again: ")?;
    if p1 != p2 {
        bail!("passphrases do not match");
    }
    Ok(p1)
}

async fn user_command(
    create: bool,
    username: String,
    password: String,
    path: PathBuf,
) -> anyhow::Result<()> {
    let cfg = config::load(&path)?;
    if auth::check_username(&username).is_err() {
        bail!("username: 1-32 characters, letters, digits, '.', '_' or '-'");
    }
    let pool = db::open(&cfg.db).await?;
    let hash = auth::hash_password(&password)?;
    if create {
        db::create_user(&pool, &username, &hash, true, now())
            .await?
            .with_context(|| format!("user {username:?} already exists"))?;
        println!("admin {username:?} created");
    } else {
        let user = db::user_auth(&pool, &username)
            .await?
            .with_context(|| format!("no user {username:?}"))?;
        db::set_password(&pool, user.id, &hash, now()).await?;
        db::set_flags(&pool, user.id, None, Some(false), now()).await?;
        db::delete_user_sessions(&pool, user.id, None).await?;
        println!("passphrase of {username:?} reset; user enabled and logged out everywhere");
    }
    pool.close().await;
    Ok(())
}

/// `link-oidc` / `unlink-oidc`: whoever may run this as the service user links a local user to
/// a Kutup account by its subject, or removes the link. It works when nobody can sign in to do
/// it in the UI (for example the only admin, with `password_login = false`).
async fn oidc_link_command(username: String, subject: Option<String>, path: PathBuf) -> anyhow::Result<()> {
    let cfg = config::load(&path)?;
    let pool = db::open(&cfg.db).await?;
    let user = db::user_auth(&pool, &username)
        .await?
        .with_context(|| format!("no user {username:?}"))?;
    match subject.as_deref().map(str::trim) {
        Some("") => bail!("the subject is empty"),
        Some(subject) => {
            if let Err(why) = db::link_oidc(&pool, user.id, subject, now()).await? {
                bail!("{}", why.message());
            }
            println!("user {username:?} linked to Kutup account {subject:?}");
        }
        None => {
            if !db::unlink_oidc(&pool, user.id, now()).await? {
                bail!("user {username:?} is not linked");
            }
            println!("user {username:?} is no longer linked to a Kutup account; its Kutup sessions are ended");
        }
    }
    pool.close().await;
    Ok(())
}

async fn serve(path: PathBuf) -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("kutup_ai_chat=info,tower_http=warn")),
        )
        .init();

    let cfg = Arc::new(config::load(&path)?);
    let key = std::env::var(config::KEY_ENV)
        .ok()
        .filter(|k| !k.trim().is_empty());
    if key.is_none() {
        warn!(
            "{} is not set: requests to the upstream are sent without an API key",
            config::KEY_ENV
        );
    }
    if let Some(dir) = &cfg.static_dir
        && !dir.join("index.html").is_file()
    {
        warn!(
            "static_dir {} has no index.html (build the frontend first)",
            dir.display()
        );
    }

    let pool = db::open(&cfg.db)
        .await
        .with_context(|| format!("opening database {}", cfg.db.display()))?;
    if db::user_count(&pool).await? == 0 {
        warn!("no users yet: create the first admin with `kutup-ai-chat create-admin USERNAME`");
    }
    let upstream = llm::Upstream::new(&cfg.upstream, key)?;
    let crawl_key = std::env::var(config::CRAWL_KEY_ENV)
        .ok()
        .filter(|k| !k.trim().is_empty());
    let tools = tools::Tools::new(&cfg.tools, crawl_key)?;
    if tools.enabled() {
        info!(
            search = cfg.tools.searxng_url.is_some(),
            fetch = cfg.tools.web_fetch,
            reader = cfg.tools.crawl_url.is_some(),
            pdf_pages = tools.pdf_enabled(),
            "web tools enabled"
        );
    }
    let mut state = api::AppState::new(cfg.clone(), pool.clone(), upstream, tools);
    if let Some(files) = files::FileService::from_config(&cfg.files, pool.clone()).context("[files]")? {
        info!(dir = %cfg.files.dir.as_ref().unwrap().display(), "file storage enabled");
        state.files = Some(files);
    }
    let sandbox_key = std::env::var(config::SANDBOX_KEY_ENV)
        .ok()
        .filter(|k| !k.trim().is_empty());
    if let Some(sbx) = sandbox::SandboxClient::from_config(&cfg.tools, sandbox_key).context("[tools.sandbox_url]")? {
        info!(url = %cfg.tools.sandbox_url.as_deref().unwrap_or(""), "code sandbox enabled");
        state.sandbox = Some(sbx);
    }
    if let Some(o) = &cfg.oidc {
        state.oidc = Some(Arc::new(kutup_home_oidc_client::Oidc::new(o.clone(), &cfg.allowed_origins[0]).context("[oidc]")?));
    }

    // context lengths the upstream reports (kutup-ai-gateway, vLLM), refreshed every 10 minutes
    let refresh = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(600));
        loop {
            tick.tick().await;
            if let Ok(list) = refresh.upstream.models().await {
                api::remember_context_lengths(&refresh, &list);
            }
        }
    });

    let prune_pool = pool.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            if let Err(e) = db::prune_sessions(&prune_pool, now()).await {
                warn!("session prune failed: {e}");
            }
        }
    });

    let listener = TcpListener::bind(cfg.listen)
        .await
        .with_context(|| format!("binding {}", cfg.listen))?;
    info!(listen = %cfg.listen, config = %path.display(), upstream = %cfg.upstream.base_url, "kutup-ai-chat running");
    axum::serve(listener, api::router(state))
        .with_graceful_shutdown(shutdown())
        .await?;

    pool.close().await;
    info!("stopped");
    Ok(())
}

async fn shutdown() {
    let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs() {
        assert_eq!(
            super::slug("Rust: async & SQLite!", "chat"),
            "rust-async-sqlite"
        );
        assert_eq!(super::slug("???", "chat"), "chat");
    }
}
