//! Per-user usage limits (tokens and messages per hour / day / week / 30 days).
//!
//! Every chat user shares one upstream key, so the limits live here: a default
//! profile for everyone, optional per-user overrides (custom values or
//! "unlimited"), and a usage ledger that survives deleting chats. Admins are
//! never limited. Limits are checked before a message is sent; a reply that is
//! already streaming may go past a limit, the next message is then refused.

use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqlitePool};

use crate::error::ApiError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Window {
    Hour,
    Day,
    Week,
    Month,
}

impl Window {
    pub const ALL: [Window; 4] = [Window::Hour, Window::Day, Window::Week, Window::Month];

    pub fn secs(self) -> i64 {
        match self {
            Window::Hour => 3_600,
            Window::Day => 86_400,
            Window::Week => 7 * 86_400,
            Window::Month => 30 * 86_400,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Window::Hour => "hour",
            Window::Day => "day",
            Window::Week => "week",
            Window::Month => "month",
        }
    }
}

/// A limit profile. In the default profile `None` means "no limit"; in a user
/// override it means "use the default".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, FromRow)]
pub struct Limits {
    #[serde(default)]
    pub unlimited: bool,
    pub hour_tokens: Option<i64>,
    pub day_tokens: Option<i64>,
    pub week_tokens: Option<i64>,
    pub month_tokens: Option<i64>,
    pub hour_messages: Option<i64>,
    pub day_messages: Option<i64>,
    pub week_messages: Option<i64>,
    pub month_messages: Option<i64>,
    pub max_output_tokens: Option<i64>,
}

impl Limits {
    pub fn tokens(&self, w: Window) -> Option<i64> {
        match w {
            Window::Hour => self.hour_tokens,
            Window::Day => self.day_tokens,
            Window::Week => self.week_tokens,
            Window::Month => self.month_tokens,
        }
    }

    pub fn messages(&self, w: Window) -> Option<i64> {
        match w {
            Window::Hour => self.hour_messages,
            Window::Day => self.day_messages,
            Window::Week => self.week_messages,
            Window::Month => self.month_messages,
        }
    }

    /// Each field of `self` (a user override), falling back to `default`.
    pub fn over(&self, default: &Limits) -> Limits {
        Limits {
            unlimited: false,
            hour_tokens: self.hour_tokens.or(default.hour_tokens),
            day_tokens: self.day_tokens.or(default.day_tokens),
            week_tokens: self.week_tokens.or(default.week_tokens),
            month_tokens: self.month_tokens.or(default.month_tokens),
            hour_messages: self.hour_messages.or(default.hour_messages),
            day_messages: self.day_messages.or(default.day_messages),
            week_messages: self.week_messages.or(default.week_messages),
            month_messages: self.month_messages.or(default.month_messages),
            max_output_tokens: self.max_output_tokens.or(default.max_output_tokens),
        }
    }

    pub fn validate(&self) -> Result<(), ApiError> {
        let counts = [
            self.hour_tokens,
            self.day_tokens,
            self.week_tokens,
            self.month_tokens,
            self.hour_messages,
            self.day_messages,
            self.week_messages,
            self.month_messages,
        ];
        if counts.iter().flatten().any(|v| *v < 0) {
            return Err(ApiError::bad("limit_negative", "limits cannot be negative"));
        }
        if self.max_output_tokens.is_some_and(|v| v < 1) {
            return Err(ApiError::bad(
                "max_output_tokens_too_low",
                "max output tokens must be at least 1",
            )
            .param("min", 1));
        }
        Ok(())
    }
}

