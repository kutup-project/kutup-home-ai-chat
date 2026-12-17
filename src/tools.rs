//! Tools the model can call during a reply: `web_search` (SearXNG), `web_fetch`
//! (read one public web page as text) and `pdf_pages` (PDF pages as images).
//!
//! With `crawl_url` set, `web_fetch` and `pdf_pages` go through kutup-crawl, which renders
//! pages that need JavaScript, reads PDFs and applies the same public-address rules.
//! Without it, `web_fetch` downloads pages itself:
//!
//! `web_fetch` only talks to public addresses: every hostname is resolved here,
//! every address checked (no loopback, private, link-local, CGNAT,
//! multicast, ...), the connection is pinned to the checked address, and
//! redirects are followed by hand so each hop is checked again.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt as _;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::Tools as ToolsConfig;

const MAX_REDIRECTS: usize = 5;
const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (compatible; kutup-ai-chat/",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// What the UI shows for one tool call (also stored with the reply).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolStep {
    pub id: String,
    pub name: String,
    /// The main argument: the search query or the URL.
    pub input: String,
    pub ok: bool,
    /// Short result line, e.g. "8 results" or "Read 12,034 characters".
    pub summary: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub title: String,
    pub url: String,
}

/// The result of running a tool: text for the model, a step for the UI, and images (data URLs)
/// the model should see after the tool results.
pub struct Outcome {
    pub for_model: String,
    pub step: ToolStep,
    pub images: Vec<String>,
}

/// Names of all tools, for recognising calls written into the reply text.
pub const NAMES: [&str; 11] = [
    "web_search",
    "web_fetch",
    "pdf_pages",
    "list_files",
    "read_file",
    "search_files",
    "write_file",
    "edit_file",
    "run_code",
    "convert_document",
    "generate_image",
];

#[derive(Clone)]
pub struct Tools {
    cfg: ToolsConfig,
    search: reqwest::Client,
    crawl: reqwest::Client,
    crawl_key: Option<String>,
}

