//! Phase 3: Isolated code runner client (`kutup-sandbox`).
//!
//! Sends chat/project workspace files to an authenticated `kutup-sandbox` HTTP service
//! running inside a dedicated KVM VM with gVisor (`runsc`) and `--network=none`,
//! saves any new or modified output files back as new conversation file versions,
//! and passes generated PNG/JPEG/WebP charts back to vision models via `Outcome.images`.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row;

use crate::config::Tools as ToolsConfig;
use crate::files::{FileService, is_image_mime};
use crate::tools::{Outcome, ToolStep};

const MAX_INPUT_TOTAL_BYTES: usize = 30 * 1024 * 1024;
const MAX_INLINE_RESULT_IMAGES: usize = 4;

#[derive(Clone)]
pub struct SandboxClient {
    url: String,
    key: Option<String>,
    default_timeout_secs: u64,
    http: reqwest::Client,
}

#[derive(Serialize)]
struct RunRequest {
    language: String,
    code: String,
    timeout_secs: u64,
    files: Vec<RunFile>,
}

#[derive(Serialize, Deserialize)]
struct RunFile {
    name: String,
    content_b64: String,
}

#[derive(Deserialize)]
struct RunResponse {
    ok: bool,
    exit_code: i32,
    timed_out: bool,
    duration_ms: u64,
    stdout: String,
    stderr: String,
    #[serde(default)]
    files: Vec<RunFile>,
}

