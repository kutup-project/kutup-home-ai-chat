# Architecture & Roadmap: Files, Artifacts, Projects, and Code Runner

> **Status:** Phases 1, 2, and 3 implemented and deployed (2026-12-09). Phase 4 (`kutup-home-drive`) deferred until Drive OIDC access-token support is ready.

## Summary

Bring a Claude Web / ChatGPT Web–grade document, editing, and code environment to `kutup-home-ai-chat` in four clean phases:

1. **Phase 1 — Files, Vision Uploads & Native Editing (Artifacts):** Upload/paste files & images into a chat, inspect/search/edit text & code natively with version history (`v1, v2, …`), and preview/diff/download in a sandboxed Artifacts drawer — **zero extra VMs required**.
2. **Phase 2 — Projects:** Group chats with shared instructions and shared project files (prefix-cache-safe auto-inline cap + FTS5 search/read for large documents).
3. **Phase 3 — Code Runner (`kutup-sandbox`):** Stateless, network-isolated Python/bash execution for binary formats (`.docx`, `.xlsx`, `.pdf`, `ffmpeg`) and data/charting (`pandas`, `matplotlib`), with generated charts fed back to vision models via `Outcome.images`.
4. **Phase 4 — Kutup Home Drive Integration:** Optional `drive` storage backend — attach files from Drive, save artifacts to Drive, and link Drive folders to Projects.

## Design Principles

- **Clean storage abstraction (`FileStore` trait):** All file operations (`put`, `get`, `delete`, `delete_scope`) go through one small trait. The default `folder` backend stores plain, backup-friendly files on disk; `drive` plugs into the same trait in Phase 4.
- **Immutable versioned blobs (no path traversal or rename collisions):** Files are stored at `<files_dir>/<user_id>/<scope>/<file_id>/v<N>.<ext>` with `sha256`, logical filename, MIME type, size, and extracted text indexed in SQLite (+ FTS5). Losing SQLite never loses files; filenames are strictly validated and never used as raw filesystem paths.
- **KV Prefix-Cache Safety (critical for local R9700 / vLLM):**
  - Never mutate the system prompt when chat files are uploaded or edited — doing so invalidates the entire KV prefix cache on every edit.
  - Inject uploaded file metadata/excerpts and image attachments into the **user turn** where they are attached, and file-edit confirmations in **tool results**.
  - Auto-inline small project files only up to a hard ceiling (**`6,000` tokens**, not 20% of 262K context); larger files are accessed on demand via `search_files` (FTS5) and `read_file`.
- **Native text/code editing before sandboxes:** 80% of file work (Markdown, code, CSV, JSON, HTML, SVG, configs) uses built-in, instant, atomic tools (`list_files`, `read_file`, `search_files`, `write_file`, `edit_file`) with exact `old_str → new_str` replacement. `run_code` is reserved for binary conversions (`.docx`, `.xlsx`, `.pdf`) and computation.
- **Defense in depth:**
  - **Artifacts UI (XSS isolation):** HTML/SVG previews render strictly inside `<iframe sandbox="allow-scripts" srcdoc="..." />` (**without** `allow-same-origin`) and strict CSP (`default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data: blob:`). Download endpoints send `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox`.
  - **Code runner (Phase 3):** Untrusted LLM code never shares `chat01`'s or `cachy-01`'s host kernel. `kutup-sandbox` runs inside a dedicated VM (`tools01` 1 GB Alpine VM on `pve02` with `bwrap`+`seccomp`+cgroups v2, or a dedicated KVM VM on `cachy-01`/`pve01`) over an authenticated internal HTTP API (`sandbox_url`), with `--network none`, `30s` timeout, `512 MB` RAM, `100 MB` disk, and clean-slate per-run workspaces.

---

## Phase 1: Files, Vision Uploads & Native Editing (Current)

### Config (`[files]`)
```toml
[files]
dir = "/var/lib/kutup-ai-chat/files"   # default: unset (files disabled until configured)
max_file_bytes = 52428800              # 50 MiB per file
max_user_bytes = 2147483648            # 2 GiB per user
max_inline_image_bytes = 5242880       # 5 MiB per vision image sent to upstream
```

### Data Model (SQLite Migration `0011_files.sql`)
- `files`: `id`, `public_id`, `user_id`, `conversation_id`, `name` (logical filename, unique per chat), `mime_type`, `current_version`, `created_at`, `updated_at`
- `file_versions`: `id`, `file_id`, `version`, `size_bytes`, `sha256`, `storage_relpath`, `source` (`upload` | `assistant` | `sandbox`), `extracted_text` (nullable, UTF-8 text for text/code/CSV/DOCX/XLSX), `created_at`
- `file_text_fts`: FTS5 virtual table over `(file_id, version, name, content)` for instant `search_files`
- `message_files`: `(message_id, file_id, version)` linking uploads/generated artifacts to the exact chat turn

