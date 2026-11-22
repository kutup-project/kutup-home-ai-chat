//! "Sign in with Kutup" through the router, against a provider inside the test process.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use axum::response::Response;
use kutup_home_oidc_client::testing::FakeProvider;
use kutup_home_oidc_client::{Oidc, OidcConfig};
use serde_json::{Value, json};
use tower::ServiceExt as _;

use crate::api::{self, AppState};
use crate::{auth, db, now};

const ORIGIN: &str = "https://chat.example.com";

struct App {
    router: Router,
    st: AppState,
    provider: FakeProvider,
}

fn state(oidc: Option<Oidc>, pool: sqlx::SqlitePool) -> AppState {
    let cfg = crate::config::parse(
        r#"
        allowed_origins = ["https://chat.example.com"]
        [upstream]
        base_url = "https://llm.example.com/v1"
        default_model = "m"
        "#,
    )
    .unwrap();
    let upstream = crate::llm::Upstream::new(&cfg.upstream, None).unwrap();
    let tools = crate::tools::Tools::new(&cfg.tools, None).unwrap();
    let mut st = AppState::new(Arc::new(cfg), pool, upstream, tools);
    st.oidc = oidc.map(Arc::new);
    st
}

async fn app_with(change: impl FnOnce(&mut OidcConfig)) -> App {
    let provider = FakeProvider::start().await;
    let mut cfg = provider.config("chat");
    change(&mut cfg);
    let st = state(Some(Oidc::new(cfg, ORIGIN).unwrap()), db::test_pool().await);
    App { router: api::router(st.clone()), st, provider }
}

async fn app() -> App {
    app_with(|_| {}).await
}

