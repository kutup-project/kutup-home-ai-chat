//! Client for an OpenAI-compatible upstream (vLLM, llama.cpp, ...): model list and streaming chat.

use std::time::Duration;

use serde_json::{Value, json};

use crate::config::Upstream as UpstreamConfig;

#[derive(Clone)]
pub struct Upstream {
    client: reqwest::Client,
    base: String,
    key: Option<String>,
}

/// One piece of a streamed reply.
#[derive(Debug, PartialEq)]
pub enum Delta {
    Content(String),
    Reasoning(String),
    /// A fragment of a tool call; fragments with the same `index` belong together
    /// (the id and name come first, the JSON arguments arrive in pieces).
    ToolCall {
        index: usize,
        id: Option<String>,
        name: Option<String>,
        arguments: String,
    },
    /// Why the model stopped: "stop", "length", "tool_calls", ...
    Finish(String),
    /// The gateway is holding the request until a slot frees (place in line, if known).
    Queued(Option<usize>),
    /// An error sent inside the stream (e.g. by the gateway after waiting in its queue).
    Error(String),
    Usage {
        prompt: i64,
        completion: i64,
    },
}

/// A complete tool call, assembled from [`Delta::ToolCall`] fragments.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// Collects tool-call fragments.
///
/// Fragments are grouped by the server's index, with two corrections seen with
/// Qwen-on-vLLM style servers: a fragment that brings a *new* id for an index
/// whose call already has a different id starts a new call (servers that reuse
/// index 0 for every call), and fragments without id/name continue the call
/// most recently started at that index.
#[derive(Debug, Default)]
pub struct ToolCallBuilder {
    calls: Vec<ToolCall>,
    /// server index -> position in `calls` of the call currently open there
    slots: Vec<(usize, usize)>,
}

impl ToolCallBuilder {
    pub fn push(
        &mut self,
        index: usize,
        id: Option<String>,
        name: Option<String>,
        arguments: &str,
    ) {
        let id = id.filter(|s| !s.is_empty());
        let name = name.filter(|s| !s.is_empty());
        let open = self
            .slots
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, p)| *p);
        let pos = match open {
            // same index, but a different id: a new call reusing the index
            Some(p)
                if id.as_ref().is_some_and(|new| {
                    !self.calls[p].id.is_empty() && *new != self.calls[p].id
                }) =>
            {
                self.open_new(index)
            }
            Some(p) => p,
            None => self.open_new(index),
        };
        let c = &mut self.calls[pos];
        if let Some(id) = id {
            c.id = id;
        }
        if let Some(n) = name {
            c.name = n;
        }
        c.arguments.push_str(arguments);
    }

    fn open_new(&mut self, index: usize) -> usize {
        self.calls.push(ToolCall::default());
        let pos = self.calls.len() - 1;
        self.slots.retain(|(i, _)| *i != index);
        self.slots.push((index, pos));
        pos
    }

    /// True when fragments arrived but none formed a named call (malformed output).
    pub fn malformed(&self) -> bool {
        !self.calls.is_empty() && self.calls.iter().all(|c| c.name.is_empty())
    }

    /// The finished calls: unnamed ones dropped, duplicate ids dropped, missing ids
    /// filled in, arguments repaired into a JSON object.
    pub fn finish(self) -> Vec<ToolCall> {
        let mut seen = std::collections::HashSet::new();
        self.calls
            .into_iter()
            .enumerate()
            .filter(|(_, c)| !c.name.is_empty())
            .filter_map(|(i, mut c)| {
                if c.id.is_empty() {
                    c.id = format!("call_{i}");
                }
                if !seen.insert(c.id.clone()) {
                    return None; // a replayed call
                }
                c.arguments = repair_arguments(&c.arguments).to_string();
                Some(c)
            })
            .collect()
    }
}