### REST API
- `GET    /api/conversations/{id}/files` — list files (latest version + version count)
- `POST   /api/conversations/{id}/files` — upload one or more files (`multipart/form-data`, enforces per-file & per-user quotas, extracts text for text/code/CSV/JSON/DOCX/XLSX)
- `GET    /api/files/{public_id}` (optional `?version=N` & `?download=1`) — stream bytes with `X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox`
- `GET    /api/files/{public_id}/versions` — list all versions (`version`, `size_bytes`, `source`, `created_at`)
- `DELETE /api/files/{public_id}` — delete file and all version blobs (scoped to owner)

### Built-in Model Tools (when `[files]` is configured)
- `list_files {}` — list files in the current chat (`name`, `version`, `size`, `mime`, `lines`)
- `read_file { name, start_line?, end_line?, version? }` — read line slices of text/extracted files (capped cleanly per call)
- `search_files { query, name? }` — SQLite FTS5 search across chat (and later project) files returning file, line/excerpt
- `write_file { name, content }` — create a new file or write a new version (`v1 → v2`) atomically
- `edit_file { name, old_str, new_str }` — exact-match search-and-replace producing a new version (`vN → vN+1`), with helpful line/snippet hints if `old_str` is not found

### Vision & User-Turn Injection (Prefix-Cache-Safe)
- When a user attaches files to a message (`file_ids` in `POST /api/conversations/{id}/messages`):
  - **Images** (`.png`, `.jpg`, `.webp`, `.gif`): sent directly as `image_url` (`data:<mime>;base64,...`) content parts on that user turn.
  - **Text/Document files:** append a compact attachment summary (`[Attached file: report.csv (v1, 12.4 KB, 180 lines) — use read_file / search_files / edit_file]`) to that user turn (and inline tiny files ≤2,000 chars directly in that turn). Earlier turns and the system prompt remain byte-identical.

### Web UI (Claude/ChatGPT Experience)
- **Composer:** Paperclip upload button + drag-and-drop onto chat + clipboard image paste; attachment chips with remove button before sending.
- **Chat Header / Files Panel:** Shows attached & generated files in the conversation with version badges (`v1`, `v2`).
- **Artifacts / File Drawer:** Click any file or generated artifact to open a side drawer with **Preview** (Markdown, sandboxed HTML/SVG iframe, CSV table, image), **Code**, **Diff** (against previous version), **Version selector**, and **Download**.

---

## Phase 2: Projects
- `projects` table (`id`, `public_id`, `user_id`, `name`, `instructions`, `created_at`, `updated_at`), `conversations.project_id` (nullable FK), `files.project_id` (nullable FK).
- Project sidebar & detail view (instructions, project files, chats).
- Prefix-cache-safe auto-inline of small project text files up to `6,000` tokens in a stable prefix block; FTS5 `search_files` + `read_file` for everything else.

## Phase 3: Code Runner (`kutup-sandbox`)
- Standalone Rust/HTTP microservice (`POST /run`, bearer auth via `KUTUP_AI_CHAT_SANDBOX_KEY`, `sandbox_url` in `[tools]`).
- Runs inside a dedicated VM (`tools01` Alpine VM on `pve02` with `bwrap`+`seccomp`+cgroups v2, or a KVM VM on `cachy-01`/`pve01`).
- Stateless per run: copies requested files into a temp workspace, runs Python/bash (`numpy`, `pandas`, `matplotlib`, `openpyxl`, `python-docx`, `pypdf`, `pandoc`, `libreoffice-writer`/`pdf`, `ffmpeg`, `imagemagick`) with no network (`30s`, `512 MB` RAM, `100 MB` disk), saves new/modified files back as new versions, and passes generated PNG/SVG charts back to the model via `Outcome.images`.

## Phase 4: Kutup Home Drive Backend (Deferred)
- Deferred until `kutup-home-drive` finishes its client-only OnlyOffice editor PRs and adds OIDC access-token auth from `kutup-home-account` (per `drive01` coordination 2026-12-09).
- Implement `DriveFileStore` for `FileStore` trait using the user's Kutup Home Account OIDC token.
- Attach existing Drive files, save generated artifacts to Drive, and link Drive folders to Projects.