impl Tools {
    pub fn new(cfg: &ToolsConfig, crawl_key: Option<String>) -> anyhow::Result<Self> {
        let search = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(USER_AGENT)
            .build()?;
        // kutup-crawl may start a browser or render PDF pages: allow more time than a download
        let crawl = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.fetch_timeout_secs * 4))
            .user_agent(USER_AGENT)
            .build()?;
        Ok(Self {
            cfg: cfg.clone(),
            search,
            crawl,
            crawl_key,
        })
    }

    pub fn enabled(&self) -> bool {
        self.cfg.searxng_url.is_some() || self.cfg.web_fetch || self.pdf_enabled()
    }

    /// Whether `pdf_pages` is offered.
    pub fn pdf_enabled(&self) -> bool {
        self.cfg.pdf_pages && self.cfg.crawl_url.is_some()
    }

    pub fn max_rounds(&self) -> usize {
        self.cfg.max_rounds
    }

    /// OpenAI-style tool definitions for the upstream request.
    pub fn definitions(&self) -> Value {
        let mut defs = Vec::new();
        if self.cfg.searxng_url.is_some() {
            defs.push(json!({
                "type": "function",
                "function": {
                    "name": "web_search",
                    "description": "Search the web. Returns titles, URLs and short snippets. Use for current events, \
                                    facts you are unsure about, documentation, prices, news. Then use web_fetch on \
                                    the most relevant URLs to read them.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "query": { "type": "string", "description": "Search terms" },
                            "language": { "type": "string", "description": "Optional result language, e.g. en or tr" }
                        },
                        "required": ["query"]
                    }
                }
            }));
        }
        if self.cfg.web_fetch {
            defs.push(json!({
                "type": "function",
                "function": {
                    "name": "web_fetch",
                    "description": "Read one public web page or PDF (http/https) and return its main text. Use for \
                                    URLs from web_search results or URLs the user gives.",
                    "parameters": {
                        "type": "object",
                        "properties": { "url": { "type": "string", "description": "Full URL" } },
                        "required": ["url"]
                    }
                }
            }));
        }
        if self.pdf_enabled() {
            defs.push(json!({
                "type": "function",
                "function": {
                    "name": "pdf_pages",
                    "description": "Look at pages of a PDF as images (at most 4 per call). Use when a PDF has no \
                                    text layer (scanned) or when a figure, chart, table or the layout matters. \
                                    The images are shown to you after the tool results.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "url": { "type": "string", "description": "Full URL of the PDF" },
                            "pages": { "type": "string", "description": "Pages, e.g. \"3\" or \"1-2,5\"" }
                        },
                        "required": ["url", "pages"]
                    }
                }
            }));
        }
        Value::Array(defs)
    }

    /// Runs one tool call. Failures come back as text for the model (it can retry or answer anyway).
    pub async fn run(&self, id: &str, name: &str, arguments: &str) -> Outcome {
        let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
        let arg = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        match name {
            "web_search" if self.cfg.searxng_url.is_some() => {
                let query = arg("query");
                let lang = arg("language");
                self.web_search(id, &query, &lang).await
            }
            "web_fetch" if self.cfg.web_fetch => {
                let url = arg("url");
                if self.cfg.crawl_url.is_some() {
                    self.crawl_fetch(id, &url).await
                } else {
                    self.web_fetch(id, &url).await
                }
            }
            "pdf_pages" if self.pdf_enabled() => {
                let url = arg("url");
                // "3" or 3
                let pages = match &args["pages"] {
                    Value::Number(n) => n.to_string(),
                    v => v.as_str().unwrap_or("").trim().to_string(),
                };
                self.pdf_pages(id, &url, &pages).await
            }
            other => failed(id, other, arguments, format!("unknown tool {other:?}")),
        }
    }

    async fn web_search(&self, id: &str, query: &str, lang: &str) -> Outcome {
        if query.is_empty() {
            return failed(id, "web_search", query, "empty query".into());
        }
        let base = self
            .cfg
            .searxng_url
            .as_deref()
            .unwrap_or_default()
            .trim_end_matches('/');
        let mut req = self
            .search
            .get(format!("{base}/search"))
            .query(&[("q", query), ("format", "json")]);
        if !lang.is_empty() {
            req = req.query(&[("language", lang)]);
        }
        let resp = match req.send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                return failed(
                    id,
                    "web_search",
                    query,
                    format!("search service HTTP {}", r.status().as_u16()),
                );
            }
            Err(_) => return failed(id, "web_search", query, "search service unreachable".into()),
        };
        let body: Value = match resp.json().await {
            Ok(v) => v,
            Err(_) => {
                return failed(
                    id,
                    "web_search",
                    query,
                    "search service sent invalid JSON".into(),
                );
            }
        };
        let results: Vec<(String, String, String)> = body["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let url = r["url"].as_str()?.to_string();
                let title = r["title"].as_str().unwrap_or(&url).trim().to_string();
                let snippet = r["content"].as_str().unwrap_or("").trim().to_string();
                Some((title, url, snippet))
            })
            .take(self.cfg.search_results)
            .collect();

        let mut text = format!("Search results for {query:?}:\n");
        for (i, (title, url, snippet)) in results.iter().enumerate() {
            text.push_str(&format!(
                "\n[{}] {title}\n{url}\n{}\n",
                i + 1,
                clip(snippet, 400)
            ));
        }
        if results.is_empty() {
            text.push_str("\nNo results.");
        }
        Outcome {
            images: Vec::new(),
            for_model: text,
            step: ToolStep {
                id: id.into(),
                name: "web_search".into(),
                input: query.into(),
                ok: true,
                summary: format!("{} results", results.len()),
                sources: results
                    .into_iter()
                    .map(|(title, url, _)| Source { title, url })
                    .collect(),
            },
        }
    }

    async fn web_fetch(&self, id: &str, url: &str) -> Outcome {
        match self.fetch(url).await {
            Ok(page) => {
                let chars = page.text.chars().count();
                let text = clip(&page.text, self.cfg.fetch_chars);
                let mut for_model = format!("Content of {}", page.final_url);
                if let Some(t) = &page.title {
                    for_model.push_str(&format!(" (title: {t})"));
                }
                for_model.push_str(":\n\n");
                for_model.push_str(&text);
                if chars > self.cfg.fetch_chars {
                    for_model.push_str(&format!("\n\n[truncated: {chars} characters in total]"));
                }
                Outcome {
                    images: Vec::new(),
                    for_model,
                    step: ToolStep {
                        id: id.into(),
                        name: "web_fetch".into(),
                        input: url.into(),
                        ok: true,
                        summary: format!("{chars} characters"),
                        sources: vec![Source {
                            title: page.title.unwrap_or_else(|| page.final_url.clone()),
                            url: page.final_url,
                        }],
                    },
                }
            }
            Err(e) => failed(id, "web_fetch", url, e),
        }
    }

    /// POSTs to kutup-crawl and returns its `data`, or the error it reported.
    async fn crawl_call(&self, path: &str, body: Value) -> Result<Value, String> {
        let base = self
            .cfg
            .crawl_url
            .as_deref()
            .unwrap_or_default()
            .trim_end_matches('/');
        let mut req = self.crawl.post(format!("{base}{path}")).json(&body);
        if let Some(k) = &self.crawl_key {
            req = req.bearer_auth(k);
        }
        let resp = req.send().await.map_err(|e| {
            if e.is_timeout() {
                "timed out".to_string()
            } else {
                "reader service unreachable".to_string()
            }
        })?;
        let status = resp.status();
        let v: Value = resp
            .json()
            .await
            .map_err(|_| format!("reader service HTTP {}", status.as_u16()))?;
        if v["success"].as_bool() == Some(true) {
            Ok(v["data"].clone())
        } else {
            Err(v["error"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("reader service HTTP {}", status.as_u16())))
        }
    }

    /// `web_fetch` through kutup-crawl.
    async fn crawl_fetch(&self, id: &str, url: &str) -> Outcome {
        let body = json!({ "url": url, "formats": ["markdown"], "onlyMainContent": true });
        let data = match self.crawl_call("/v2/scrape", body).await {
            Ok(d) => d,
            Err(e) => return failed(id, "web_fetch", url, e),
        };
        let meta = &data["metadata"];
        let final_url = meta["url"].as_str().unwrap_or(url).to_string();
        let title = meta["title"].as_str().map(String::from);
        let text = data["markdown"].as_str().unwrap_or_default();
        let chars = text.chars().count();
        let pdf_pages = meta["contentType"]
            .as_str()
            .is_some_and(|c| c.contains("pdf"))
            .then(|| meta["numPages"].as_u64().unwrap_or(0));

        let mut for_model = format!("Content of {final_url}");
        if let Some(t) = &title {
            for_model.push_str(&format!(" (title: {t})"));
        }
        if let Some(n) = pdf_pages {
            for_model.push_str(&format!(" [PDF, {n} pages]"));
        }
        for_model.push_str(":\n\n");
        for_model.push_str(&clip(text, self.cfg.fetch_chars));
        if chars > self.cfg.fetch_chars {
            for_model.push_str(&format!("\n\n[truncated: {chars} characters in total]"));
        }
        if pdf_pages.is_some() && self.pdf_enabled() {
            for_model.push_str("\n\n[pdf_pages can show pages of this PDF as images]");
        }
        Outcome {
            images: Vec::new(),
            for_model,
            step: ToolStep {
                id: id.into(),
                name: "web_fetch".into(),
                input: url.into(),
                ok: true,
                summary: format!("{chars} characters"),
                sources: vec![Source {
                    title: title.unwrap_or_else(|| final_url.clone()),
                    url: final_url,
                }],
            },
        }
    }

    /// `pdf_pages`: pages rendered by kutup-crawl, handed to the model as images.
    async fn pdf_pages(&self, id: &str, url: &str, pages: &str) -> Outcome {
        let input = if pages.is_empty() {
            url.to_string()
        } else {
            format!("{url} (pages {pages})")
        };
        if pages.is_empty() {
            return failed(id, "pdf_pages", &input, "no pages given".into());
        }
        let data = match self
            .crawl_call("/v2/pdf/pages", json!({ "url": url, "pages": pages }))
            .await
        {
            Ok(d) => d,
            Err(e) => return failed(id, "pdf_pages", &input, e),
        };
        let total = data["numPages"].as_u64().unwrap_or(0);
        let mut shown = Vec::new();
        let mut images = Vec::new();
        for p in data["pages"].as_array().into_iter().flatten() {
            if let (Some(n), Some(img)) = (p["page"].as_u64(), p["image"].as_str()) {
                shown.push(n.to_string());
                images.push(img.to_string());
            }
        }
        if images.is_empty() {
            return failed(id, "pdf_pages", &input, "no pages could be rendered".into());
        }
        Outcome {
            for_model: format!(
                "Rendered page(s) {} of {url} ({total} pages in total). The images follow after the tool results.",
                shown.join(", ")
            ),
            step: ToolStep {
                id: id.into(),
                name: "pdf_pages".into(),
                input,
                ok: true,
                summary: format!("{} pages", images.len()),
                sources: vec![Source {
                    title: url.into(),
                    url: url.into(),
                }],
            },
            images,
        }
    }

    /// Downloads a public page, following redirects by hand (each hop re-checked).
    async fn fetch(&self, start: &str) -> Result<Page, String> {
        let mut url = Url::parse(start).map_err(|_| "not a valid URL".to_string())?;
        for _ in 0..=MAX_REDIRECTS {
            let resp = self.fetch_once(&url).await?;
            if resp.status().is_redirection() {
                let loc = resp
                    .headers()
                    .get(reqwest::header::LOCATION)
                    .and_then(|v| v.to_str().ok())
                    .ok_or("redirect without a location")?;
                url = url
                    .join(loc)
                    .map_err(|_| "invalid redirect location".to_string())?;
                continue;
            }
            if !resp.status().is_success() {
                return Err(format!("HTTP {}", resp.status().as_u16()));
            }
            let ctype = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_ascii_lowercase();
            let kind = if ctype.contains("html") || ctype.is_empty() {
                Kind::Html
            } else if ctype.starts_with("text/") || ctype.contains("json") || ctype.contains("xml")
            {
                Kind::Text
            } else {
                return Err(format!(
                    "unsupported content type {ctype:?} (pages and plain text only)"
                ));
            };
            let bytes = read_limited(resp, self.cfg.fetch_max_bytes).await?;
            let raw = String::from_utf8_lossy(&bytes);
            return Ok(match kind {
                Kind::Html => Page {
                    title: html_title(&raw),
                    text: html_to_text(&bytes),
                    final_url: url.to_string(),
                },
                Kind::Text => Page {
                    title: None,
                    text: raw.into_owned(),
                    final_url: url.to_string(),
                },
            });
        }
        Err("too many redirects".into())
    }

    async fn fetch_once(&self, url: &Url) -> Result<reqwest::Response, String> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err("only http and https URLs can be read".into());
        }
        let host = url
            .host_str()
            .ok_or("URL has no host")?
            .trim_matches(['[', ']'])
            .to_string();
        let port = url.port_or_known_default().ok_or("URL has no port")?;
        let addrs: Vec<SocketAddr> = match host.parse::<IpAddr>() {
            Ok(ip) => vec![SocketAddr::new(ip, port)],
            Err(_) => tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| format!("could not resolve {host}"))?
                .collect(),
        };
        // every address must be public, so a name cannot mix in an internal one
        if addrs.is_empty() || addrs.iter().any(|a| !is_public(a.ip())) {
            return Err(format!("{host} is not a public address"));
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(self.cfg.fetch_timeout_secs))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(USER_AGENT)
            // connect only to the addresses checked above (no second DNS lookup)
            .resolve_to_addrs(&host, &addrs)
            .no_proxy()
            .build()
            .map_err(|_| "could not build the request".to_string())?;
        client
            .get(url.clone())
            .header(
                reqwest::header::ACCEPT,
                "text/html,application/xhtml+xml,text/plain;q=0.9,*/*;q=0.5",
            )
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    "timed out".to_string()
                } else {
                    "could not connect".to_string()
                }
            })
    }
}