/// Tool arguments as a JSON object, repairing what models commonly get wrong:
/// trailing text, a missing closing quote/brace/bracket, trailing commas.
/// Anything unusable (or not an object) becomes `{}`.
pub fn repair_arguments(raw: &str) -> Value {
    let raw = raw.trim();
    if raw.is_empty() {
        return json!({});
    }
    let as_object = |v: Value| if v.is_object() { v } else { json!({}) };
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        return as_object(v);
    }
    // keep only from the first '{' (models sometimes add a prefix)
    let start = raw.find('{').unwrap_or(0);
    let body = &raw[start..];
    // walk the text, tracking strings and open brackets, and close what is left open
    let (mut stack, mut in_str, mut esc, mut end) = (Vec::new(), false, false, body.len());
    for (i, ch) in body.char_indices() {
        if in_str {
            match ch {
                _ if esc => esc = false,
                '\\' => esc = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' | '[' => stack.push(ch),
            '}' | ']' => {
                stack.pop();
                if stack.is_empty() {
                    end = i + 1; // the object closed: drop anything after it
                    break;
                }
            }
            _ => {}
        }
    }
    let mut fixed = body[..end].trim_end().to_string();
    if in_str {
        fixed.push('"');
    }
    while fixed.ends_with(',') {
        fixed.pop();
    }
    for open in stack.iter().rev() {
        fixed.push(if *open == '{' { '}' } else { ']' });
    }
    let fixed = fixed.replace(",}", "}").replace(",]", "]");
    serde_json::from_str::<Value>(&fixed)
        .map(as_object)
        .unwrap_or_else(|_| json!({}))
}

/// Tool calls written into the reply text instead of the structured field
/// (`<tool_call>{"name":..,"arguments":{..}}</tool_call>` or
/// `<function=name><parameter=key>value</parameter></function>`), outside code
/// blocks. Returns the calls and the text with them removed.
pub fn text_tool_calls(text: &str, known: &[&str]) -> (Vec<ToolCall>, String) {
    let mut calls = Vec::new();
    let mut kept = String::with_capacity(text.len());
    let mut in_fence = false;
    let mut rest = text;
    while !rest.is_empty() {
        // copy line by line so fenced code blocks are skipped
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let line = &rest[..line_end];
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        }
        if !in_fence && let Some(off) = line.find("<tool_call>").or_else(|| line.find("<function="))
        {
            let start = text.len() - rest.len() + off;
            if let Some((call, len)) = parse_text_call(&text[start..], known, calls.len()) {
                kept.push_str(&line[..off]);
                calls.push(call);
                rest = &text[start + len..];
                continue;
            }
        }
        kept.push_str(line);
        rest = &rest[line_end..];
    }
    (calls, kept.trim().to_string())
}

fn parse_text_call(s: &str, known: &[&str], n: usize) -> Option<(ToolCall, usize)> {
    let id = format!("text_call_{n}");
    if let Some(body) = s.strip_prefix("<tool_call>") {
        let close = body.find("</tool_call>")?;
        let v = repair_arguments(&body[..close]);
        let name = v["name"].as_str()?.to_string();
        if !known.contains(&name.as_str()) {
            return None;
        }
        let args = match &v["arguments"] {
            Value::String(s) => repair_arguments(s),
            other if other.is_object() => other.clone(),
            _ => json!({}),
        };
        let len = "<tool_call>".len() + close + "</tool_call>".len();
        return Some((
            ToolCall {
                id,
                name,
                arguments: args.to_string(),
            },
            len,
        ));
    }
    let body = s.strip_prefix("<function=")?;
    let name_end = body.find('>')?;
    let name = body[..name_end].trim().to_string();
    if !known.contains(&name.as_str()) {
        return None;
    }
    let close = body.find("</function>")?;
    let mut args = serde_json::Map::new();
    let mut params = &body[name_end + 1..close];
    while let Some(p) = params.find("<parameter=") {
        let after = &params[p + "<parameter=".len()..];
        let key_end = after.find('>')?;
        let value_end = after.find("</parameter>")?;
        let key = after[..key_end].trim().to_string();
        let value = after[key_end + 1..value_end].trim_matches('\n').to_string();
        args.insert(key, Value::String(value));
        params = &after[value_end + "</parameter>".len()..];
    }
    let len = "<function=".len() + close + "</function>".len();
    Some((
        ToolCall {
            id,
            name,
            arguments: Value::Object(args).to_string(),
        },
        len,
    ))
}

