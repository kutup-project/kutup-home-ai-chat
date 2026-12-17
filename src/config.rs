use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::Deserialize;

/// Environment variable holding the upstream API key (kept out of the config file).
pub const KEY_ENV: &str = "KUTUP_AI_CHAT_UPSTREAM_KEY";
/// Environment variable holding the kutup-crawl API key (optional).
pub const CRAWL_KEY_ENV: &str = "KUTUP_AI_CHAT_CRAWL_KEY";
/// Environment variable holding the kutup-sandbox API key (optional).
pub const SANDBOX_KEY_ENV: &str = "KUTUP_AI_CHAT_SANDBOX_KEY";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_listen")]
    pub listen: SocketAddr,
    #[serde(default = "default_db")]
    pub db: PathBuf,
    /// Built frontend (web/dist). When unset only the API is served.
    pub static_dir: Option<PathBuf>,
    /// Origins allowed to make state-changing requests, e.g. "https://chat.example.com".
    pub allowed_origins: Vec<String>,
    #[serde(default = "yes")]
    pub cookie_secure: bool,
    #[serde(default = "default_session_days")]
    pub session_days: u32,
    pub upstream: Upstream,
    #[serde(default)]
    pub tools: Tools,
    #[serde(default)]
    pub compaction: Compaction,
    #[serde(default)]
    pub files: Files,
    /// "Sign in with Kutup" (kutup-home-account).
    pub oidc: Option<kutup_home_oidc_client::OidcConfig>,
}

/// Summarizing the older part of long chats (`[compaction]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Compaction {
    /// Compact automatically before a message would overflow the threshold.
    pub auto: bool,
    /// Tokens kept free below the context window: max(reserve_percent of the window, reserve_tokens).
    pub reserve_percent: u8,
    pub reserve_tokens: i64,
    /// Recent tokens kept word for word (capped at a quarter of the threshold).
    pub keep_tokens: i64,
    /// Upper bound for the summary's length.
    pub summary_max_tokens: i64,
}

impl Default for Compaction {
    fn default() -> Self {
        Self {
            auto: true,
            reserve_percent: 15,
            reserve_tokens: 16_384,
            keep_tokens: 20_000,
            summary_max_tokens: 4_096,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Upstream {
    /// OpenAI-compatible base URL ending in /v1.
    pub base_url: String,
    pub default_model: String,
    pub system_prompt: Option<String>,
    #[serde(default = "default_read_timeout")]
    pub read_timeout_secs: u64,
    /// Context window (tokens) assumed for models not listed in `context_windows`.
    #[serde(default = "default_context_window")]
    pub context_window: i64,
    /// Per-model context windows, e.g. { "local/Qwen3.8" = 131072 }.
    #[serde(default)]
    pub context_windows: std::collections::HashMap<String, i64>,
    /// Optional speech-to-text model id on the same upstream (e.g. "stt/Qwen3-ASR-1.7B").
    #[serde(default)]
    pub stt_model: Option<String>,
    /// Optional text-to-speech model id on the same upstream (e.g. "tts/chatterbox-multilingual").
    #[serde(default)]
    pub tts_model: Option<String>,
    /// Optional vision OCR model id on the same upstream (e.g. "ocr/PaddleOCR-VL-1.8").
    #[serde(default)]
    pub ocr_model: Option<String>,
    /// Optional image generation model id on the same upstream (e.g. "image/Qwen-Image-2.1").
    #[serde(default)]
    pub image_model: Option<String>,
}

/// Tools the model may call (`[tools]`); all off unless configured.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Tools {
    /// SearXNG base URL (JSON format enabled) for `web_search`; unset = no web search.
    pub searxng_url: Option<String>,
    /// Allow `web_fetch` (public http/https pages only).
    pub web_fetch: bool,
    /// kutup-crawl base URL: `web_fetch` then reads through it (pages that need JavaScript,
    /// PDFs) instead of downloading pages itself.
    pub crawl_url: Option<String>,
    /// Offer `pdf_pages` (PDF pages as images; needs `crawl_url` and a model that can see images).
    pub pdf_pages: bool,
    /// Search results passed to the model.
    pub search_results: usize,
    pub fetch_timeout_secs: u64,
    pub fetch_max_bytes: usize,
    /// Characters of page text passed to the model per fetch.
    pub fetch_chars: usize,
    /// Tool rounds per reply before the model must answer.
    pub max_rounds: usize,
    /// Optional kutup-sandbox base URL (e.g. "http://10.17.17.29:8099") for `run_code`.
    pub sandbox_url: Option<String>,
    /// Default timeout for `run_code` executions in seconds.
    pub sandbox_timeout_secs: u64,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            searxng_url: None,
            web_fetch: false,
            crawl_url: None,
            pdf_pages: false,
            search_results: 8,
            fetch_timeout_secs: 20,
            fetch_max_bytes: 3_000_000,
            fetch_chars: 15_000,
            max_rounds: 6,
            sandbox_url: None,
            sandbox_timeout_secs: 30,
        }
    }
}

/// Chat file uploads and artifacts (`[files]`); disabled until `dir` is set.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Files {
    /// Directory holding versioned file blobs (`folder` backend). Unset = files disabled.
    pub dir: Option<PathBuf>,
    /// Maximum size of a single uploaded or generated file in bytes.
    pub max_file_bytes: usize,
    /// Maximum total bytes stored across all files for one user.
    pub max_user_bytes: u64,
    /// Maximum total bytes stored across the entire application.
    pub max_total_bytes: u64,
    /// Maximum size of an uploaded image inlined as `image_url` to the model.
    pub max_inline_image_bytes: usize,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            dir: None,
            max_file_bytes: 50 * 1024 * 1024,
            max_user_bytes: 10 * 1024 * 1024 * 1024,
            max_total_bytes: 100 * 1024 * 1024 * 1024,
            max_inline_image_bytes: 5 * 1024 * 1024,
        }
    }
}

