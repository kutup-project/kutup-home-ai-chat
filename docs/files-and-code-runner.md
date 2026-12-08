# Files, projects and code runner: design note

> **This is a design note for a feature that is not implemented.** Nothing described here exists
> in the code: kutup-ai-chat has no file upload, no `run_code` tool and no sandbox. The note
> records how the feature is meant to be built if it is built.

Planned in two phases: files first, then the code runner.

## Goal

Upload a file, ask the model to change it (convert, clean up, chart, …), come back a day later in
the same chat and ask for another change. The model works with the files through a sandboxed
`run_code` tool; every result is kept as a new version.

## Design

### Files live in the chat, the sandbox only gets copies

- The sandbox is disposable (minutes). Files belong to the conversation and stay until it is
  deleted.
- Each `run_code` call names the files it needs; the chat copies them into a fresh workspace,
  runs the code, then collects new or changed files and stores them as new versions.
- Every request tells the model which files the chat has (name, version, size, date), so it can
  pick up a file from yesterday although the sandbox and the Python session are gone.
- A changed file becomes a new version (`report.v2.xlsx`); older versions stay downloadable and
  count toward the quota.

### Storage: plain files in a folder by default, Kutup Home Drive as an option

- Files are kept **unencrypted in ordinary folders**, so they can be browsed, synced and backed up
  with normal tools; no object-storage server, keys or buckets to run.
- Storage goes through one small interface (list / save / read / delete a version). Two backends:
  - **`folder` (default, no other app needed):** a configurable data directory (`files_dir`, for
    example `/srv/data/chat`). Readable layout: `<files_dir>/<user>/<conversation-slug>/<name>` with
    versions as `<name>.vN.<ext>`. Put it on its own volume, outside the application's root disk,
    so the files outlive a reinstall and a full volume cannot fill the system disk.
  - **`drive` (optional):** files live in the user's Kutup Home Drive, in
    `AI Chat/<conversation name>/`. The chat calls the Drive API on the user's behalf (both apps
    sign in through Kutup Home Account). Drive then provides versions, quotas, backups, sharing and
    a web UI, and the user can attach any existing Drive file to a chat. A new version of a file is
    a Drive save, so Drive's version history replaces the `.vN` names.
- The backend is chosen in the chat's config (`[files] storage = "folder" | "drive"`). With
  `drive`, a chat whose Drive is unreachable refuses uploads and runs with a clear message; it never
  falls back to the folder silently.
- Attaching from Drive is offered only when the `drive` backend is configured.
- SQLite holds only an index (conversation, file id, versions, sizes, author). Losing it loses no
  files.
- Only the chat writes its directory (`folder`) or its `AI Chat/` folder (`drive`); other apps
  sharing the volume get their own subfolder (simple rule against write conflicts).
- The directory must be writable by the service user. If the app runs in a container with mapped
  user ids, the owner on the host is the mapped id.

### Limits at two levels

- **Disk:** a dedicated volume of a fixed size is the hard ceiling (suggested start: 50 GB).
- **Chat (defaults, configurable):** max file size **50 MB**; **2 GB per user** (an admin can
  change it per user, like the usage limits); deleting a conversation deletes its files.
- With the `drive` backend the user's Drive quota applies instead of the per-user chat quota, and
  deleting a conversation moves its `AI Chat/` folder to the Drive trash rather than deleting it.
  Uploads and saves over a limit are refused with a clear message before the disk cap is reached.

### Backups

- With `drive`, Drive's backups cover the files. With `folder`, the data directory is separate
  from the database and from the system disk, so it needs its own backup job (for example a nightly `restic` or `rsync` run to another machine). Whole-system
  backup tools often skip separately mounted volumes; check that yours includes it.

### Code runner: a workspace sandbox behind a VM-level boundary plus gVisor

- The code is written by the model, possibly steered by a web page it has read, so it is
  **untrusted**. It never runs in the chat's own process, container or host: an ordinary
  container shares the host kernel, and one kernel bug would expose the chat database, the
  upstream API key and everything else on that host.
- The runner is a separate service, **kutup-sandbox**, on its own virtual machine (own kernel),
  and starts each run inside a **gVisor** (`runsc`) sandbox: two independent walls. gVisor needs
  no nested virtualisation, so this works on small hardware.
- kutup-sandbox is a small HTTP API with key authentication (`sandbox_url` in the chat's config,
  the key in the environment). Its network policy should accept connections only from the chat.
