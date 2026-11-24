//! The little text the server writes itself: the labels of a conversation exported as Markdown
//! (everything else is the web interface, which has its own locale files in `web/src/locales`).
//!
//! Adding a language: one more `Catalog` constant and its entry in `LANGUAGES`. A catalog is a
//! struct, so a language with a missing text does not compile.

use axum::http::HeaderMap;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};

/// Same name as the web interface's choice (`web/src/i18n.ts`), which it also keeps as a cookie
/// so that the server follows it.
pub const LANGUAGE_COOKIE: &str = "kutup-lang";

pub struct Catalog {
    /// BCP 47 primary tag.
    pub code: &'static str,
    /// Before the conversation's model, under its title.
    pub export_model: &'static str,
    /// Heading of the person's own messages.
    pub export_you: &'static str,
    /// Heading of the model's replies, before the model's name in parentheses.
    pub export_assistant: &'static str,
}

pub const EN: Catalog = Catalog { code: "en", export_model: "Model", export_you: "You", export_assistant: "Assistant" };

pub const TR: Catalog = Catalog { code: "tr", export_model: "Model", export_you: "Siz", export_assistant: "Asistan" };

/// The first is the fallback.
pub const LANGUAGES: &[&Catalog] = &[&EN, &TR];

fn by_code(tag: &str) -> Option<&'static Catalog> {
    let primary = tag.trim().split(['-', '_']).next()?.to_ascii_lowercase();
    LANGUAGES.iter().copied().find(|c| c.code == primary)
}

/// The language the person chose in the web interface, else the browser's preference, else the
/// first of `LANGUAGES`.
pub fn pick(headers: &HeaderMap) -> &'static Catalog {
    let chosen = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == LANGUAGE_COOKIE)
        .and_then(|(_, v)| by_code(v));
    if let Some(c) = chosen {
        return c;
    }
    let mut prefs: Vec<(f32, &str)> = headers
        .get(ACCEPT_LANGUAGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(',')
        .filter_map(|part| {
            let mut it = part.split(';');
            let tag = it.next()?.trim();
            let q = it.find_map(|p| p.trim().strip_prefix("q=")).and_then(|q| q.parse().ok()).unwrap_or(1.0);
            (!tag.is_empty() && q > 0.0).then_some((q, tag))
        })
        .collect();
    prefs.sort_by(|a, b| b.0.total_cmp(&a.0));
    prefs.into_iter().find_map(|(_, tag)| by_code(tag)).unwrap_or(LANGUAGES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut m = HeaderMap::new();
        for (k, v) in pairs {
            m.append(axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(), v.parse().unwrap());
        }
        m
    }

    #[test]
    fn cookie_then_browser_then_english() {
        assert_eq!(pick(&h(&[])).code, "en");
        assert_eq!(pick(&h(&[("accept-language", "tr-TR,tr;q=0.9,en;q=0.8")])).code, "tr");
        assert_eq!(pick(&h(&[("accept-language", "de-DE,de;q=0.9,tr;q=0.5")])).code, "tr");
        assert_eq!(pick(&h(&[("accept-language", "de,fr;q=0.5")])).code, "en");
        assert_eq!(pick(&h(&[("accept-language", "tr;q=0.2,en;q=0.9")])).code, "en");
        assert_eq!(pick(&h(&[("accept-language", "tr"), ("cookie", "a=1; kutup-lang=en")])).code, "en");
        assert_eq!(pick(&h(&[("accept-language", "en"), ("cookie", "kutup-lang=xx")])).code, "en");
    }
}
