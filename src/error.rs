use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kutup_home_oidc_client::LinkRefusal;
use serde_json::{Map, Value, json};
use tracing::error;

/// What a client is told about a refused request.
///
/// `code` is stable and is what the web interface translates (`errors.<code>` in its locale
/// files); `text` is the English wording for API clients and logs; `params` are named values a
/// translation may use (`{{max}}`). A new message needs a new code and an entry in every locale
/// file, and nothing else.
#[derive(Debug)]
pub struct Msg {
    pub code: &'static str,
    pub text: String,
    pub params: Vec<(&'static str, Value)>,
}

#[derive(Debug)]
pub enum ApiError {
    BadRequest(Msg),
    Unauthorized,
    WrongPassword,
    Forbidden(Msg),
    NotFound,
    Conflict(Msg),
    TooManyRequests,
    /// A usage limit is reached; `retry_at` is when usage can first drop (unix seconds).
    LimitReached {
        window: &'static str,
        kind: &'static str,
        limit: i64,
        retry_at: i64,
    },
    /// A service this one depends on failed or is not reachable.
    Upstream(Msg),
    Internal(anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

fn msg(code: &'static str, text: impl Into<String>) -> Msg {
    Msg { code, text: text.into(), params: Vec::new() }
}

impl ApiError {
    pub fn bad(code: &'static str, text: impl Into<String>) -> Self {
        ApiError::BadRequest(msg(code, text))
    }
    pub fn forbidden(code: &'static str, text: impl Into<String>) -> Self {
        ApiError::Forbidden(msg(code, text))
    }
    pub fn conflict(code: &'static str, text: impl Into<String>) -> Self {
        ApiError::Conflict(msg(code, text))
    }
    pub fn upstream(code: &'static str, text: impl Into<String>) -> Self {
        ApiError::Upstream(msg(code, text))
    }
    /// A named value for the translation; no effect on the variants without a message.
    pub fn param(mut self, name: &'static str, value: impl Into<Value>) -> Self {
        if let ApiError::BadRequest(m) | ApiError::Forbidden(m) | ApiError::Conflict(m) | ApiError::Upstream(m) =
            &mut self
        {
            m.params.push((name, value.into()));
        }
        self
    }
    /// Why a user could not be linked to a Kutup account (`NoSuchUser` is a plain 404).
    pub fn link_refused(why: LinkRefusal) -> Self {
        match why {
            LinkRefusal::NoSuchUser => ApiError::NotFound,
            LinkRefusal::AlreadyLinked => ApiError::conflict("kutup_already_linked", why.message()),
            LinkRefusal::InUse => ApiError::conflict("kutup_account_in_use", why.message()),
            _ => ApiError::conflict("kutup_link_refused", why.message()),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let fixed = |code: &'static str, text: &str| msg(code, text);
        let (status, msg) = match self {
            ApiError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, fixed("not_logged_in", "not logged in")),
            ApiError::WrongPassword => (StatusCode::UNAUTHORIZED, fixed("wrong_passphrase", "wrong passphrase")),
            ApiError::Forbidden(m) => (StatusCode::FORBIDDEN, m),
            ApiError::NotFound => (StatusCode::NOT_FOUND, fixed("not_found", "not found")),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, m),
            ApiError::TooManyRequests => {
                (StatusCode::TOO_MANY_REQUESTS, fixed("too_many_attempts", "too many attempts, wait a few minutes"))
            }
            ApiError::LimitReached { window, kind, limit, retry_at } => {
                let mut m = fixed("limit", &format!("usage limit reached ({kind} per {window})"));
                m.params = vec![
                    ("window", window.into()),
                    ("kind", kind.into()),
                    ("limit", limit.into()),
                    ("retry_at", retry_at.into()),
                ];
                (StatusCode::TOO_MANY_REQUESTS, m)
            }
            ApiError::Upstream(m) => (StatusCode::BAD_GATEWAY, m),
            ApiError::Internal(e) => {
                error!("internal error: {e:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, fixed("internal_error", "internal error"))
            }
        };
        let mut body = json!({ "error": msg.text, "code": msg.code });
        if !msg.params.is_empty() {
            if msg.code == "limit" {
                // the limit's fields also stay at the top level, where clients have read them
                for (k, v) in &msg.params {
                    body[*k] = v.clone();
                }
            }
            body["params"] = Value::Object(msg.params.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<Map<_, _>>());
        }
        (status, Json(body)).into_response()
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        ApiError::Internal(e.into())
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError::Internal(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn body(r: Response) -> Value {
        let b = axum::body::to_bytes(r.into_body(), 1 << 16).await.unwrap();
        serde_json::from_slice(&b).unwrap()
    }

    #[tokio::test]
    async fn body_carries_code_text_and_params() {
        let r = ApiError::bad("passphrase_too_short", "passphrase needs at least 12 characters").param("min", 12).into_response();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        assert_eq!(
            body(r).await,
            json!({ "error": "passphrase needs at least 12 characters", "code": "passphrase_too_short", "params": { "min": 12 } })
        );
    }

    #[tokio::test]
    async fn limit_keeps_its_fields_at_the_top_level() {
        let r = ApiError::LimitReached { window: "day", kind: "tokens", limit: 50, retry_at: 7 }.into_response();
        assert_eq!(r.status(), StatusCode::TOO_MANY_REQUESTS);
        let p = json!({ "window": "day", "kind": "tokens", "limit": 50, "retry_at": 7 });
        let mut want = json!({ "error": "usage limit reached (tokens per day)", "code": "limit", "params": p });
        for (k, v) in p.as_object().unwrap() {
            want[k] = v.clone();
        }
        assert_eq!(body(r).await, want);
    }

    /// Every code the server can send has an English text in the web interface (the type of
    /// the other locale files then requires it there too).
    #[test]
    fn every_error_code_has_a_text_in_the_web_interface() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut codes = std::collections::BTreeSet::new();
        let mut dirs = vec![root.join("src")];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    let calls = [
                        "ApiError::bad(",
                        "ApiError::forbidden(",
                        "ApiError::conflict(",
                        "ApiError::upstream(",
                        "fixed(",
                        // the error events of a streamed reply
                        "\"code\":",
                    ];
                    for call in calls {
                        for (i, _) in text.match_indices(call) {
                            // the code may be on the next line
                            let Some(rest) = text[i + call.len()..].trim_start().strip_prefix('"') else { continue };
                            let code = &rest[..rest.find('"').unwrap()];
                            if !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
                                codes.insert(code.to_string());
                            }
                        }
                    }
                }
            }
        }
        assert!(codes.len() > 10, "found only {codes:?}");
        let en = std::fs::read_to_string(root.join("web/src/locales/en.ts")).unwrap();
        let start = en.find("  errors: {").expect("errors section in en.ts");
        let section = &en[start..start + en[start..].find("\n  },").unwrap()];
        let missing: Vec<_> = codes.iter().filter(|c| !section.contains(&format!("\n    {c}: "))).collect();
        assert!(missing.is_empty(), "no text in web/src/locales/en.ts for: {missing:?}");
    }
}
