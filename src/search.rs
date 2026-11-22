//! Full-text search over a user's messages (SQLite FTS5).
//!
//! The query language is small and always turned into safe FTS5 syntax:
//! words (all must match), "exact phrases", -excluded words, OR between terms,
//! and a trailing * for prefixes. Every term is quoted, so user input can never
//! break the FTS grammar. The index removes accents (ş→s, ü→u, …); the dotless
//! ı is matched against i as well, since Turkish text mixes both.

use serde::Serialize;
use sqlx::{FromRow, SqlitePool};

/// Marks around matched words in snippets (control characters, never in normal text).
pub const MARK_START: char = '\u{2}';
pub const MARK_END: char = '\u{3}';

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct Hit {
    /// The conversation's public id.
    pub conversation_id: String,
    pub title: String,
    pub message_id: i64,
    pub role: String,
    pub created_at: i64,
    /// Text around the match; matched words are wrapped in MARK_START / MARK_END.
    pub snippet: String,
}

#[derive(Debug, PartialEq)]
enum Token {
    Term {
        text: String,
        prefix: bool,
        phrase: bool,
        negated: bool,
    },
    Or,
}

fn tokenize(q: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut chars = q.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let negated = c == '-';
        if negated {
            chars.next();
        }
        if chars.peek() == Some(&'"') {
            chars.next();
            let text: String = chars.by_ref().take_while(|c| *c != '"').collect();
            if !text.trim().is_empty() {
                out.push(Token::Term {
                    text: text.trim().into(),
                    prefix: false,
                    phrase: true,
                    negated,
                });
            }
            continue;
        }
        let word: String = std::iter::from_fn(|| chars.next_if(|c| !c.is_whitespace())).collect();
        if word == "OR" && !negated {
            out.push(Token::Or);
            continue;
        }
        let prefix = word.ends_with('*');
        let text: String = word
            .trim_end_matches('*')
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '\'' || *c == '-' || *c == '.' || *c == '_')
            .collect();
        // keep only characters the tokenizer turns into words
        let text = text
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_string();
        if !text.is_empty() {
            out.push(Token::Term {
                text,
                prefix,
                phrase: false,
                negated,
            });
        }
    }
    out
}

/// One quoted FTS5 term; with i/ı in it, also the other spelling.
fn term(text: &str, prefix: bool) -> String {
    let quote = |t: &str| {
        format!(
            "\"{}\"{}",
            t.replace('"', "\"\""),
            if prefix { "*" } else { "" }
        )
    };
    let lower = text.to_lowercase();
    let swapped: String = lower
        .chars()
        .map(|c| match c {
            'ı' => 'i',
            'i' => 'ı',
            other => other,
        })
        .collect();
    if swapped != lower && (lower.contains('ı') || lower.contains('i')) {
        format!("({} OR {})", quote(&lower), quote(&swapped))
    } else {
        quote(&lower)
    }
}

/// Builds a safe FTS5 MATCH expression, or None when nothing searchable is left.
pub fn fts_query(q: &str) -> Option<String> {
    let tokens = tokenize(q);
    let mut positive: Vec<String> = Vec::new();
    let mut negative: Vec<String> = Vec::new();
    let mut pending_or = false;
    for t in tokens {
        match t {
            Token::Or => pending_or = !positive.is_empty(),
            Token::Term {
                text,
                prefix,
                phrase: _,
                negated,
            } => {
                let expr = term(&text, prefix);
                if negated {
                    negative.push(expr);
                } else if pending_or {
                    let last = positive.pop().expect("checked non-empty");
                    positive.push(format!("({last} OR {expr})"));
                    pending_or = false;
                } else {
                    positive.push(expr);
                }
            }
        }
    }
    if positive.is_empty() {
        return None; // FTS5 cannot search for "not X" alone
    }
    let mut out = positive.join(" AND ");
    for n in negative {
        out = format!("({out}) NOT {n}");
    }
    Some(out)
}

