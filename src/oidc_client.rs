#![allow(dead_code)] // shared module: not every app uses every part
//! "Sign in with Kutup": an OpenID Connect client for kutup-home-accounts (or any OIDC provider
//! that signs ID tokens with ES256). Shared, unchanged, by the kutup-home apps.
//!
//! Flow: `start()` → provider's authorize URL (state, nonce, PKCE S256) → provider redirects to
//! `<public url>/auth/kutup/callback` → `finish()` exchanges the code (client_secret_basic),
//! verifies the ID token (signature via JWKS, iss, aud, exp, nonce) and returns the claims.
//!
//! The `state` is also bound to the browser that started the sign-in: `start()` returns it for a
//! short-lived HttpOnly cookie ([`state_cookie`]) and `finish()` only accepts a callback that
//! carries the same value (login CSRF protection).
//!
//! The app must map a sign-in to a local user by `Claims::sub` only. `Claims::username` is a
//! display name chosen at the provider and never proves ownership of a local account.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{Signature, VerifyingKey};
use rand_core::{OsRng, RngCore};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

fn yes() -> bool {
    true
}
fn default_admin_group() -> Option<String> {
    Some("admins".into())
}

/// `[oidc]` in the app's config.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OidcConfig {
    /// e.g. "https://accounts.example.com"
    pub issuer: String,
    pub client_id: String,
    /// File holding the client secret (systemd LoadCredential path recommended).
    pub client_secret_file: PathBuf,
    /// Button label on the sign-in page.
    #[serde(default = "default_label")]
    pub label: String,
    /// Keep the username + passphrase form as well.
    #[serde(default = "yes")]
    pub password_login: bool,
    /// Create a local user on first sign-in (else only existing usernames can sign in).
    #[serde(default = "yes")]
    pub auto_create: bool,
    /// Members of this group are admins here (synced at each sign-in); null = leave as is.
    #[serde(default = "default_admin_group")]
    pub admin_group: Option<String>,
    /// Only members of these groups may sign in (empty = everyone the provider lets through).
    #[serde(default)]
    pub allowed_groups: Vec<String>,
}

fn default_label() -> String {
    "Kutup Home".into()
}

#[derive(Debug, Clone, Default)]
pub struct Claims {
    pub sub: String,
    pub username: String,
    pub name: Option<String>,
    pub email: Option<String>,
    pub groups: Vec<String>,
}

impl Claims {
    pub fn is_admin(&self, cfg: &OidcConfig) -> Option<bool> {
        cfg.admin_group.as_ref().map(|g| self.groups.iter().any(|x| x == g))
    }
    pub fn allowed(&self, cfg: &OidcConfig) -> bool {
        cfg.allowed_groups.is_empty() || cfg.allowed_groups.iter().any(|g| self.groups.contains(g))
    }
}

#[derive(Debug, Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
    end_session_endpoint: Option<String>,
}

struct Meta {
    d: Discovery,
    keys: HashMap<String, VerifyingKey>,
    fetched: Instant,
}

struct Pending {
    verifier: String,
    nonce: String,
    next: String,
    link: Option<Link>,
    created: Instant,
}

/// A sign-in started from a signed-in session of a local user to link that user to the provider
/// account (instead of signing in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub user_id: i64,
    /// Hash of the session token that asked for the link; the app checks it is still valid.
    pub session: String,
}

/// What `start()` returns: where to send the browser, and the state for [`state_cookie`].
pub struct Started {
    pub url: String,
    pub state: String,
}

/// What `finish()` returns.
#[derive(Debug)]
pub struct Finished {
    pub claims: Claims,
    /// Local path to land on.
    pub next: String,
    /// Set when the sign-in was started to link a local user.
    pub link: Option<Link>,
}

/// How long a started sign-in stays valid.
const PENDING_SECS: u64 = 600;
/// Sign-ins in progress kept at most; the oldest is dropped beyond this.
const MAX_PENDING: usize = 10_000;

/// Cookie that binds a started sign-in to the browser.
pub const STATE_COOKIE: &str = "kutup_oidc_state";
const STATE_COOKIE_PATH: &str = "/auth/kutup";

