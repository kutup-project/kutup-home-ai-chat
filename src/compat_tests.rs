//! Upgrading keeps the data: a database written by the build before the move to sqlx 0.9
//! (sqlx 0.8.6, SQLite 3.46 through libsqlite3-sys 0.30.1) opens and reads back.
//!
//! `tests/fixtures/previous-build/chat.sqlite3` was written by that revision through its own
//! functions; `fixture_gen.rs` beside it is the code that did it and says how. Throwaway data.

use sqlx::SqlitePool;

use crate::{auth, db, limits, search};

const DATABASE: &[u8] = include_bytes!("../tests/fixtures/previous-build/chat.sqlite3");
/// The day the fixture was written (`_sqlx_migrations.installed_on`).
const INSTALLED_ON: &str = "2026-11-22";
/// Last migration version already present in the fixture database.
const FIXTURE_MAX_VERSION: i64 = 10;
const T: i64 = 1_795_000_000;

/// Copies the fixture to a temporary file, opens it the way the server does (which runs the
/// migrator: a changed checksum or a missing version is an error) and checks that nothing
/// was applied again.
async fn open_fixture(tag: &str) -> (std::path::PathBuf, SqlitePool) {
    let dir = std::env::temp_dir().join(format!("{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("old.sqlite3"), DATABASE).unwrap();
    let pool = db::open(&dir.join("old.sqlite3")).await.expect("the migrations validate");

    let applied: Vec<(i64, bool, Vec<u8>, String)> =
        sqlx::query_as("SELECT version, success, checksum, installed_on FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&pool)
            .await
            .unwrap();
    let ours = sqlx::migrate!();
    assert_eq!(applied.len(), ours.iter().count());
    for (row, m) in applied.iter().zip(ours.iter()) {
        assert_eq!((row.0, row.1, row.2.as_slice()), (m.version, true, &*m.checksum));
        if row.0 <= FIXTURE_MAX_VERSION {
            assert!(row.3.starts_with(INSTALLED_ON), "version {} was applied again", row.0);
        }
    }
    let (check,): (String,) = sqlx::query_as("PRAGMA integrity_check").fetch_one(&pool).await.unwrap();
    assert_eq!(check, "ok");
    let (fk,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM pragma_foreign_key_check").fetch_one(&pool).await.unwrap();
    assert_eq!(fk, 0);
    (dir, pool)
}

#[tokio::test]
async fn opens_a_database_written_by_the_previous_build() {
    let (dir, pool) = open_fixture("kutup-ai-chat-compat").await;

    // users, the password hash, sessions
    let alice = db::user_auth(&pool, "alice").await.unwrap().unwrap();
    assert!(auth::verify_password("correct horse battery staple", &alice.password_hash));
    let users = db::list_users(&pool).await.unwrap();
    let seen: Vec<_> = users.iter().map(|u| (u.username.as_str(), u.is_admin, u.conversations, u.prompt_tokens, u.completion_tokens, u.has_limits)).collect();
    assert_eq!(seen, [("alice", true, 1, 321, 45, false), ("bob", false, 0, 0, 0, true)]);
    assert_eq!(users[0].last_login_at, Some(T + 5));
    let bob = users[1].id;

    let s = db::session_user(&pool, &auth::hash_token("fixture-session-token"), T + 100).await.unwrap().unwrap();
    assert_eq!((s.id, s.username.as_str(), s.is_admin, s.last_seen, s.absolute_expires_at), (alice.id, "alice", true, T + 5, None));
    let oidc = auth::hash_token("fixture-oidc-session-token");
    let s = db::session_user(&pool, &oidc, T + 100).await.unwrap().unwrap();
    assert_eq!((s.id, s.absolute_expires_at), (bob, Some(3_900_000_000)));
    assert_eq!(db::session_id_token(&pool, &oidc).await.unwrap().as_deref(), Some("fixture.id.token"));
    assert!(db::session_user(&pool, &oidc, 3_900_000_000).await.unwrap().is_none());

    // the conversation and its messages
    let convs = db::list_conversations(&pool, alice.id).await.unwrap();
    assert_eq!(convs.len(), 1);
    let c = &convs[0];
    assert_eq!((c.title.as_str(), c.model.as_str(), c.system_prompt.as_deref(), c.created_at, c.updated_at), ("Tide tables", "local/model-a", Some("Be brief."), T + 10, T + 12));
    assert_eq!(c.public_id.len(), 16);
    assert_eq!(db::get_conversation(&pool, alice.id, c.id).await.unwrap().unwrap().public_id, c.public_id);
    assert!(db::get_conversation(&pool, bob, c.id).await.unwrap().is_none());
    let msgs = db::messages(&pool, c.id).await.unwrap();
    assert_eq!(msgs.len(), 2);
    assert_eq!((msgs[0].role.as_str(), msgs[0].content.as_str(), msgs[0].created_at), ("user", "When is high tide in Çanakkale tomorrow?", T + 11));
    let r = &msgs[1];
    assert_eq!((r.role.as_str(), r.status.as_str(), r.model.as_deref(), r.reasoning.as_deref()), ("assistant", "done", Some("local/model-a"), Some("Looked it up.")));
    assert_eq!((r.prompt_tokens, r.completion_tokens, r.context_tokens), (Some(321), Some(45), Some(366)));
    assert_eq!(r.tools.as_deref(), Some(r#"[{"name":"web_search","summary":"3 results"}]"#));

    // the full-text index written by the older SQLite, usage and limits
    let hits = search::search(&pool, alice.id, "lighthouse", 10).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].message_id, hits[0].conversation_id.as_str()), (r.id, c.public_id.as_str()));
    assert!(hits[0].snippet.contains(search::MARK_START));
    assert_eq!(search::search(&pool, alice.id, "çanakkale", 10).await.unwrap().len(), 1);
    assert!(search::search(&pool, bob, "lighthouse", 10).await.unwrap().is_empty());
    let usage = limits::usage(&pool, alice.id, T + 60).await.unwrap();
    assert_eq!((usage.hour.tokens, usage.hour.messages), (366, 1));
    let over = limits::user_override(&pool, bob).await.unwrap().unwrap();
    assert_eq!((over.hour_tokens, over.day_messages), (Some(5000), Some(40)));
    assert_eq!(limits::user_override(&pool, alice.id).await.unwrap().map(|l| l.unlimited), None);

    // and it takes new rows
    let m = db::add_user_message(&pool, c.id, "And at the Bozcaada pier?", T + 200).await.unwrap();
    let hits = search::search(&pool, alice.id, "bozcaada", 10).await.unwrap();
    assert_eq!(hits.iter().map(|h| h.message_id).collect::<Vec<_>>(), [m.id]);
    let d = db::create_conversation(&pool, bob, "New", "local/model-a", None, T + 201).await.unwrap();
    assert_ne!(d.public_id, c.public_id);

    pool.close().await;
    let _ = std::fs::remove_dir_all(&dir);
}