/// Searches one user's messages, best matches first (ties: newest first).
pub async fn search(
    pool: &SqlitePool,
    user_id: i64,
    q: &str,
    limit: i64,
) -> sqlx::Result<Vec<Hit>> {
    let Some(expr) = fts_query(q) else {
        return Ok(Vec::new());
    };
    sqlx::query_as(
        "SELECT c.public_id AS conversation_id, c.title, m.id AS message_id, m.role, m.created_at,
                snippet(messages_fts, 0, ?4, ?5, '…', 16) AS snippet
         FROM messages_fts
         JOIN messages m ON m.id = messages_fts.rowid
         JOIN conversations c ON c.id = m.conversation_id
         WHERE messages_fts MATCH ?1 AND c.user_id = ?2
         ORDER BY bm25(messages_fts), m.created_at DESC
         LIMIT ?3",
    )
    .bind(expr)
    .bind(user_id)
    .bind(limit)
    .bind(MARK_START.to_string())
    .bind(MARK_END.to_string())
    .fetch_all(pool)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[test]
    fn builds_safe_queries() {
        assert_eq!(
            fts_query("rust tokio").as_deref(),
            Some(r#""rust" AND ("tokio" OR "tokıo")"#)
        );
        assert_eq!(
            fts_query("\"exact phrase\"").as_deref(),
            Some(r#""exact phrase""#)
        );
        assert_eq!(fts_query("kompaks*").as_deref(), Some(r#""kompaks"*"#));
        assert_eq!(
            fts_query("caddy OR nginx").as_deref(),
            Some(r#"("caddy" OR ("nginx" OR "ngınx"))"#)
        );
        assert_eq!(
            fts_query("port -docker").as_deref(),
            Some(r#"("port") NOT "docker""#)
        );
        assert_eq!(fts_query("-only"), None);
        assert_eq!(fts_query("  ** \"\" "), None);
        // quotes and FTS operators inside input stay literal
        let q = fts_query(r#"a"b NEAR( c:d"#).unwrap();
        assert!(!q.contains("NEAR("));
    }

    #[tokio::test]
    async fn finds_own_messages_only() {
        let pool = db::test_pool().await;
        let a = db::create_user(&pool, "a", "h", false, 1)
            .await
            .unwrap()
            .unwrap();
        let b = db::create_user(&pool, "b", "h", false, 1)
            .await
            .unwrap()
            .unwrap();
        let ca = db::create_conversation(&pool, a, "Ağ ayarları", "m", None, 1)
            .await
            .unwrap();
        let cb = db::create_conversation(&pool, b, "Other", "m", None, 1)
            .await
            .unwrap();
        db::add_user_message(
            &pool,
            ca.id,
            "Caddy şifre ayarı nasıl yapılır? Istanbul sunucusu",
            2,
        )
        .await
        .unwrap();
        db::add_user_message(&pool, ca.id, "Docker yedekleme günlük çalışıyor", 3)
            .await
            .unwrap();
        db::add_user_message(&pool, cb.id, "caddy is in b's chat too", 4)
            .await
            .unwrap();

        let hits = search(&pool, a, "sifre", 10).await.unwrap();
        assert_eq!(hits.len(), 1, "accent-insensitive: sifre finds şifre");
        assert_eq!(hits[0].title, "Ağ ayarları");
        assert!(hits[0].snippet.contains(MARK_START));
        assert_eq!(
            hits[0].conversation_id, ca.public_id,
            "hits link by public id"
        );
        assert_eq!(ca.public_id.len(), 16);
        assert_ne!(ca.public_id, cb.public_id);
        assert_eq!(
            db::conversation_id(&pool, a, &ca.public_id).await.unwrap(),
            Some(ca.id)
        );
        assert_eq!(
            db::conversation_id(&pool, b, &ca.public_id).await.unwrap(),
            None,
            "another user's public id resolves to nothing"
        );

        assert_eq!(
            search(&pool, a, "caddy", 10).await.unwrap().len(),
            1,
            "b's message is not visible to a"
        );
        assert_eq!(search(&pool, a, "gunluk", 10).await.unwrap().len(), 1);
        assert_eq!(
            search(&pool, a, "yedek*", 10).await.unwrap().len(),
            1,
            "prefix"
        );
        assert_eq!(
            search(&pool, a, "ıstanbul", 10).await.unwrap().len(),
            1,
            "ı also matches i"
        );
        assert_eq!(
            search(&pool, a, "caddy -docker", 10).await.unwrap().len(),
            1
        );
        assert_eq!(
            search(&pool, a, "\"yedekleme günlük\"", 10)
                .await
                .unwrap()
                .len(),
            1,
            "phrase"
        );

        // deleting a conversation removes its messages from the index
        db::delete_conversation(&pool, a, ca.id).await.unwrap();
        assert!(search(&pool, a, "caddy", 10).await.unwrap().is_empty());
    }
}