/// What applies to one user right now.
#[derive(Debug, Clone, Serialize)]
pub struct Effective {
    /// No limit applies (admin, or an "unlimited" override).
    pub unlimited: bool,
    pub limits: Limits,
}

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct WindowUsage {
    pub tokens: i64,
    pub messages: i64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
pub struct Usage {
    pub hour: WindowUsage,
    pub day: WindowUsage,
    pub week: WindowUsage,
    pub month: WindowUsage,
}

impl Usage {
    pub fn get(&self, w: Window) -> WindowUsage {
        match w {
            Window::Hour => self.hour,
            Window::Day => self.day,
            Window::Week => self.week,
            Window::Month => self.month,
        }
    }
}

macro_rules! limit_cols {
    () => {
        "unlimited, hour_tokens, day_tokens, week_tokens, month_tokens, \
     hour_messages, day_messages, week_messages, month_messages, max_output_tokens"
    };
}

pub async fn default_limits(pool: &SqlitePool) -> sqlx::Result<Limits> {
    sqlx::query_as(concat!("SELECT ", limit_cols!(), " FROM limit_profiles WHERE user_id IS NULL"))
    .fetch_one(pool)
    .await
}

pub async fn user_override(pool: &SqlitePool, user_id: i64) -> sqlx::Result<Option<Limits>> {
    sqlx::query_as(concat!("SELECT ", limit_cols!(), " FROM limit_profiles WHERE user_id = ?"))
    .bind(user_id)
    .fetch_optional(pool)
    .await
}

pub async fn set_default(pool: &SqlitePool, l: &Limits) -> sqlx::Result<()> {
    bind_all(sqlx::query(
        "UPDATE limit_profiles SET unlimited = 0, hour_tokens = ?, day_tokens = ?, week_tokens = ?,
             month_tokens = ?, hour_messages = ?, day_messages = ?, week_messages = ?, month_messages = ?,
             max_output_tokens = ? WHERE user_id IS NULL",
    ), l)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn set_override(pool: &SqlitePool, user_id: i64, l: &Limits) -> sqlx::Result<()> {
    bind_all(
        sqlx::query(
            "INSERT INTO limit_profiles (hour_tokens, day_tokens, week_tokens, month_tokens, hour_messages,
                 day_messages, week_messages, month_messages, max_output_tokens, unlimited, user_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT (user_id) DO UPDATE SET hour_tokens = excluded.hour_tokens,
                 day_tokens = excluded.day_tokens, week_tokens = excluded.week_tokens,
                 month_tokens = excluded.month_tokens, hour_messages = excluded.hour_messages,
                 day_messages = excluded.day_messages, week_messages = excluded.week_messages,
                 month_messages = excluded.month_messages, max_output_tokens = excluded.max_output_tokens,
                 unlimited = excluded.unlimited",
        ),
        l,
    )
    .bind(l.unlimited)
    .bind(user_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn clear_override(pool: &SqlitePool, user_id: i64) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM limit_profiles WHERE user_id = ?")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

fn bind_all<'q>(
    q: sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments>,
    l: &Limits,
) -> sqlx::query::Query<'q, sqlx::Sqlite, sqlx::sqlite::SqliteArguments> {
    q.bind(l.hour_tokens)
        .bind(l.day_tokens)
        .bind(l.week_tokens)
        .bind(l.month_tokens)
        .bind(l.hour_messages)
        .bind(l.day_messages)
        .bind(l.week_messages)
        .bind(l.month_messages)
        .bind(l.max_output_tokens)
}

/// The limits that apply to a user: none for admins and "unlimited" overrides,
/// otherwise the override's values falling back to the default.
pub async fn effective(pool: &SqlitePool, user_id: i64, is_admin: bool) -> sqlx::Result<Effective> {
    let default = default_limits(pool).await?;
    if is_admin {
        return Ok(Effective {
            unlimited: true,
            limits: Limits::default(),
        });
    }
    Ok(match user_override(pool, user_id).await? {
        Some(o) if o.unlimited => Effective {
            unlimited: true,
            limits: Limits::default(),
        },
        Some(o) => Effective {
            unlimited: false,
            limits: o.over(&default),
        },
        None => Effective {
            unlimited: false,
            limits: Limits {
                unlimited: false,
                ..default
            },
        },
    })
}

pub async fn usage(pool: &SqlitePool, user_id: i64, now: i64) -> sqlx::Result<Usage> {
    let [h, d, w, m] = Window::ALL.map(|w| now - w.secs());
    let row: (i64, i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
            COALESCE(SUM(CASE WHEN ts > ?1 THEN prompt_tokens + completion_tokens END), 0),
            COUNT(CASE WHEN ts > ?1 THEN 1 END),
            COALESCE(SUM(CASE WHEN ts > ?2 THEN prompt_tokens + completion_tokens END), 0),
            COUNT(CASE WHEN ts > ?2 THEN 1 END),
            COALESCE(SUM(CASE WHEN ts > ?3 THEN prompt_tokens + completion_tokens END), 0),
            COUNT(CASE WHEN ts > ?3 THEN 1 END),
            COALESCE(SUM(prompt_tokens + completion_tokens), 0),
            COUNT(*)
         FROM usage_events WHERE user_id = ?5 AND ts > ?4",
    )
    .bind(h)
    .bind(d)
    .bind(w)
    .bind(m)
    .bind(user_id)
    .fetch_one(pool)
    .await?;
    Ok(Usage {
        hour: WindowUsage {
            tokens: row.0,
            messages: row.1,
        },
        day: WindowUsage {
            tokens: row.2,
            messages: row.3,
        },
        week: WindowUsage {
            tokens: row.4,
            messages: row.5,
        },
        month: WindowUsage {
            tokens: row.6,
            messages: row.7,
        },
    })
}

pub async fn record(
    pool: &SqlitePool,
    user_id: i64,
    ts: i64,
    prompt_tokens: i64,
    completion_tokens: i64,
    model: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO usage_events (user_id, ts, prompt_tokens, completion_tokens, model) VALUES (?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(ts)
    .bind(prompt_tokens)
    .bind(completion_tokens)
    .bind(model)
    .execute(pool)
    .await?;
    Ok(())
}

/// Which limit (if any) is reached, checked from the shortest window up.
pub fn reached(eff: &Effective, usage: &Usage) -> Option<(Window, &'static str, i64)> {
    if eff.unlimited {
        return None;
    }
    for w in Window::ALL {
        let used = usage.get(w);
        if let Some(l) = eff.limits.messages(w).filter(|l| used.messages >= *l) {
            return Some((w, "messages", l));
        }
        if let Some(l) = eff.limits.tokens(w).filter(|l| used.tokens >= *l) {
            return Some((w, "tokens", l));
        }
    }
    None
}

/// When the oldest event inside the window leaves it (the earliest time usage can drop).
pub async fn eases_at(pool: &SqlitePool, user_id: i64, w: Window, now: i64) -> sqlx::Result<i64> {
    let row: (Option<i64>,) =
        sqlx::query_as("SELECT MIN(ts) FROM usage_events WHERE user_id = ? AND ts > ?")
            .bind(user_id)
            .bind(now - w.secs())
            .fetch_one(pool)
            .await?;
    Ok(row.0.map_or(now, |t| t + w.secs()))
}

/// Refuses a new message when one of the user's limits is reached.
pub async fn check(
    pool: &SqlitePool,
    user_id: i64,
    is_admin: bool,
    now: i64,
) -> Result<Effective, ApiError> {
    let eff = effective(pool, user_id, is_admin).await?;
    if eff.unlimited {
        return Ok(eff);
    }
    let used = usage(pool, user_id, now).await?;
    if let Some((window, kind, limit)) = reached(&eff, &used) {
        let retry_at = eases_at(pool, user_id, window, now).await?;
        return Err(ApiError::LimitReached {
            window: window.name(),
            kind,
            limit,
            retry_at,
        });
    }
    Ok(eff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    #[tokio::test]
    async fn defaults_overrides_and_checks() {
        let pool = db::test_pool().await;
        let u = db::create_user(&pool, "u", "h", false, 1)
            .await
            .unwrap()
            .unwrap();
        let admin = db::create_user(&pool, "a", "h", true, 1)
            .await
            .unwrap()
            .unwrap();
        let now = 1_000_000;

        // no limits by default
        assert!(check(&pool, u, false, now).await.is_ok());

        set_default(
            &pool,
            &Limits {
                day_messages: Some(2),
                hour_tokens: Some(100),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        record(&pool, u, now - 7200, 10, 10, "m").await.unwrap(); // 2 h ago: counts for the day only
        record(&pool, u, now - 60, 30, 30, "m").await.unwrap();
        let used = usage(&pool, u, now).await.unwrap();
        assert_eq!(
            used.hour,
            WindowUsage {
                tokens: 60,
                messages: 1
            }
        );
        assert_eq!(
            used.day,
            WindowUsage {
                tokens: 80,
                messages: 2
            }
        );

        match check(&pool, u, false, now).await {
            Err(ApiError::LimitReached {
                window,
                kind,
                limit,
                retry_at,
            }) => {
                assert_eq!((window, kind, limit), ("day", "messages", 2));
                assert_eq!(retry_at, now - 7200 + 86_400);
            }
            other => panic!("expected the day message limit, got {other:?}"),
        }
        assert!(
            check(&pool, admin, true, now).await.is_ok(),
            "admins are never limited"
        );

        // a custom override raises the day limit but keeps the default hour limit
        set_override(
            &pool,
            u,
            &Limits {
                day_messages: Some(10),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let eff = effective(&pool, u, false).await.unwrap();
        assert_eq!(
            (eff.limits.day_messages, eff.limits.hour_tokens),
            (Some(10), Some(100))
        );
        assert!(check(&pool, u, false, now).await.is_ok());

        // the hour token limit then applies
        record(&pool, u, now - 30, 30, 20, "m").await.unwrap();
        assert!(matches!(
            check(&pool, u, false, now).await,
            Err(ApiError::LimitReached {
                window: "hour",
                kind: "tokens",
                ..
            })
        ));

        set_override(
            &pool,
            u,
            &Limits {
                unlimited: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(check(&pool, u, false, now).await.unwrap().unlimited);
        clear_override(&pool, u).await.unwrap();
        assert!(user_override(&pool, u).await.unwrap().is_none());
    }

    #[test]
    fn validation() {
        assert!(
            Limits {
                day_tokens: Some(-1),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Limits {
                max_output_tokens: Some(0),
                ..Default::default()
            }
            .validate()
            .is_err()
        );
        assert!(
            Limits {
                day_tokens: Some(0),
                ..Default::default()
            }
            .validate()
            .is_ok()
        );
    }
}