/// `Set-Cookie` value for the state of a started sign-in. Lax: the provider's redirect back is a
/// cross-site top-level navigation.
pub fn state_cookie(state: &str, secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{STATE_COOKIE}={state}; Path={STATE_COOKIE_PATH}; HttpOnly; SameSite=Lax; Max-Age={PENDING_SECS}{secure}")
}

/// `Set-Cookie` value that removes the state cookie.
pub fn clear_state_cookie(secure: bool) -> String {
    let secure = if secure { "; Secure" } else { "" };
    format!("{STATE_COOKIE}=; Path={STATE_COOKIE_PATH}; HttpOnly; SameSite=Lax; Max-Age=0{secure}")
}

/// The state cookie's value from the request's `Cookie` header values.
pub fn read_state_cookie<'a>(cookie_headers: impl IntoIterator<Item = &'a str>) -> Option<String> {
    cookie_headers
        .into_iter()
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, v)| *k == STATE_COOKIE && !v.is_empty())
        .map(|(_, v)| v.to_string())
}

/// Compares without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}

pub struct Oidc {
    pub cfg: OidcConfig,
    secret: String,
    redirect_uri: String,
    http: reqwest::Client,
    meta: RwLock<Option<Meta>>,
    pending: Mutex<HashMap<String, Pending>>,
}