impl SandboxClient {
    pub fn from_config(
        cfg: &ToolsConfig,
        key: Option<String>,
    ) -> anyhow::Result<Option<Arc<Self>>> {
        let Some(url) = cfg
            .sandbox_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Ok(None);
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(cfg.sandbox_timeout_secs.max(30) + 30))
            .build()?;
        Ok(Some(Arc::new(Self {
            url: url.trim_end_matches('/').to_string(),
            key,
            default_timeout_secs: cfg.sandbox_timeout_secs.clamp(5, 90),
            http,
        })))
    }

    pub fn tool_definitions() -> Vec<Value> {
        vec![
            json!({
                "type": "function",
                "function": {
                    "name": "run_code",
                    "description": "Execute Python or bash inside an isolated, offline sandbox pre-installed with typst, pandoc, numpy, pandas, scipy, matplotlib, pillow, openpyxl, python-docx, python-pptx, pypdf, pymupdf, reportlab, ffmpeg, and imagemagick. Use to create new documents from scratch (.docx, .xlsx, .pptx, .pdf via typst/reportlab, charts/images), edit binary files, or run data analysis. Chat and project files are placed in /work; any new or modified files written to /work are automatically saved back to the chat as downloadable artifacts.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "language": {
                                "type": "string",
                                "enum": ["python", "bash"],
                                "description": "Execution language (default: python)"
                            },
                            "code": {
                                "type": "string",
                                "description": "Python or bash script to execute in /work"
                            },
                            "input_files": {
                                "type": "array",
                                "items": { "type": "string" },
                                "description": "Optional list of file names to copy into /work (defaults to all chat & project files)"
                            },
                            "timeout_secs": {
                                "type": "integer",
                                "description": "Optional timeout in seconds (1-90, default 30)"
                            }
                        },
                        "required": ["code"]
                    }
                }
            }),
            json!({
                "type": "function",
                "function": {
                    "name": "convert_document",
                    "description": "Convert an Office or document file (.docx, .doc, .xlsx, .xls, .pptx, .ppt, .odt, .ods, .odp, .rtf, .html) to PDF (or docx/xlsx/pptx/odt/txt) using the shared offline LibreOffice renderer. Saves the converted file back to the chat as a downloadable artifact.",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string", "description": "Exact file name in this chat or project" },
                            "to": {
                                "type": "string",
                                "enum": ["pdf", "docx", "xlsx", "pptx", "odt", "txt"],
                                "description": "Target format (default: pdf)"
                            }
                        },
                        "required": ["name"]
                    }
                }
            }),
        ]
    }

    pub async fn convert_document(
        &self,
        files: &FileService,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
        args: &Value,
    ) -> (Outcome, bool) {
        let Some(fname) = args["name"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return (
                err_outcome_named(call_id, "convert_document", "", "missing required parameter 'name'"),
                false,
            );
        };
        let to = args["to"]
            .as_str()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "pdf" | "docx" | "xlsx" | "pptx" | "odt" | "txt"))
            .unwrap_or_else(|| "pdf".to_string());

        let mut filter = HashSet::new();
        filter.insert(fname.to_string());
        let found = self
            .gather_workspace_files(files, user_id, conv_id, project_id, Some(&filter))
            .await;
        let Some(src) = found.into_iter().next() else {
            return (
                err_outcome_named(call_id, "convert_document", fname, &format!("file '{fname}' not found")),
                false,
            );
        };

        let mut req = self
            .http
            .post(format!("{}/convert", self.url))
            .json(&json!({
                "name": src.name,
                "content_b64": src.content_b64,
                "to": to,
            }));
        if let Some(ref k) = self.key {
            req = req.bearer_auth(k);
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                return (
                    err_outcome_named(call_id, "convert_document", fname, &format!("converter unreachable: {e}")),
                    false,
                );
            }
        };
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return (
                err_outcome_named(
                    call_id,
                    "convert_document",
                    fname,
                    &format!("converter HTTP {status}: {}", text.chars().take(200).collect::<String>()),
                ),
                false,
            );
        }
        let res: RunResponse = match resp.json().await {
            Ok(r) => r,
            Err(e) => {
                return (
                    err_outcome_named(call_id, "convert_document", fname, &format!("invalid converter response: {e}")),
                    false,
                );
            }
        };
        if !res.ok || res.files.is_empty() {
            let msg = if !res.stderr.trim().is_empty() {
                res.stderr.trim().chars().take(300).collect::<String>()
            } else {
                format!("conversion failed (exit {})", res.exit_code)
            };
            return (err_outcome_named(call_id, "convert_document", fname, &msg), false);
        }

        let b64 = base64::engine::general_purpose::STANDARD;
        let mut saved_notes = Vec::new();
        for out_f in res.files {
            let Ok(bytes) = b64.decode(&out_f.content_b64) else {
                continue;
            };
            if let Ok(summary) = files
                .save_version(user_id, conv_id, &out_f.name, &bytes, None, "sandbox")
                .await
            {
                saved_notes.push(format!(
                    "- {} (v{}, {}, {} bytes)",
                    summary.name, summary.version, summary.mime_type, summary.size_bytes
                ));
            }
        }
        let changed = !saved_notes.is_empty();
        (
            Outcome {
                for_model: format!(
                    "Converted '{}' to {} ({} ms). Saved:\n{}",
                    fname,
                    to,
                    res.duration_ms,
                    saved_notes.join("\n")
                ),
                step: ToolStep {
                    id: call_id.to_string(),
                    name: "convert_document".into(),
                    input: format!("{fname} → {to}"),
                    ok: changed,
                    summary: format!("→ {to} ({} ms)", res.duration_ms),
                    sources: Vec::new(),
                },
                images: Vec::new(),
            },
            changed,
        )
    }

    pub async fn run_code(
        &self,
        files: &FileService,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        call_id: &str,
        args: &Value,
    ) -> (Outcome, bool) {
        let language = args["language"]
            .as_str()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| s == "python" || s == "bash")
            .unwrap_or_else(|| "python".to_string());
        let Some(code) = args["code"].as_str().filter(|s| !s.trim().is_empty()) else {
            return (
                err_outcome(call_id, &language, "missing required parameter 'code'"),
                false,
            );
        };
        let timeout_secs = args["timeout_secs"]
            .as_u64()
            .unwrap_or(self.default_timeout_secs)
            .clamp(1, 90);
        let filter: Option<HashSet<String>> = args["input_files"].as_array().map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        });

        let workspace_files = self
            .gather_workspace_files(files, user_id, conv_id, project_id, filter.as_ref())
            .await;

        let req_body = RunRequest {
            language: language.clone(),
            code: code.to_string(),
            timeout_secs,
            files: workspace_files,
        };
        let mut req = self.http.post(format!("{}/run", self.url)).json(&req_body);
        if let Some(ref k) = self.key {
            req = req.bearer_auth(k);
        }

        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                return (
                    err_outcome(call_id, &language, &format!("sandbox unreachable: {e}")),
                    false,
                );
            }
        };
        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return (
                err_outcome(
                    call_id,
                    &language,
                    &format!("sandbox HTTP {status}: {}", text.chars().take(200).collect::<String>()),
                ),
                false,
            );
        }
        let res: RunResponse = match resp.json().await {
            Ok(r) => r,
            Err(e) => {
                return (
                    err_outcome(call_id, &language, &format!("invalid sandbox response: {e}")),
                    false,
                );
            }
        };

        let mut saved_notes: Vec<String> = Vec::new();
        let mut images: Vec<String> = Vec::new();
        let b64 = base64::engine::general_purpose::STANDARD;

        for out_f in res.files {
            let Ok(bytes) = b64.decode(&out_f.content_b64) else {
                continue;
            };
            match files
                .save_version(user_id, conv_id, &out_f.name, &bytes, None, "sandbox")
                .await
            {
                Ok(summary) => {
                    saved_notes.push(format!(
                        "- {} (v{}, {}, {} bytes)",
                        summary.name, summary.version, summary.mime_type, summary.size_bytes
                    ));
                    if is_image_mime(&summary.mime_type)
                        && images.len() < MAX_INLINE_RESULT_IMAGES
                        && bytes.len() <= 5 * 1024 * 1024
                    {
                        images.push(format!("data:{};base64,{}", summary.mime_type, out_f.content_b64));
                    }
                }
                Err(e) => {
                    saved_notes.push(format!("- {} (failed to save: {e:?})", out_f.name));
                }
            }
        }

        let mut parts = Vec::new();
        if res.timed_out {
            parts.push(format!("Execution timed out after {timeout_secs}s."));
        } else {
            parts.push(format!(
                "Exit code: {} ({} ms)",
                res.exit_code, res.duration_ms
            ));
        }
        if !res.stdout.trim().is_empty() {
            parts.push(format!("STDOUT:\n{}", res.stdout.trim_end()));
        }
        if !res.stderr.trim().is_empty() {
            parts.push(format!("STDERR:\n{}", res.stderr.trim_end()));
        }
        if !saved_notes.is_empty() {
            parts.push(format!(
                "Saved output files (available to the user in the chat):\n{}",
                saved_notes.join("\n")
            ));
        }

        let changed = !saved_notes.is_empty();
        let summary = if res.timed_out {
            format!("timed out ({timeout_secs}s)")
        } else if changed {
            format!(
                "exit {} · {} file(s) saved ({} ms)",
                res.exit_code,
                saved_notes.len(),
                res.duration_ms
            )
        } else {
            format!("exit {} ({} ms)", res.exit_code, res.duration_ms)
        };

        (
            Outcome {
                for_model: parts.join("\n\n"),
                step: ToolStep {
                    id: call_id.to_string(),
                    name: "run_code".into(),
                    input: language,
                    ok: res.ok,
                    summary,
                    sources: Vec::new(),
                },
                images,
            },
            changed,
        )
    }

    async fn gather_workspace_files(
        &self,
        files: &FileService,
        user_id: i64,
        conv_id: i64,
        project_id: Option<i64>,
        filter: Option<&HashSet<String>>,
    ) -> Vec<RunFile> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut total_bytes = 0usize;
        let b64 = base64::engine::general_purpose::STANDARD;

        // Chat files take precedence over project files of the same name.
        if let Ok(rows) = sqlx::query(
            "SELECT f.name, v.storage_relpath, v.size_bytes
             FROM files f
             JOIN file_versions v ON v.file_id = f.id AND v.version = f.current_version
             WHERE f.user_id = ? AND f.conversation_id = ?
             ORDER BY f.updated_at DESC",
        )
        .bind(user_id)
        .bind(conv_id)
        .fetch_all(files.pool())
        .await
        {
            for r in rows {
                let name: String = r.get("name");
                let size = r.get::<i64, _>("size_bytes").max(0) as usize;
                if let Some(f) = filter
                    && !f.contains(&name)
                {
                    continue;
                }
                if total_bytes + size > MAX_INPUT_TOTAL_BYTES {
                    continue;
                }
                let rel: String = r.get("storage_relpath");
                if let Ok(bytes) = files.get_blob(&rel) {
                    total_bytes += bytes.len();
                    seen.insert(name.clone());
                    out.push(RunFile {
                        name,
                        content_b64: b64.encode(bytes),
                    });
                }
            }
        }

        if let Some(pid) = project_id
            && let Ok(rows) = sqlx::query(
                "SELECT name, storage_relpath, size_bytes FROM project_files
                 WHERE user_id = ? AND project_id = ?
                 ORDER BY name ASC",
            )
            .bind(user_id)
            .bind(pid)
            .fetch_all(files.pool())
            .await
        {
            for r in rows {
                let name: String = r.get("name");
                if seen.contains(&name) {
                    continue;
                }
                if let Some(f) = filter
                    && !f.contains(&name)
                {
                    continue;
                }
                let size = r.get::<i64, _>("size_bytes").max(0) as usize;
                if total_bytes + size > MAX_INPUT_TOTAL_BYTES {
                    continue;
                }
                let rel: String = r.get("storage_relpath");
                if let Ok(bytes) = files.get_blob(&rel) {
                    total_bytes += bytes.len();
                    seen.insert(name.clone());
                    out.push(RunFile {
                        name,
                        content_b64: b64.encode(bytes),
                    });
                }
            }
        }

        out
    }
}

fn err_outcome(call_id: &str, input: &str, msg: &str) -> Outcome {
    err_outcome_named(call_id, "run_code", input, msg)
}

fn err_outcome_named(call_id: &str, name: &str, input: &str, msg: &str) -> Outcome {
    Outcome {
        for_model: format!("Error: {msg}"),
        step: ToolStep {
            id: call_id.to_string(),
            name: name.to_string(),
            input: input.to_string(),
            ok: false,
            summary: msg.chars().take(120).collect(),
            sources: Vec::new(),
        },
        images: Vec::new(),
    }
}