enum Kind {
    Html,
    Text,
}

struct Page {
    title: Option<String>,
    text: String,
    final_url: String,
}

/// A call answered without running it (e.g. a repeated call in a loop).
pub fn skipped(id: &str, name: &str, input: &str, reason: &str) -> Outcome {
    failed(id, name, input, reason.to_string())
}

fn failed(id: &str, name: &str, input: &str, error: String) -> Outcome {
    Outcome {
        images: Vec::new(),
        for_model: format!("{name} failed: {error}"),
        step: ToolStep {
            id: id.into(),
            name: name.into(),
            input: input.into(),
            ok: false,
            summary: error,
            sources: Vec::new(),
        },
    }
}

async fn read_limited(resp: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|n| n as usize > max) {
        return Err(format!("page is larger than {} MB", max / 1_000_000));
    }
    let mut out = Vec::new();
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|_| "download interrupted".to_string())?;
        if out.len() + chunk.len() > max {
            return Err(format!("page is larger than {} MB", max / 1_000_000));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Readable text of an HTML page (scripts, styles and markup dropped; links kept as footnotes).
fn html_to_text(html: &[u8]) -> String {
    let text = html2text::from_read(html, 100).unwrap_or_default();
    // collapse runs of blank lines left by layout markup
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.trim().to_string()
}

fn html_title(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let start = lower.find("<title")?;
    let open_end = start + lower[start..].find('>')? + 1;
    let close = open_end + lower[open_end..].find("</title")?;
    let t = html[open_end..close]
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!t.is_empty()).then(|| clip(&t, 200))
}