/// Moves `<think>…</think>` that leaks into the answer text over to reasoning,
/// also when a tag is split across stream chunks.
#[derive(Debug, Default)]
pub struct ThinkFilter {
    in_think: bool,
    pending: String,
}

impl ThinkFilter {
    /// Splits a content chunk into (answer text, reasoning text).
    pub fn push(&mut self, chunk: &str) -> (String, String) {
        let mut buf = std::mem::take(&mut self.pending);
        buf.push_str(chunk);
        let (mut out, mut think) = (String::new(), String::new());
        loop {
            let tag = if self.in_think { "</think>" } else { "<think>" };
            if let Some(i) = buf.find(tag) {
                let (before, after) = buf.split_at(i);
                if self.in_think {
                    think.push_str(before)
                } else {
                    out.push_str(before)
                }
                buf = after[tag.len()..].to_string();
                self.in_think = !self.in_think;
                continue;
            }
            // keep a possible partial tag at the end for the next chunk
            let keep = (1..tag.len())
                .rev()
                .find(|n| {
                    buf.len() >= *n
                        && buf.is_char_boundary(buf.len() - n)
                        && tag.starts_with(&buf[buf.len() - n..])
                })
                .unwrap_or(0);
            let (now, later) = buf.split_at(buf.len() - keep);
            if self.in_think {
                think.push_str(now)
            } else {
                out.push_str(now)
            }
            self.pending = later.to_string();
            break;
        }
        (out, think)
    }

    /// Whatever is still held back at the end of the stream.
    pub fn flush(&mut self) -> (String, String) {
        let rest = std::mem::take(&mut self.pending);
        if self.in_think {
            (String::new(), rest)
        } else {
            (rest, String::new())
        }
    }
}

