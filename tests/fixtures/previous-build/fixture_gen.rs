//! Writes the database that `tests/fixtures/previous-build/chat.sqlite3` is a copy of.
//! Not part of the build: it was added to a checkout of the revision before the sqlx 0.9
//! upgrade, cd30ea289873c80836bd75f13a5c3f6c15e5348e (as `#[cfg(test)] mod fixture_gen;`
//! in main.rs), and run once in a container with
//! `FIXTURE_DB=/path/chat.sqlite3 cargo test --locked fixture_gen`.
use crate::{auth, compaction, db, limits};

#[tokio::test]
async fn write_fixture() {
    let path = std::path::PathBuf::from(std::env::var("FIXTURE_DB").expect("FIXTURE_DB"));
    let pool = db::open(&path).await.unwrap();
    let t = 1_795_000_000;

    let hash = auth::hash_password("correct horse battery staple").unwrap();
    let alice = db::create_user(&pool, "alice", &hash, true, t).await.unwrap().unwrap();
    let bob = db::create_user(&pool, "bob", &hash, false, t + 1).await.unwrap().unwrap();
    db::touch_login(&pool, alice, t + 5).await.unwrap();
    db::create_session(&pool, &auth::hash_token("fixture-session-token"), alice, t + 5, 4_000_000_000, None).await.unwrap();
    db::create_session(
        &pool,
        &auth::hash_token("fixture-oidc-session-token"),
        bob,
        t + 6,
        4_000_000_000,
        Some(db::OidcSession { absolute_expires_at: 3_900_000_000, id_token: "fixture.id.token" }),
    )
    .await
    .unwrap();

    let conv = db::create_conversation(&pool, alice, "Tide tables", "local/model-a", Some("Be brief."), t + 10).await.unwrap();
    db::add_user_message(&pool, conv.id, "When is high tide in Çanakkale tomorrow?", t + 11).await.unwrap();
    let reply = db::NewReply {
        content: "High tide is around 06:40; the lighthouse keeper's almanac agrees.".into(),
        reasoning: Some("Looked it up.".into()),
        model: "local/model-a".into(),
        status: "done",
        error: None,
        prompt_tokens: Some(321),
        completion_tokens: Some(45),
        tools: Some(r#"[{"name":"web_search","summary":"3 results"}]"#.into()),
        context_tokens: Some(366),
    };
    db::add_reply(&pool, conv.id, &reply, t + 12).await.unwrap();
    limits::record(&pool, alice, t + 12, 321, 45, "local/model-a").await.unwrap();
    limits::set_override(&pool, bob, &limits::Limits { hour_tokens: Some(5000), day_messages: Some(40), ..limits::default_limits(&pool).await.unwrap() }).await.unwrap();
    let _ = compaction::latest(&pool, conv.id).await.unwrap();
    // one file, no -wal beside it
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)").execute(&pool).await.unwrap();
    pool.close().await;
}