fn random_b64(n: usize) -> String {
    let mut b = vec![0u8; n];
    OsRng.fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

/// Only local paths are allowed as the place to land after sign-in: one leading `/` (not `//`,
/// which is another host), no backslashes (browsers read them as `/`) and no control characters
/// (browsers drop tabs and newlines inside URLs, and they are not valid in a `Location` header).
/// Anything else becomes `/`.
pub fn safe_next(next: Option<&str>) -> String {
    match next {
        Some(n)
            if n.len() < 2048
                && n.starts_with('/')
                && !n.starts_with("//")
                && !n.chars().any(|c| c == '\\' || c.is_control()) =>
        {
            n.to_string()
        }
        _ => "/".into(),
    }
}

impl Oidc {
    pub fn new(cfg: OidcConfig, public_url: &str) -> anyhow::Result<Oidc> {
        let secret = std::fs::read_to_string(&cfg.client_secret_file)
            .with_context(|| format!("reading OIDC client secret {}", cfg.client_secret_file.display()))?
            .trim()
            .to_string();
        if secret.is_empty() {
            bail!("OIDC client secret file is empty");
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Oidc {
            redirect_uri: format!("{}/auth/kutup/callback", public_url.trim_end_matches('/')),
            cfg,
            secret,
            http,
            meta: RwLock::new(None),
            pending: Mutex::new(HashMap::new()),
        })
    }

    async fn fetch_meta(&self) -> anyhow::Result<Meta> {
        let url = format!("{}/.well-known/openid-configuration", self.cfg.issuer.trim_end_matches('/'));
        let d: Discovery = self.http.get(&url).send().await?.error_for_status()?.json().await.context("discovery document")?;
        if d.issuer != self.cfg.issuer.trim_end_matches('/') {
            bail!("issuer mismatch: discovery says {}", d.issuer);
        }
        let jwks: serde_json::Value = self.http.get(&d.jwks_uri).send().await?.error_for_status()?.json().await.context("JWKS")?;
        let mut keys = HashMap::new();
        for k in jwks["keys"].as_array().into_iter().flatten() {
            if k["kty"] != "EC" || k["crv"] != "P-256" {
                continue;
            }
            let (Some(kid), Some(x), Some(y)) = (k["kid"].as_str(), k["x"].as_str(), k["y"].as_str()) else { continue };
            let (Ok(x), Ok(y)) = (URL_SAFE_NO_PAD.decode(x), URL_SAFE_NO_PAD.decode(y)) else { continue };
            if x.len() != 32 || y.len() != 32 {
                continue;
            }
            let point = p256::EncodedPoint::from_affine_coordinates(x.as_slice().into(), y.as_slice().into(), false);
            if let Ok(vk) = VerifyingKey::from_encoded_point(&point) {
                keys.insert(kid.to_string(), vk);
            }
        }
        Ok(Meta { d, keys, fetched: Instant::now() })
    }

    /// Discovery + keys, cached for an hour (refetched early when a token names an unknown key).
    async fn meta(&self, force: bool) -> anyhow::Result<(Discovery, HashMap<String, VerifyingKey>)> {
        if !force
            && let Some(m) = self.meta.read().await.as_ref()
            && m.fetched.elapsed() < Duration::from_secs(3600)
        {
            return Ok((m.d.clone(), m.keys.clone()));
        }
        let m = self.fetch_meta().await?;
        let out = (m.d.clone(), m.keys.clone());
        *self.meta.write().await = Some(m);
        Ok(out)
    }

    /// Starts a sign-in that lands on `next` afterwards (or, with `link`, links a local user).
    /// Send the browser to `url` and set [`state_cookie`] with `state`.
    pub async fn start(&self, next: &str, link: Option<Link>) -> anyhow::Result<Started> {
        let (d, _) = self.meta(false).await?;
        let state = random_b64(24);
        let nonce = random_b64(24);
        let verifier = random_b64(48);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        self.remember(state.clone(), Pending { verifier, nonce: nonce.clone(), next: safe_next(Some(next)), link, created: Instant::now() });
        let mut u = url::Url::parse(&d.authorization_endpoint)?;
        u.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.cfg.client_id)
            .append_pair("redirect_uri", &self.redirect_uri)
            .append_pair("scope", "openid profile email groups")
            .append_pair("state", &state)
            .append_pair("nonce", &nonce)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");
        Ok(Started { url: u.into(), state })
    }

    /// Keeps a started sign-in. Anyone can start one, so the map is bounded: expired entries go
    /// first, then the oldest, so a flood cannot grow memory or block new sign-ins for long.
    fn remember(&self, state: String, pending: Pending) {
        let mut p = self.pending.lock().unwrap();
        p.retain(|_, x| x.created.elapsed() < Duration::from_secs(PENDING_SECS));
        while p.len() >= MAX_PENDING {
            let Some(oldest) = p.iter().min_by_key(|(_, x)| x.created).map(|(k, _)| k.clone()) else { break };
            p.remove(&oldest);
        }
        p.insert(state, pending);
    }

    /// Takes the sign-in `state` names, if the browser's state cookie matches it. A callback
    /// without the matching cookie was not started in this browser and leaves the entry alone.
    fn take(&self, state: &str, cookie_state: Option<&str>) -> anyhow::Result<Pending> {
        if !cookie_state.is_some_and(|c| same(c, state)) {
            bail!("sign-in was not started in this browser (state cookie missing or different)");
        }
        let p = self.pending.lock().unwrap().remove(state).ok_or_else(|| anyhow!("unknown or expired sign-in (state)"))?;
        if p.created.elapsed() > Duration::from_secs(PENDING_SECS) {
            bail!("sign-in took too long");
        }
        Ok(p)
    }

    /// Completes a sign-in: returns the verified claims and where to go next. `cookie_state` is
    /// the request's [`read_state_cookie`]; the app clears that cookie whatever the outcome.
    pub async fn finish(&self, code: &str, state: &str, cookie_state: Option<&str>) -> anyhow::Result<Finished> {
        let p = self.take(state, cookie_state)?;
        let (d, _) = self.meta(false).await?;
        let basic = STANDARD.encode(format!(
            "{}:{}",
            url::form_urlencoded::byte_serialize(self.cfg.client_id.as_bytes()).collect::<String>(),
            url::form_urlencoded::byte_serialize(self.secret.as_bytes()).collect::<String>()
        ));
        let resp = self
            .http
            .post(&d.token_endpoint)
            .header(reqwest::header::AUTHORIZATION, format!("Basic {basic}"))
            .form(&[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &self.redirect_uri), ("code_verifier", &p.verifier)])
            .send()
            .await?;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await.unwrap_or_default();
        if !status.is_success() {
            bail!("token endpoint: {status} {}", body["error_description"].as_str().or(body["error"].as_str()).unwrap_or(""));
        }
        let id_token = body["id_token"].as_str().ok_or_else(|| anyhow!("no id_token"))?;
        let claims = self.verify(id_token, &p.nonce).await?;
        Ok(Finished { claims, next: p.next, link: p.link })
    }

    async fn verify(&self, jwt: &str, nonce: &str) -> anyhow::Result<Claims> {
        let mut parts = jwt.split('.');
        let (h, c, s) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let header: serde_json::Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(h)?)?;
        if header["alg"] != "ES256" {
            bail!("unexpected ID token algorithm {}", header["alg"]);
        }
        let kid = header["kid"].as_str().unwrap_or("").to_string();
        let (_, mut keys) = self.meta(false).await?;
        if !keys.contains_key(&kid) {
            keys = self.meta(true).await?.1;
        }
        let key = keys.get(&kid).ok_or_else(|| anyhow!("ID token signed with an unknown key"))?;
        let sig = Signature::from_slice(&URL_SAFE_NO_PAD.decode(s)?).map_err(|_| anyhow!("bad signature encoding"))?;
        key.verify(format!("{h}.{c}").as_bytes(), &sig).map_err(|_| anyhow!("ID token signature is invalid"))?;
        let v: serde_json::Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(c)?)?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or_default();
        if v["iss"] != self.cfg.issuer.trim_end_matches('/') {
            bail!("ID token issuer mismatch");
        }
        let aud_ok = v["aud"] == self.cfg.client_id || v["aud"].as_array().is_some_and(|a| a.iter().any(|x| x == &self.cfg.client_id));
        if !aud_ok {
            bail!("ID token is for another client");
        }
        if v["exp"].as_i64().unwrap_or(0) < now - 60 {
            bail!("ID token expired");
        }
        if v["nonce"] != nonce {
            bail!("ID token nonce mismatch");
        }
        let sub = v["sub"].as_str().filter(|s| !s.is_empty()).ok_or_else(|| anyhow!("no sub"))?.to_string();
        Ok(Claims {
            sub,
            username: v["preferred_username"].as_str().unwrap_or("").to_string(),
            name: v["name"].as_str().map(str::to_string),
            email: v["email"].as_str().map(str::to_string),
            groups: v["groups"].as_array().map(|a| a.iter().filter_map(|g| g.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        })
    }

    /// Where to send the browser to also end the provider session (RP-initiated logout).
    pub async fn end_session_url(&self, post_logout: &str) -> Option<String> {
        let (d, _) = self.meta(false).await.ok()?;
        let mut u = url::Url::parse(d.end_session_endpoint.as_deref()?).ok()?;
        u.query_pairs_mut().append_pair("client_id", &self.cfg.client_id).append_pair("post_logout_redirect_uri", post_logout);
        Some(u.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::SigningKey;
    use p256::ecdsa::signature::Signer as _;

    fn sign(key: &SigningKey, kid: &str, claims: serde_json::Value) -> String {
        let h = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&serde_json::json!({"alg":"ES256","kid":kid})).unwrap());
        let c = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap());
        let sig: Signature = key.sign(format!("{h}.{c}").as_bytes());
        format!("{h}.{c}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes()))
    }

    fn client(tag: &str) -> (Oidc, PathBuf) {
        let dir = std::env::temp_dir().join(format!("oidc-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("s"), "secret\n").unwrap();
        let cfg = OidcConfig {
            issuer: "https://accounts.example.com".into(),
            client_id: "books".into(),
            client_secret_file: dir.join("s"),
            label: "Kutup".into(),
            password_login: true,
            auto_create: true,
            admin_group: Some("admins".into()),
            allowed_groups: vec![],
        };
        (Oidc::new(cfg, "https://books.example.com/").unwrap(), dir)
    }

    fn pending(created: Instant) -> Pending {
        Pending { verifier: "v".into(), nonce: "n".into(), next: "/".into(), link: None, created }
    }

    #[test]
    fn next_must_be_a_local_path() {
        for ok in ["/", "/books/3", "/c/abc?x=1&y=2#top", "/ü"] {
            assert_eq!(safe_next(Some(ok)), ok);
        }
        for bad in [
            "",
            "books",
            "https://evil.example",
            "//evil.example",
            "/\\evil.example",
            "/\t/evil.example",
            "/\n/evil.example",
            "/\r\nSet-Cookie: a=b",
            "/a\\b",
            "/a\u{0}b",
            "/a\u{7f}b",
            "/a\u{85}b",
        ] {
            assert_eq!(safe_next(Some(bad)), "/", "{bad:?}");
        }
        assert_eq!(safe_next(Some(&format!("/{}", "a".repeat(2048)))), "/");
        assert_eq!(safe_next(None), "/");
        // whatever comes out is a valid Location header value
        assert!(reqwest::header::HeaderValue::from_str(&safe_next(Some("/a\nb"))).is_ok());
    }

    #[test]
    fn state_cookie_roundtrip() {
        let c = state_cookie("abc", true);
        assert!(c.starts_with("kutup_oidc_state=abc; ") && c.contains("HttpOnly") && c.contains("SameSite=Lax") && c.contains("Max-Age=600") && c.ends_with("; Secure"));
        assert!(!state_cookie("abc", false).contains("Secure"));
        assert!(clear_state_cookie(true).contains("Max-Age=0"));
        assert_eq!(read_state_cookie(["a=1; kutup_oidc_state=abc; b=2"]).as_deref(), Some("abc"));
        assert_eq!(read_state_cookie(["a=1", "kutup_oidc_state=xyz"]).as_deref(), Some("xyz"));
        assert_eq!(read_state_cookie(["kutup_oidc_state="]), None);
        assert_eq!(read_state_cookie(["other=abc"]), None);
    }

    #[test]
    fn callback_needs_the_browsers_state_cookie() {
        let (o, dir) = client("state");
        o.remember("s1".into(), pending(Instant::now()));
        assert!(o.take("s1", None).is_err(), "no cookie");
        assert!(o.take("s1", Some("s2")).is_err(), "another sign-in's cookie");
        assert!(o.take("s1", Some("s1")).is_ok(), "a failed attempt does not use up the sign-in");
        assert!(o.take("s1", Some("s1")).is_err(), "single use");
        assert!(o.take("nope", Some("nope")).is_err(), "unknown state");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn pending_sign_ins_are_bounded() {
        let (o, dir) = client("bound");
        let t0 = Instant::now();
        o.remember("oldest".into(), pending(t0));
        for i in 0..MAX_PENDING - 1 {
            o.pending.lock().unwrap().insert(format!("s{i}"), pending(t0 + Duration::from_millis(1)));
        }
        o.remember("newest".into(), pending(t0 + Duration::from_millis(2)));
        assert_eq!(o.pending.lock().unwrap().len(), MAX_PENDING);
        assert!(o.take("oldest", Some("oldest")).is_err(), "the oldest entry made room");
        assert!(o.take("s0", Some("s0")).is_ok());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn verifies_tokens() {
        let (o, dir) = client("verify");
        assert_eq!(o.redirect_uri, "https://books.example.com/auth/kutup/callback");
        let key = SigningKey::from_bytes(&[7u8; 32].into()).unwrap();
        let d = Discovery {
            issuer: "https://accounts.example.com".into(),
            authorization_endpoint: "https://accounts.example.com/oauth2/authorize".into(),
            token_endpoint: "t".into(),
            jwks_uri: "j".into(),
            end_session_endpoint: None,
        };
        *o.meta.write().await = Some(Meta { d, keys: HashMap::from([("k1".to_string(), *key.verifying_key())]), fetched: Instant::now() });
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let good = serde_json::json!({"iss":"https://accounts.example.com","aud":"books","exp":now+60,"nonce":"n","sub":"u1","preferred_username":"aa","groups":["admins"]});
        let c = o.verify(&sign(&key, "k1", good.clone()), "n").await.unwrap();
        assert_eq!((c.sub.as_str(), c.username.as_str()), ("u1", "aa"));
        assert_eq!(c.is_admin(&o.cfg), Some(true));
        assert!(o.verify(&sign(&key, "k1", good.clone()), "other").await.is_err(), "nonce");
        let mut bad = good.clone();
        bad["aud"] = "chat".into();
        assert!(o.verify(&sign(&key, "k1", bad), "n").await.is_err(), "audience");
        let other = SigningKey::from_bytes(&[8u8; 32].into()).unwrap();
        assert!(o.verify(&sign(&other, "k1", good), "n").await.is_err(), "signature");
        // the authorize URL carries PKCE and the registered redirect
        let started = o.start("/books/3", None).await.unwrap();
        let u = &started.url;
        assert!(u.contains("code_challenge_method=S256") && u.contains("redirect_uri=https%3A%2F%2Fbooks.example.com%2Fauth%2Fkutup%2Fcallback"));
        assert!(u.contains(&format!("state={}", started.state)));
        let p = o.take(&started.state, Some(&started.state)).unwrap();
        assert_eq!((p.next.as_str(), p.link), ("/books/3", None));
        std::fs::remove_dir_all(&dir).ok();
    }
}