impl Config {
    fn validate(&self) -> anyhow::Result<()> {
        if self.allowed_origins.is_empty() {
            bail!("allowed_origins must list at least one origin");
        }
        for o in &self.allowed_origins {
            if !(o.starts_with("https://") || o.starts_with("http://")) || o.ends_with('/') {
                bail!(
                    "allowed origin {o:?} must look like https://host[:port] (no trailing slash)"
                );
            }
        }
        let base = self.upstream.base_url.trim_end_matches('/');
        if !(base.starts_with("https://") || base.starts_with("http://")) {
            bail!("upstream.base_url must be an http(s) URL");
        }
        if let Some(u) = &self.tools.searxng_url
            && !(u.starts_with("https://") || u.starts_with("http://"))
        {
            bail!("tools.searxng_url must be an http(s) URL");
        }
        if let Some(u) = &self.tools.crawl_url
            && !(u.starts_with("https://") || u.starts_with("http://"))
        {
            bail!("tools.crawl_url must be an http(s) URL");
        }
        if self.tools.pdf_pages && self.tools.crawl_url.is_none() {
            bail!("tools.pdf_pages needs tools.crawl_url");
        }
        if self.tools.max_rounds == 0 || self.tools.max_rounds > 20 {
            bail!("tools.max_rounds must be 1-20");
        }
        if self.upstream.context_window < 4_096
            || self.upstream.context_windows.values().any(|w| *w < 4_096)
        {
            bail!("context windows must be at least 4096 tokens");
        }
        if self.compaction.reserve_percent > 50 {
            bail!("compaction.reserve_percent must be 0-50");
        }
        if self.session_days == 0 {
            bail!("session_days must be > 0");
        }
        Ok(())
    }
}

pub fn parse(text: &str) -> anyhow::Result<Config> {
    let cfg: Config = toml::from_str(text)?;
    cfg.validate()?;
    Ok(cfg)
}

pub fn load(path: &Path) -> anyhow::Result<Config> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse(&text).with_context(|| format!("parsing {}", path.display()))
}

fn default_listen() -> SocketAddr {
    ([127, 0, 0, 1], 8090).into()
}
fn default_db() -> PathBuf {
    "/var/lib/kutup-ai-chat/kutup-ai-chat.db".into()
}
fn yes() -> bool {
    true
}
fn default_session_days() -> u32 {
    30
}
fn default_read_timeout() -> u64 {
    300
}
fn default_context_window() -> i64 {
    131_072
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = r#"
        allowed_origins = ["https://chat.example.com"]
        [upstream]
        base_url = "https://llm.example.com/v1"
        default_model = "m"
    "#;

    #[test]
    fn parses_minimal() {
        let cfg = parse(OK).unwrap();
        assert!(cfg.cookie_secure);
        assert_eq!(cfg.session_days, 30);
        assert!(cfg.static_dir.is_none());
    }

    /// config.example.toml documents every key with its default; it must load as it is and
    /// with the commented-out `[oidc]` block switched on.
    #[test]
    fn example_config_parses() {
        let example = include_str!("../config.example.toml");
        let cfg = parse(example).unwrap();
        assert!(cfg.oidc.is_none());
        assert_eq!(cfg.upstream.context_window, default_context_window());
        assert_eq!(cfg.upstream.read_timeout_secs, default_read_timeout());
        assert_eq!(cfg.session_days, default_session_days());
        let (t, d) = (&cfg.tools, Tools::default());
        assert_eq!(
            (t.search_results, t.fetch_timeout_secs, t.fetch_max_bytes, t.fetch_chars, t.max_rounds),
            (d.search_results, d.fetch_timeout_secs, d.fetch_max_bytes, d.fetch_chars, d.max_rounds)
        );
        let (c, d) = (&cfg.compaction, Compaction::default());
        assert_eq!(
            (c.auto, c.reserve_percent, c.reserve_tokens, c.keep_tokens, c.summary_max_tokens),
            (d.auto, d.reserve_percent, d.reserve_tokens, d.keep_tokens, d.summary_max_tokens)
        );

        let (before, oidc) = example.split_once("# [oidc]").expect("commented [oidc] block");
        let oidc: String = format!("# [oidc]{oidc}").lines().map(|l| l.strip_prefix("# ").unwrap_or(l)).collect::<Vec<_>>().join("\n");
        let cfg = parse(&format!("{before}{oidc}")).unwrap();
        let o = cfg.oidc.expect("[oidc]");
        assert_eq!(o.issuer, "https://account.example.com");
        assert!(o.password_login && o.auto_create && o.allowed_groups.is_empty());
        assert_eq!((o.label.as_str(), o.admin_group.as_str(), o.session_hours), ("Kutup Home", "admins", 24));

        // every optional line that is commented out is valid too
        let all: String = example
            .lines()
            .map(|l| match l.strip_prefix("# ") {
                Some(rest) if rest.split_once(" = ").is_some_and(|(k, _)| !k.contains(' ')) || rest.starts_with('[') => rest,
                _ => l,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let cfg = parse(&all).unwrap();
        assert!(cfg.tools.pdf_pages && cfg.tools.searxng_url.is_some() && cfg.oidc.is_some());
        assert_eq!(cfg.upstream.context_windows.get("provider/model"), Some(&32_768));
    }

    #[test]
    fn rejects_bad_values() {
        assert!(
            parse(&OK.replace("https://chat.example.com", "https://chat.example.com/")).is_err()
        );
        assert!(parse(&OK.replace("[\"https://chat.example.com\"]", "[]")).is_err());
    }
}