- **Every run starts clean** (like Claude's code execution, not a long-lived Python process like
  ChatGPT's): the requested files are copied into an empty workspace, the code runs, new or
  changed files are collected, the sandbox is removed. Work carries across steps and days through
  files, not variables, so nothing is lost when a session would have expired and there are no
  idle processes to manage. The model is told to save intermediate results to files.
- Defaults per run: ~30 s, 512 MB RAM, 1 CPU, 100 MB disk, **no network** (packages are baked
  into the image).
- Languages: **bash** and **Python** (numpy, pandas, matplotlib, sympy, openpyxl, python-docx,
  pypdf) in one image, plus common command-line tools (ffmpeg, imagemagick, poppler-utils).
- Audit log of every run (code, output, duration) in SQLite.
- Sizing guide for the runner VM: 2 GB RAM, 2 vCPU and 10 GB disk are enough for 2–3
  conversations running code at once.

### Projects: group chats and share files and instructions between them

Like projects in Claude: a project collects chats, holds **instructions** and **project files**,
and every chat in it can use them.

- A project has a name, optional instructions (added to the system prompt of each of its chats)
  and its files. A chat belongs to at most one project; chats can be moved in and out. Chats
  outside a project work as today.
- **Project files vs chat files:** files uploaded in a chat (and files `run_code` makes) belong to
  that chat. "Add to project" copies one into the project, so other chats can use it. Project
  files are uploaded on the project page too. Deleting a chat never deletes project files;
  deleting a project asks whether to delete its chats or move them out.
- **How a chat uses them:** every request lists the project's files (name, version, size, date).
  Small text files are put into the prompt whole while they fit a budget (default 20 % of the
  model's context, configurable); the rest are reached through tools:
  - `read_file {name, from, to}`: a range of lines or pages of a file's extracted text;
  - `search_files {query}`: full-text search (SQLite FTS5) over the extracted text of the
    project's files, returning file, location and a short excerpt;
  - `run_code` can name project files like chat files.
  Text is extracted once when a file is added (PDF via poppler as `pdf_pages`, office files,
  Markdown, code, CSV) and kept in SQLite beside the index. Embedding search can come later if
  full-text search is not good enough; it needs an embedding model on the gateway.
- **Storage:** `folder` backend: `<files_dir>/<user>/projects/<project-slug>/`. `drive` backend:
  `AI Chat/<project name>/` holds the project files, with a `Chats/<chat name>/` folder for each
  chat's own files (chats outside a project stay in `AI Chat/<chat name>/`). With `drive`, a
  project can also *link* an existing Drive folder instead of holding copies: its files are read
  from Drive at the current version, so edits made in Drive are seen by the chats.
- Project files count toward the same per-user quota.
- **UI:** "Projects" in the sidebar; a project page with its chats, instructions and files;
  "New chat" inside a project; "Move to project" on a chat. The chat header shows the project.
- Projects are per user (shared projects with other users can come later).

### In the chat

- Tool `run_code {language, code, files}` → stdout, stderr, exit code, new files.
- Images the code produces (charts) are shown in the reply and passed to the model through the
  same image path as `pdf_pages`, so it can check its own plot.
- UI step "Ran Python · 0.4 s", expandable to code and output; files listed with download links.

## Considered and not chosen

- **S3-compatible object storage** (e.g. SeaweedFS): one more server, keys and buckets for no
  gain at this scale; plain folders are easier to browse and back up.
- **AgentFS** (tursodatabase/agentfs): per-agent SQLite filesystem with copy-on-write, KV and a
  tool-call audit log. Beta; its `agentfs run` only redirects file writes (no CPU/memory/network
  limits). Idea kept (versioned workspace, audit log).
- **Stateful Python per conversation** (ChatGPT's Code Interpreter): variables survive between
  steps, but the process dies after an idle timeout anyway, so a chat continued the next day
  loses it; it also needs idle-process management. Files carry the work instead.
- **Drive as the only storage**: would make the chat depend on another app; kept as an option.
- **E2B** (Firecracker): strongest isolation, heavy to self-host (Nomad/Consul).
- **Microsandbox** (libkrun microVM): light, but needs KVM, i.e. nested virtualisation inside a
  VM or a daemon directly on the host.
- **Daytona** (gVisor/Kata): open-source status unclear.
- **Piston / Judge0**: Docker-based runners, no file/image flow.
- **bubblewrap / nsjail in a container**: shared host kernel.

## Implementation order

1. Storage interface with the `folder` backend; data volume and its backup job.
2. File uploads and versions in the chat.
3. kutup-sandbox on its own VM with gVisor.
4. `run_code` tool connecting them.
5. Projects: grouping, instructions, project files, `read_file` and `search_files`.
6. The `drive` backend, attaching files from Drive and linked Drive folders.