impl Upstream {
    pub fn new(cfg: &UpstreamConfig, key: Option<String>) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            // no total timeout: long answers stream for minutes; only a stalled stream fails
            .read_timeout(Duration::from_secs(cfg.read_timeout_secs))
            .user_agent(concat!("kutup-ai-chat/", env!("CARGO_PKG_VERSION")))
            .build()?;
        Ok(Self {
            client,
            base: cfg.base_url.trim_end_matches('/').to_string(),
            key,
        })
    }

    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.auth(self.client.post(format!("{}{path}", self.base)))
    }

    fn auth(&self, rb: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.key {
            Some(k) => rb.bearer_auth(k),
            None => rb,
        }
    }

    /// Model ids with the context length the server reports (`context_length` /
    /// `max_model_len`), if any.
    pub async fn models(&self) -> Result<Vec<(String, Option<i64>)>, String> {
        let resp = self
            .auth(
                self.client
                    .get(format!("{}/models", self.base))
                    .timeout(Duration::from_secs(15)),
            )
            .send()
            .await
            .map_err(|e| format!("upstream unreachable: {}", short(&e)))?;
        let resp = check_status(resp).await?;
        let body: Value = resp
            .json()
            .await
            .map_err(|_| "upstream sent invalid JSON".to_string())?;
        let mut ids: Vec<(String, Option<i64>)> = body["data"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|m| {
                        let id = m["id"].as_str()?.to_string();
                        let ctx = ["context_length", "max_model_len", "context_window"]
                            .iter()
                            .find_map(|k| m[*k].as_i64());
                        Some((id, ctx))
                    })
                    .collect()
            })
            .unwrap_or_default();
        ids.sort();
        Ok(ids)
    }

    /// Starts a streaming chat completion; the caller reads `bytes_stream()` and feeds a [`SseParser`].
    #[allow(clippy::too_many_arguments)]
    pub async fn stream_chat(
        &self,
        model: &str,
        messages: &[Value],
        user: &str,
        max_tokens: Option<i64>,
        tools: Option<&Value>,
        extra: Option<&Value>,
        session: Option<&str>,
    ) -> Result<reqwest::Response, String> {
        let mut body = json!({
            "model": model,
            "messages": messages,
            "stream": true,
            "stream_options": { "include_usage": true },
            // per-user attribution in the gateway logs
            "user": user,
        });
        if let Some(n) = max_tokens {
            body["max_tokens"] = json!(n);
        }
        if let Some(t) = tools {
            body["tools"] = t.clone();
            body["tool_choice"] = json!("auto");
        }
        if let Some(Value::Object(extra)) = extra {
            for (k, v) in extra {
                body[k] = v.clone();
            }
        }
        let mut req = self.post("/chat/completions").json(&body);
        if let Some(sid) = session {
            // the gateway keeps one slot per session (conversation)
            req = req.header("x-session-id", sid);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| format!("upstream unreachable: {}", short(&e)))?;
        check_status(resp).await
    }

    /// Sends audio to `/audio/transcriptions` (OpenAI-compatible multipart/form-data) and returns text.
    pub async fn transcribe(
        &self,
        model: &str,
        filename: &str,
        content_type: &str,
        audio: Vec<u8>,
    ) -> Result<String, String> {
        let boundary = "----kutup-audio-boundary-7f3a9c";
        let safe_name: String = filename
            .chars()
            .filter(|c| !matches!(c, '"' | '\r' | '\n' | '\\'))
            .take(120)
            .collect();
        let safe_name = if safe_name.is_empty() { "audio.webm" } else { &safe_name };
        let safe_ct: String = content_type
            .chars()
            .filter(|c| !matches!(c, '\r' | '\n'))
            .take(80)
            .collect();
        let safe_ct = if safe_ct.is_empty() { "audio/webm" } else { &safe_ct };

        let mut body = Vec::with_capacity(audio.len() + 512);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{model}\r\n\
                 --{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{safe_name}\"\r\n\
                 Content-Type: {safe_ct}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&audio);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let resp = self
            .post("/audio/transcriptions")
            .header(
                reqwest::header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .timeout(Duration::from_secs(120))
            .body(body)
            .send()
            .await
            .map_err(|e| format!("upstream unreachable: {}", short(&e)))?;
        let resp = check_status(resp).await?;
        let v: Value = resp
            .json()
            .await
            .map_err(|_| "upstream sent invalid JSON".to_string())?;
        Ok(v["text"].as_str().unwrap_or("").trim().to_string())
    }

    /// Sends text to `/audio/speech` and returns `(audio_bytes, content_type)`.
    pub async fn speak(
        &self,
        model: &str,
        text: &str,
        voice: Option<&str>,
        format: &str,
    ) -> Result<(Vec<u8>, String), String> {
        let mut payload = json!({
            "model": model,
            "input": text,
            "response_format": format,
        });
        if let Some(v) = voice.filter(|s| !s.trim().is_empty()) {
            payload["voice"] = json!(v.trim());
        }
        let resp = self
            .post("/audio/speech")
            .timeout(Duration::from_secs(120))
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("upstream unreachable: {}", short(&e)))?;
        let resp = check_status(resp).await?;
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("audio/mpeg")
            .to_string();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("audio stream failed: {}", short(&e)))?;
        Ok((bytes.to_vec(), ct))
    }

    /// Runs vision OCR on a single base64-encoded image using an OCR model (e.g. PaddleOCR-VL-1.8).
    pub async fn ocr_image(&self, model: &str, mime: &str, b64: &str) -> Result<String, String> {
        let body = json!({
            "model": model,
            "temperature": 0.0,
            "max_tokens": 4096,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{b64}") } },
                    { "type": "text", "text": "OCR:" }
                ]
            }]
        });
        let resp = self
            .post("/chat/completions")
            .timeout(Duration::from_secs(120))
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("upstream unreachable: {}", short(&e)))?;
        let resp = check_status(resp).await?;
        let v: Value = resp
            .json()
            .await
            .map_err(|_| "upstream sent invalid JSON".to_string())?;
        Ok(v["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string())
    }

    /// Generates, edits, or 2x tiled-enhances an image via OpenAI-compatible `/images/generations` and returns raw PNG bytes.
    pub async fn generate_image(
        &self,
        model: &str,
        prompt: &str,
        size: Option<&str>,
        steps: Option<u32>,
        source_images_b64: &[String],
        enhance: bool,
    ) -> Result<Vec<u8>, String> {
        use base64::Engine as _;
        let mut payload = json!({
            "model": model,
            "prompt": prompt,
            "n": 1,
            "response_format": "b64_json",
        });
        if let Some(sz) = size.filter(|s| !s.trim().is_empty()) {
            payload["size"] = json!(sz.trim());
        }
        if let Some(s) = steps {
            payload["num_inference_steps"] = json!(s.clamp(1, 50));
        }
        if !source_images_b64.is_empty() {
            payload["images"] = json!(source_images_b64);
        }
        if enhance {
            payload["enhance"] = json!(true);
        }
        let resp = self
            .post("/images/generations")
            .timeout(Duration::from_secs(240))
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("upstream unreachable: {}", short(&e)))?;
        let resp = check_status(resp).await?;
        let v: Value = resp
            .json()
            .await
            .map_err(|_| "upstream sent invalid JSON".to_string())?;
        let b64 = v["data"][0]["b64_json"]
            .as_str()
            .ok_or_else(|| "image response missing data[0].b64_json".to_string())?;
        base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| format!("invalid base64 image: {e}"))
    }
}