async fn send(router: &Router, method: Method, uri: &str, cookie: Option<&str>, body: Option<Value>) -> Response {
    let mut req = Request::builder().method(method.clone()).uri(uri);
    if method != Method::GET {
        req = req.header(header::ORIGIN, ORIGIN);
    }
    if let Some(c) = cookie {
        req = req.header(header::COOKIE, c);
    }
    let body = match body {
        Some(v) => {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    router.clone().oneshot(req.body(body).unwrap()).await.unwrap()
}

async fn get(router: &Router, uri: &str, cookie: Option<&str>) -> Response {
    send(router, Method::GET, uri, cookie, None).await
}

async fn json_of(r: Response) -> Value {
    let bytes = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

fn location(r: &Response) -> &str {
    r.headers().get(header::LOCATION).unwrap().to_str().unwrap()
}

fn set_cookies(r: &Response) -> Vec<&str> {
    r.headers().get_all(header::SET_COOKIE).iter().map(|v| v.to_str().unwrap()).collect()
}

/// `name=value` of the cookie `name` a response sets.
fn cookie_pair(r: &Response, name: &str) -> Option<String> {
    set_cookies(r).iter().map(|c| c.split(';').next().unwrap()).find(|c| c.starts_with(&format!("{name}=")) && !c.ends_with('=')).map(str::to_string)
}

fn state_cleared(r: &Response) -> bool {
    set_cookies(r).iter().any(|c| c.starts_with("kutup_oidc_state=;") && c.contains("Max-Age=0"))
}

/// A local user with a passphrase session; returns its id and `Cookie` header value.
async fn local_user(st: &AppState, name: &str, admin: bool) -> (i64, String) {
    let id = db::create_user(&st.pool, name, "hash", admin, 1).await.unwrap().unwrap();
    let token = auth::new_token();
    db::create_session(&st.pool, &auth::hash_token(&token), id, now(), now() + 600, None).await.unwrap();
    (id, format!("{}={token}", auth::COOKIE))
}

/// The browser goes to the provider and comes back to the callback.
async fn through_the_provider(app: &App, start: &Response, authorize_url: &str, extra_cookie: Option<&str>) -> Response {
    let state_cookie = cookie_pair(start, "kutup_oidc_state").expect("state cookie");
    let back = app.provider.authorize(authorize_url);
    let cookies = match extra_cookie {
        Some(c) => format!("{c}; {state_cookie}"),
        None => state_cookie,
    };
    get(&app.router, &format!("/auth/kutup/callback?code={}&state={}", back.code, back.state), Some(&cookies)).await
}

async fn sign_in(app: &App, next: &str) -> Response {
    let start = get(&app.router, &format!("/auth/kutup/login?next={next}"), None).await;
    assert_eq!(start.status(), StatusCode::SEE_OTHER);
    let url = location(&start).to_string();
    through_the_provider(app, &start, &url, None).await
}

#[tokio::test]
async fn app_switcher() {
    let app = app().await;
    assert_eq!(get(&app.router, "/api/apps", None).await.status(), StatusCode::UNAUTHORIZED);
    // not linked: no menu, and the provider is not asked
    let (id, session) = local_user(&app.st, "carol", false).await;
    app.provider.set_apps("sub-carol", json!([{"id": "chat", "name": "This app", "url": ORIGIN, "kind": "oidc", "icon": null}]));
    let empty = json_of(get(&app.router, "/api/apps", Some(&session)).await).await;
    assert_eq!((empty, app.provider.apps_requests()), (json!({"current": "", "apps": []}), 0));
    // linked: the list, also for this passphrase session
    db::link_oidc(&app.st.pool, id, "sub-carol", now()).await.unwrap().unwrap();
    let menu = json_of(get(&app.router, "/api/apps", Some(&session)).await).await;
    assert_eq!((menu["current"].as_str(), menu["apps"][0]["id"].as_str()), (Some("chat"), Some("chat")));
    // a provider that cannot answer costs the menu, not the request
    let (other, session) = local_user(&app.st, "dave", false).await;
    db::link_oidc(&app.st.pool, other, "sub-dave", now()).await.unwrap().unwrap();
    app.provider.set_apps("sub-dave", Value::Null);
    let r = get(&app.router, "/api/apps", Some(&session)).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(json_of(r).await, json!({"current": "", "apps": []}));
}

#[tokio::test]
async fn sign_in_session_and_sign_out() {
    let app = app().await;
    app.provider.sign_in_as("sub-alice", "alice", &["admins"]);
    let r = sign_in(&app, "%2Fc%2Fabc%3Fx%3D1").await;
    assert_eq!(location(&r), "/c/abc?x=1");
    assert!(state_cleared(&r));
    let session = cookie_pair(&r, auth::COOKIE).expect("session cookie");
    let set = set_cookies(&r).into_iter().find(|c| c.starts_with(auth::COOKIE)).unwrap();
    assert!(set.contains("Max-Age=86400") && set.contains("HttpOnly") && set.contains("SameSite=Strict"), "ends with [oidc] session_hours: {set}");

    let me = json_of(get(&app.router, "/api/me", Some(&session)).await).await;
    assert_eq!(me["user"]["username"], "alice");
    assert_eq!(me["user"]["is_admin"], true, "member of admin_group");
    assert_eq!(me["kutup"], json!({ "label": "Kutup Home", "linked": true }));
    assert!(me["user"].get("oidc_linked").is_none() && me["user"].get("kutup_linked").is_none());

    // the session ends at its fixed end, used or not
    let hash = auth::hash_token(session.split_once('=').unwrap().1);
    let s = db::session_user(&app.st.pool, &hash, now()).await.unwrap().unwrap();
    assert!(s.absolute_expires_at.is_some_and(|a| (a - now() - 86_400).abs() < 5));
    assert!(db::session_user(&app.st.pool, &hash, now() + 86_401).await.unwrap().is_none());

    // signing out also ends the provider's session: it gets the ID token it issued
    let r = send(&app.router, Method::POST, "/api/logout", Some(&session), None).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert!(set_cookies(&r).iter().any(|c| c.starts_with(&format!("{}=;", auth::COOKIE)) && c.contains("Max-Age=0")));
    let body = json_of(r).await;
    let redirect = reqwest::Url::parse(body["redirect"].as_str().expect("redirect")).unwrap();
    assert!(redirect.as_str().starts_with(&format!("{}/oauth2/logout?", app.provider.issuer())));
    let q: std::collections::HashMap<_, _> = redirect.query_pairs().into_owned().collect();
    assert_eq!(q["id_token_hint"].split('.').count(), 3);
    assert_eq!((q["client_id"].as_str(), q["post_logout_redirect_uri"].as_str()), ("chat", "https://chat.example.com/"));
    assert_eq!(get(&app.router, "/api/me", Some(&session)).await.status(), StatusCode::UNAUTHORIZED);

    // a passphrase session has nothing to end at the provider
    let (_, bob) = local_user(&app.st, "bob", false).await;
    let me = json_of(get(&app.router, "/api/me", Some(&bob)).await).await;
    assert_eq!(me["kutup"], json!({ "label": "Kutup Home", "linked": false }));
    let r = send(&app.router, Method::POST, "/api/logout", Some(&bob), None).await;
    assert_eq!(json_of(r).await, json!({ "redirect": null }));
    assert_eq!(get(&app.router, "/api/me", Some(&bob)).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn sign_in_is_bound_to_the_browser_and_stays_on_this_site() {
    let app = app().await;
    // hostile `next` values neither panic nor leave the site (tab, newline, backslash, //)
    for next in ["%2F%09%2Fevil.example", "%2F%0A%2Fevil.example", "%2F%5Cevil.example", "%2F%2Fevil.example", "https%3A%2F%2Fevil.example"] {
        let r = sign_in(&app, next).await;
        assert_eq!(location(&r), "/", "{next}");
    }
    let start = get(&app.router, "/auth/kutup/login?next=%2Fc%2F3", None).await;
    let cookies = set_cookies(&start);
    assert_eq!(cookies.len(), 1);
    assert!(cookies[0].starts_with("kutup_oidc_state=") && cookies[0].contains("HttpOnly") && cookies[0].contains("SameSite=Lax") && cookies[0].ends_with("; Secure"), "{}", cookies[0]);
    let back = app.provider.authorize(location(&start));
    let callback = format!("/auth/kutup/callback?code={}&state={}", back.code, back.state);
    let users = db::user_count(&app.st.pool).await.unwrap();

    // the callback without the cookie, or with another one, fails and clears the cookie
    for c in [None, Some("kutup_oidc_state=somethingelse")] {
        let r = get(&app.router, &callback, c).await;
        assert_eq!(location(&r), "/?login_error=failed");
        assert!(state_cleared(&r));
        assert!(cookie_pair(&r, auth::COOKIE).is_none(), "no session");
    }
    assert_eq!(db::user_count(&app.st.pool).await.unwrap(), users);
    // the browser that started it still completes it, once
    let own = cookie_pair(&start, "kutup_oidc_state").unwrap();
    let r = get(&app.router, &callback, Some(&own)).await;
    assert_eq!(location(&r), "/c/3");
    assert_eq!(location(&get(&app.router, &callback, Some(&own)).await), "/?login_error=failed", "replay");

    // what the provider reports, and a callback without its parameters
    let r = get(&app.router, "/auth/kutup/callback?error=access_denied", None).await;
    assert_eq!(location(&r), "/?login_error=denied");
    assert!(state_cleared(&r));
    assert_eq!(location(&get(&app.router, "/auth/kutup/callback?code=x", None).await), "/?login_error=failed");
}

#[tokio::test]
async fn a_sign_in_never_links_by_name() {
    let app = app_with(|c| c.allowed_groups = vec!["family".into()]).await;
    let (alice, _) = local_user(&app.st, "alice", true).await;
    app.provider.sign_in_as("sub-evil", "alice", &["family", "admins"]);
    let r = sign_in(&app, "%2F").await;
    assert_eq!(location(&r), "/?login_error=username_taken");
    assert!(cookie_pair(&r, auth::COOKIE).is_none());
    assert!(!db::get_user(&app.st.pool, alice).await.unwrap().unwrap().kutup_linked);

    app.provider.sign_in_as("sub-stranger", "stranger", &[]);
    assert_eq!(location(&sign_in(&app, "%2F").await), "/?login_error=denied", "not in allowed_groups");
    app.provider.sign_in_as("sub-odd", "not a username", &["family"]);
    assert_eq!(location(&sign_in(&app, "%2F").await), "/?login_error=username_invalid");
    assert_eq!(db::user_count(&app.st.pool).await.unwrap(), 1);

    let closed = app_with(|c| c.auto_create = false).await;
    assert_eq!(location(&sign_in(&closed, "%2F").await), "/?login_error=not_linked");
    // linked beforehand by an admin, the account gets in; admin_group = "admins" is applied
    let (carol, _) = local_user(&closed.st, "carol", true).await;
    db::link_oidc(&closed.st.pool, carol, "sub-carol", 1).await.unwrap().unwrap();
    closed.provider.sign_in_as("sub-carol", "another-name", &[]);
    let r = sign_in(&closed, "%2F").await;
    assert!(cookie_pair(&r, auth::COOKIE).is_some());
    assert!(!db::get_user(&closed.st.pool, carol).await.unwrap().unwrap().is_admin);
}

#[tokio::test]
async fn a_user_links_their_account_from_settings() {
    let app = app_with(|c| c.allowed_groups = vec!["family".into()]).await;
    let post_link = |cookie: Option<String>, origin: Option<&'static str>| {
        let mut req = Request::builder().method(Method::POST).uri("/api/me/kutup-link");
        if let Some(c) = cookie {
            req = req.header(header::COOKIE, c);
        }
        if let Some(o) = origin {
            req = req.header(header::ORIGIN, o);
        }
        app.router.clone().oneshot(req.body(Body::empty()).unwrap())
    };
    let (alice, alice_session) = local_user(&app.st, "alice", false).await;
    // it takes a session and an allowed origin to start
    assert_eq!(post_link(None, Some(ORIGIN)).await.unwrap().status(), StatusCode::UNAUTHORIZED);
    assert_eq!(post_link(Some(alice_session.clone()), Some("https://evil.example")).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(post_link(Some(alice_session.clone()), None).await.unwrap().status(), StatusCode::FORBIDDEN);

    // an account that may not use the app is not linked
    app.provider.sign_in_as("sub-outsider", "outsider", &[]);
    let start = post_link(Some(alice_session.clone()), Some(ORIGIN)).await.unwrap();
    assert_eq!(start.status(), StatusCode::OK);
    let state = cookie_pair(&start, "kutup_oidc_state").expect("state cookie");
    let url = json_of(start).await["url"].as_str().unwrap().to_string();
    let back = app.provider.authorize(&url);
    let r = get(&app.router, &format!("/auth/kutup/callback?code={}&state={}", back.code, back.state), Some(&state)).await;
    assert_eq!(location(&r), "/settings?kutup_link=denied");
    assert!(state_cleared(&r) && cookie_pair(&r, auth::COOKIE).is_none(), "linking starts no session");

    // the account alice signs in to at the provider is linked to her, whatever it is called
    app.provider.sign_in_as("sub-alice", "alice.at.the.provider", &["family"]);
    let link = async |session: &str| {
        let start = post_link(Some(session.to_string()), Some(ORIGIN)).await.unwrap();
        assert_eq!(start.status(), StatusCode::OK);
        let state = cookie_pair(&start, "kutup_oidc_state").unwrap();
        let url = json_of(start).await["url"].as_str().unwrap().to_string();
        let back = app.provider.authorize(&url);
        (format!("/auth/kutup/callback?code={}&state={}", back.code, back.state), state)
    };
    let (callback, state) = link(&alice_session).await;
    assert_eq!(location(&get(&app.router, &callback, Some(&state)).await), "/settings?kutup_link=linked");
    assert!(db::get_user(&app.st.pool, alice).await.unwrap().unwrap().kutup_linked);
    let r = sign_in(&app, "%2F").await;
    let session = cookie_pair(&r, auth::COOKIE).expect("signs in as alice now");
    assert_eq!(json_of(get(&app.router, "/api/me", Some(&session)).await).await["user"]["username"], "alice");
    // nothing more to start
    let r = post_link(Some(alice_session.clone()), Some(ORIGIN)).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert_eq!(json_of(r).await["error"], "this user is already linked to a Kutup account");

    // the same account cannot be linked to a second user
    let (bob, bob_session) = local_user(&app.st, "bob", false).await;
    let (callback, state) = link(&bob_session).await;
    assert_eq!(location(&get(&app.router, &callback, Some(&state)).await), "/settings?kutup_link=in_use");

    // a link whose session ended in the meantime does not happen
    app.provider.sign_in_as("sub-bob", "bob", &["family"]);
    let (callback, state) = link(&bob_session).await;
    send(&app.router, Method::POST, "/api/logout", Some(&bob_session), None).await;
    assert_eq!(location(&get(&app.router, &callback, Some(&state)).await), "/settings?kutup_link=failed");
    assert!(!db::get_user(&app.st.pool, bob).await.unwrap().unwrap().kutup_linked);
}

#[tokio::test]
async fn an_admin_links_and_unlinks_users() {
    let app = app().await;
    let (_, admin) = local_user(&app.st, "admin", true).await;
    let (alice, alice_session) = local_user(&app.st, "alice", false).await;
    let (bob, _) = local_user(&app.st, "bob", false).await;
    let path = |id: i64| format!("/api/admin/users/{id}/kutup-link");
    let put = async |id: i64, cookie: &str, subject: &str| send(&app.router, Method::PUT, &path(id), Some(cookie), Some(json!({ "subject": subject }))).await;

    assert_eq!(put(alice, &alice_session, "sub-alice").await.status(), StatusCode::FORBIDDEN, "admins only");
    for bad in ["", "  ", "a\nb", &"x".repeat(256)] {
        let r = put(alice, &admin, bad).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad:?}");
        assert_eq!(json_of(r).await["error"], "subject: 1-255 characters");
    }
    assert_eq!(put(999, &admin, "sub-x").await.status(), StatusCode::NOT_FOUND);
    assert_eq!(put(alice, &admin, " sub-alice ").await.status(), StatusCode::NO_CONTENT);
    assert_eq!(put(alice, &admin, "sub-alice").await.status(), StatusCode::NO_CONTENT, "the same link again is fine");
    let r = put(alice, &admin, "sub-other").await;
    assert_eq!((r.status(), json_of(r).await["error"].as_str().map(str::to_string)), (StatusCode::CONFLICT, Some("this user is already linked to a Kutup account".into())));
    let r = put(bob, &admin, "sub-alice").await;
    assert_eq!((r.status(), json_of(r).await["error"].as_str().map(str::to_string)), (StatusCode::CONFLICT, Some("that Kutup account is linked to another user".into())));

    let users = json_of(get(&app.router, "/api/admin/users", Some(&admin)).await).await;
    let linked: Vec<_> = users.as_array().unwrap().iter().map(|u| (u["username"].as_str().unwrap(), u["kutup_linked"].as_bool().unwrap())).collect();
    assert_eq!(linked, [("admin", false), ("alice", true), ("bob", false)]);
    assert!(users[0].get("oidc_link_ok").is_none() && users[0].get("oidc_linked").is_none());

    // the account signs in as alice; removing the link ends that session, not her passphrase one
    app.provider.sign_in_as("sub-alice", "someone", &[]);
    let kutup_session = cookie_pair(&sign_in(&app, "%2F").await, auth::COOKIE).unwrap();
    assert_eq!(send(&app.router, Method::DELETE, &path(alice), Some(&alice_session), None).await.status(), StatusCode::FORBIDDEN);
    assert_eq!(send(&app.router, Method::DELETE, &path(alice), Some(&admin), None).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(send(&app.router, Method::DELETE, &path(alice), Some(&admin), None).await.status(), StatusCode::NOT_FOUND, "not linked");
    assert_eq!(send(&app.router, Method::DELETE, &path(999), Some(&admin), None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(get(&app.router, "/api/me", Some(&kutup_session)).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(get(&app.router, "/api/me", Some(&alice_session)).await.status(), StatusCode::OK);
    // the old way to link (PATCH with oidc_link) is gone and links nothing
    send(&app.router, Method::PATCH, &format!("/api/admin/users/{bob}"), Some(&admin), Some(json!({ "oidc_link": true }))).await;
    app.provider.sign_in_as("sub-bob", "bob", &[]);
    assert_eq!(location(&sign_in(&app, "%2F").await), "/?login_error=username_taken");
}

#[tokio::test]
async fn without_oidc_there_is_nothing_to_link() {
    let st = state(None, db::test_pool().await);
    let router = api::router(st.clone());
    let (id, admin) = local_user(&st, "admin", true).await;
    assert_eq!(json_of(get(&router, "/api/me", Some(&admin)).await).await["kutup"], Value::Null);
    assert_eq!(get(&router, "/auth/kutup/login", None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(get(&router, "/auth/kutup/callback?code=c&state=s", None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(send(&router, Method::POST, "/api/me/kutup-link", Some(&admin), None).await.status(), StatusCode::NOT_FOUND);
    let path = format!("/api/admin/users/{id}/kutup-link");
    assert_eq!(send(&router, Method::PUT, &path, Some(&admin), Some(json!({ "subject": "s" }))).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(send(&router, Method::DELETE, &path, Some(&admin), None).await.status(), StatusCode::NOT_FOUND);
    assert_eq!(json_of(send(&router, Method::POST, "/api/logout", Some(&admin), None).await).await, json!({ "redirect": null }));
}

#[tokio::test]
async fn a_provider_that_is_down() {
    let provider = FakeProvider::start().await;
    let mut cfg = provider.config("chat");
    cfg.issuer = "http://127.0.0.1:9".into();
    let st = state(Some(Oidc::new(cfg, ORIGIN).unwrap()), db::test_pool().await);
    let router = api::router(st.clone());
    assert_eq!(location(&get(&router, "/auth/kutup/login", None).await), "/?login_error=unavailable");
    let (_, alice) = local_user(&st, "alice", false).await;
    let r = send(&router, Method::POST, "/api/me/kutup-link", Some(&alice), None).await;
    assert_eq!(r.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(json_of(r).await["error"], "the Kutup sign-in service is not reachable");
}