fn clip(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(max_chars).collect();
        t.push('…');
        t
    }
}

/// True only for globally routable unicast addresses.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public_v4(v4);
            }
            let seg = v6.segments();
            !(v6.is_unspecified()
                || v6.is_loopback()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (seg[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (seg[0] == 0x2001 && seg[1] == 0x0db8) // documentation
                || (seg[0] == 0x0064 && seg[1] == 0xff9b) // NAT64 (may map to internal IPv4)
                || v6 == Ipv6Addr::UNSPECIFIED)
        }
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // CGNAT 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking 198.18/15
        || o[0] >= 240) // reserved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_address_rules() {
        for bad in [
            "127.0.0.1",
            "10.0.0.16",
            "192.168.1.1",
            "172.20.0.1",
            "100.100.100.100",
            "169.254.1.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "fd12:3456:789a::1",
            "fe80::1",
            "::ffff:10.0.0.1",
            "64:ff9b::a00:1",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad} must be refused");
        }
        for good in ["1.1.1.1", "140.82.112.3", "2606:4700:4700::1111"] {
            assert!(is_public(good.parse().unwrap()), "{good} must be allowed");
        }
    }

    #[test]
    fn html_helpers() {
        let html = b"<html><head><title> Hello\n World </title><style>p{}</style><script>x()</script></head>\
                     <body><nav>menu</nav><p>First para.</p><p>Second <a href='https://a.example/'>link</a>.</p></body></html>";
        assert_eq!(
            html_title(&String::from_utf8_lossy(html)).as_deref(),
            Some("Hello World")
        );
        let text = html_to_text(html);
        assert!(text.contains("First para."));
        assert!(!text.contains("x()") && !text.contains("p{}"));
    }

    #[tokio::test]
    async fn fetch_refuses_internal_targets() {
        let tools = Tools::new(
            &ToolsConfig {
                web_fetch: true,
                ..ToolsConfig::default()
            },
            None,
        )
        .unwrap();
        for url in [
            "http://127.0.0.1:8090/",
            "http://10.0.0.16/",
            "http://[::1]/",
            "file:///etc/passwd",
            "http://localhost/",
        ] {
            let out = tools
                .run("t", "web_fetch", &json!({ "url": url }).to_string())
                .await;
            assert!(!out.step.ok, "{url} must fail");
        }
    }

    /// A stand-in kutup-crawl answering scrape and pdf/pages like the real one.
    async fn fake_reader() -> String {
        use axum::{Json, Router, routing::post};
        let app = Router::new()
            .route(
                "/v2/scrape",
                post(|Json(b): Json<Value>| async move {
                    if b["url"] == "https://blocked.example/" {
                        return Json(json!({ "success": false, "error": "not a public address" }));
                    }
                    Json(json!({ "success": true, "data": {
                        "markdown": "<!-- page 1 -->\n\nHello PDF",
                        "metadata": { "url": "https://a.example/doc.pdf", "contentType": "application/pdf",
                                      "numPages": 7, "title": "Doc" }
                    }}))
                }),
            )
            .route(
                "/v2/pdf/pages",
                post(|Json(b): Json<Value>| async move {
                    assert_eq!(b["pages"], "2-3");
                    Json(json!({ "success": true, "data": { "numPages": 7, "pages": [
                        { "page": 2, "image": "data:image/jpeg;base64,AA==" },
                        { "page": 3, "image": "data:image/jpeg;base64,AQ==" }
                    ]}}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn reader_fetch_and_pdf_pages() {
        let tools = Tools::new(
            &ToolsConfig {
                web_fetch: true,
                crawl_url: Some(fake_reader().await),
                pdf_pages: true,
                ..ToolsConfig::default()
            },
            Some("k".into()),
        )
        .unwrap();
        assert!(tools.pdf_enabled());
        let names: Vec<String> = tools
            .definitions()
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["function"]["name"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(names, vec!["web_fetch", "pdf_pages"]);

        let out = tools
            .run("1", "web_fetch", r#"{"url":"https://a.example/doc.pdf"}"#)
            .await;
        assert!(out.step.ok);
        assert!(
            out.for_model.contains("[PDF, 7 pages]"),
            "{}",
            out.for_model
        );
        assert!(out.for_model.contains("Hello PDF"));
        assert!(out.for_model.contains("pdf_pages can show pages"));
        assert!(out.images.is_empty());

        let out = tools
            .run("2", "web_fetch", r#"{"url":"https://blocked.example/"}"#)
            .await;
        assert!(!out.step.ok);
        assert!(out.for_model.contains("not a public address"));

        let out = tools
            .run(
                "3",
                "pdf_pages",
                r#"{"url":"https://a.example/doc.pdf","pages":"2-3"}"#,
            )
            .await;
        assert!(out.step.ok, "{}", out.for_model);
        assert_eq!(out.images.len(), 2);
        assert!(out.for_model.contains("page(s) 2, 3"), "{}", out.for_model);
        assert_eq!(out.step.summary, "2 pages");

        let out = tools
            .run("4", "pdf_pages", r#"{"url":"https://a.example/doc.pdf"}"#)
            .await;
        assert!(!out.step.ok, "pages are required");
    }
}