async fn check_status(resp: reqwest::Response) -> Result<reqwest::Response, String> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().await.unwrap_or_default();
    // OpenAI-style {"error":{"message":...}} or a plain {"error":"..."}
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| {
            v["error"]["message"]
                .as_str()
                .or_else(|| v["error"].as_str())
                .or_else(|| v["message"].as_str())
                .map(String::from)
        })
        .unwrap_or_else(|| text.chars().take(200).collect());
    Err(format!("upstream HTTP {}: {msg}", status.as_u16()))
}

pub fn short(e: &reqwest::Error) -> &'static str {
    if e.is_timeout() {
        "timeout"
    } else if e.is_connect() {
        "connection failed"
    } else {
        "request failed"
    }
}

/// Incremental parser for an OpenAI streaming response (`data: {...}` lines, `data: [DONE]`).
#[derive(Default)]
pub struct SseParser {
    buf: Vec<u8>,
    pub done: bool,
}

impl SseParser {
    /// Feeds raw bytes (may split lines or UTF-8 sequences anywhere) and returns complete deltas.
    pub fn push(&mut self, chunk: &[u8]) -> Vec<Delta> {
        self.buf.extend_from_slice(chunk);
        let mut out = Vec::new();
        while let Some(pos) = self.buf.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buf.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            // gateway queue notes are SSE comments: ": queued position=2", ": waiting for a free slot"
            if let Some(note) = line.strip_prefix(':') {
                let note = note.trim();
                if let Some(pos) = note.strip_prefix("queued position=") {
                    out.push(Delta::Queued(pos.trim().parse().ok()));
                } else if note.starts_with("waiting") {
                    out.push(Delta::Queued(None));
                }
                continue;
            }
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let data = data.trim();
            if data == "[DONE]" {
                self.done = true;
                continue;
            }
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                if let Some(msg) = v["error"]["message"]
                    .as_str()
                    .or_else(|| v["error"].as_str())
                {
                    out.push(Delta::Error(msg.to_string()));
                    continue;
                }
                out.extend(parse_chunk(&v));
            }
        }
        out
    }
}

fn parse_chunk(v: &Value) -> Vec<Delta> {
    let mut out = Vec::new();
    if let Some(delta) = v["choices"].get(0).map(|c| &c["delta"]) {
        // vLLM/DeepSeek style "reasoning_content", newer servers "reasoning"
        for key in ["reasoning_content", "reasoning"] {
            if let Some(r) = delta[key].as_str().filter(|s| !s.is_empty()) {
                out.push(Delta::Reasoning(r.to_string()));
                break;
            }
        }
        if let Some(c) = delta["content"].as_str().filter(|s| !s.is_empty()) {
            out.push(Delta::Content(c.to_string()));
        }
        for (pos, tc) in delta["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            out.push(Delta::ToolCall {
                index: tc["index"].as_u64().map_or(pos, |i| i as usize),
                id: tc["id"].as_str().map(String::from),
                name: tc["function"]["name"].as_str().map(String::from),
                arguments: tc["function"]["arguments"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }
    if let Some(f) = v["choices"]
        .get(0)
        .and_then(|c| c["finish_reason"].as_str())
    {
        out.push(Delta::Finish(f.to_string()));
    }
    if let (Some(p), Some(c)) = (
        v["usage"]["prompt_tokens"].as_i64(),
        v["usage"]["completion_tokens"].as_i64(),
    ) {
        out.push(Delta::Usage {
            prompt: p,
            completion: c,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_split_stream() {
        let stream = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"hmm\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Merhaba \"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"dünya\"}}]}\n\n",
            ": keep-alive comment\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":5,\"completion_tokens\":3}}\n\n",
            "data: [DONE]\n\n"
        )
        .as_bytes();
        let mut p = SseParser::default();
        let mut got = Vec::new();
        // feed in 7-byte pieces so lines and the multi-byte "ü" get split
        for piece in stream.chunks(7) {
            got.extend(p.push(piece));
        }
        assert_eq!(
            got,
            vec![
                Delta::Reasoning("hmm".into()),
                Delta::Content("Merhaba ".into()),
                Delta::Content("dünya".into()),
                Delta::Usage {
                    prompt: 5,
                    completion: 3
                },
            ]
        );
        assert!(p.done);
    }

    #[test]
    fn assembles_streamed_tool_calls() {
        let stream = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"type\":\"function\",\"function\":{\"name\":\"web_search\",\"arguments\":\"\"}}]}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"query\\\": \\\"Ist\"}}]}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"anbul\\\"}\"}}]}}]}\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n",
        );
        let mut p = SseParser::default();
        let mut b = ToolCallBuilder::default();
        let mut finish = None;
        for d in p.push(stream.as_bytes()) {
            match d {
                Delta::ToolCall {
                    index,
                    id,
                    name,
                    arguments,
                } => b.push(index, id, name, &arguments),
                Delta::Finish(f) => finish = Some(f),
                _ => {}
            }
        }
        let calls = b.finish();
        assert_eq!(finish.as_deref(), Some("tool_calls"));
        assert_eq!(calls.len(), 1);
        assert_eq!(
            (calls[0].id.as_str(), calls[0].name.as_str()),
            ("c1", "web_search")
        );
        assert_eq!(calls[0].arguments, "{\"query\":\"Istanbul\"}");
    }

    #[test]
    fn index_reuse_and_replays() {
        let mut b = ToolCallBuilder::default();
        b.push(
            0,
            Some("a".into()),
            Some("web_search".into()),
            "{\"query\":",
        );
        b.push(0, None, None, "\"x\"}");
        // the server reuses index 0 for a second call with a new id
        b.push(
            0,
            Some("b".into()),
            Some("web_fetch".into()),
            "{\"url\":\"https://e.com\"}",
        );
        // a replay of the first call
        b.push(
            5,
            Some("a".into()),
            Some("web_search".into()),
            "{\"query\":\"x\"}",
        );
        let calls = b.finish();
        assert_eq!(
            calls.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            ["web_search", "web_fetch"]
        );
        assert_eq!(calls[0].arguments, r#"{"query":"x"}"#);
        let mut m = ToolCallBuilder::default();
        m.push(0, None, None, "{\"query\":\"x\"}");
        assert!(m.malformed());
    }

    #[test]
    fn repairs_arguments() {
        assert_eq!(
            repair_arguments(r#"{"query": "istanbul"#),
            json!({"query": "istanbul"})
        );
        assert_eq!(repair_arguments(r#"{"a": [1, 2"#), json!({"a": [1, 2]}));
        assert_eq!(repair_arguments(r#"{"q": "x",}"#), json!({"q": "x"}));
        assert_eq!(
            repair_arguments(r#"Sure: {"q": "x"} hope that helps"#),
            json!({"q": "x"})
        );
        assert_eq!(repair_arguments("[1,2]"), json!({}));
        assert_eq!(repair_arguments(""), json!({}));
        assert_eq!(repair_arguments("not json"), json!({}));
    }

    #[test]
    fn finds_tool_calls_in_text() {
        let known = ["web_search", "web_fetch"];
        let t = "Let me look.\n<tool_call>\n{\"name\": \"web_search\", \"arguments\": {\"query\": \"rust 1.99\"}}\n</tool_call>";
        let (calls, rest) = text_tool_calls(t, &known);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "web_search");
        assert_eq!(calls[0].arguments, r#"{"query":"rust 1.99"}"#);
        assert_eq!(rest, "Let me look.");

        let t = "<function=web_fetch>\n<parameter=url>\nhttps://e.com\n</parameter>\n</function>";
        let (calls, _) = text_tool_calls(t, &known);
        assert_eq!(calls[0].arguments, r#"{"url":"https://e.com"}"#);

        // examples inside code blocks and unknown tools are left alone
        let t = "```\n<tool_call>{\"name\":\"web_search\",\"arguments\":{}}</tool_call>\n```";
        assert!(text_tool_calls(t, &known).0.is_empty());
        let t = "<tool_call>{\"name\":\"rm_rf\",\"arguments\":{}}</tool_call>";
        assert!(text_tool_calls(t, &known).0.is_empty());
    }

    #[test]
    fn think_tags_split_across_chunks() {
        let mut f = ThinkFilter::default();
        let mut out = String::new();
        let mut think = String::new();
        for piece in [
            "Hello <th",
            "ink>plan it",
            " carefully</th",
            "ink> world",
            " <",
        ] {
            let (o, t) = f.push(piece);
            out.push_str(&o);
            think.push_str(&t);
        }
        let (o, t) = f.flush();
        out.push_str(&o);
        think.push_str(&t);
        assert_eq!(out, "Hello  world <");
        assert_eq!(think, "plan it carefully");
    }

    #[test]
    fn gateway_queue_notes_and_errors() {
        let mut p = SseParser::default();
        let got = p.push(b": queued position=2\n\n: waiting for a free slot\n\n: keep-alive\n\ndata: {\"error\":{\"message\":\"timed out waiting for a free slot\",\"type\":\"upstream_error\"}}\n\ndata: [DONE]\n\n");
        assert_eq!(
            got,
            vec![
                Delta::Queued(Some(2)),
                Delta::Queued(None),
                Delta::Error("timed out waiting for a free slot".into()),
            ]
        );
        assert!(p.done);
    }

    #[test]
    fn ignores_empty_and_garbage() {
        let mut p = SseParser::default();
        assert!(
            p.push(b"data: {\"choices\":[{\"delta\":{\"content\":\"\"}}]}\n")
                .is_empty()
        );
        assert!(p.push(b"data: not json\n").is_empty());
        assert!(p.push(b"event: x\n").is_empty());
        assert!(!p.done);
    }
}
