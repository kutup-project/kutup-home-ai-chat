# Proposal: files, projects and code runner

> **Status: proposal.** Nothing here is built yet. Kutup Home AI Chat has no file upload, no
> projects, no `run_code` tool and no sandbox today.

## Summary

Add three things to the chat:

1. **Files:** upload files to a chat, and keep every file the chat makes.
2. **Projects:** group chats, and give all chats in a project the same instructions and files.
3. **Code runner:** let the model run code on those files in a safe sandbox.

## Goals

- Upload a file, ask the model to change it (convert, clean up, chart, …), come back a day later
  in the same chat and ask for another change.
- Keep chats tidy in projects, and share documents between the chats of a project.
- Run code written by the model without putting the server at risk.
- Work on its own; Kutup Home Drive is an option, not a requirement.

## Non-goals (for now)

- Sharing projects with other users.
- Search by meaning (embeddings). Full-text search comes first.
- Network access from the sandbox.

## 1. Files

### Where files live

- Files are kept **unencrypted in ordinary folders**, so they can be browsed, synced and backed up
  with normal tools. No S3 or object storage.
- The chat talks to storage through one small interface (list, save, read, delete). Two
  backends:
  - **`folder` (default):** the chat's own data folder (`files_dir`, for example
    `/srv/data/chat`), laid out as `<files_dir>/<user>/<chat>/<name>`, with versions as
    `<name>.vN.<ext>`. It needs no other app. Put it on its own volume so a full disk cannot stop
    the system.
  - **`drive` (optional):** files live in the user's Kutup Home Drive, under `AI Chat/`. Drive
    then gives versions, quota, backups, sharing and its web UI, and the user can attach any
    Drive file to a chat. The chat calls Drive's API for the user (both sign in through Kutup
    Home Account).
- Chosen in the config: `[files] storage = "folder" | "drive"`. If Drive is set but cannot be
  reached, the chat shows a clear error. It never switches to the folder on its own.
- SQLite keeps only an index (chat, file, versions, sizes). Losing it loses no files.

### Versions

- A changed file becomes a new version (`report.v2.xlsx`, or a new Drive version). Older versions
  stay downloadable.
- Every request tells the model which files the chat has (name, version, size, date), so it can
  pick up yesterday's file.

### Limits

- The volume size is the hard limit (start with 50 GB).
- Defaults (configurable): **50 MB per file**, **2 GB per user**; an admin can change it per
  user. With `drive`, the Drive quota applies instead.
- Deleting a chat deletes its files (`folder`) or moves them to the Drive trash (`drive`).

### Backups

- `folder`: the data folder needs its own nightly backup. Whole-system backups often skip
  separately mounted volumes, so check it is included.
- `drive`: Drive's backups cover the files.

## 2. Projects

Like projects in Claude.

- A project has a name, **instructions** (added to every chat in it) and **project files**.
- A chat is in at most one project, and can be moved in or out. Chats outside a project work as
  today.
- A file uploaded in a chat stays in that chat. **"Add to project"** copies it into the project so
  every chat there can use it. Files can also be uploaded on the project page.
- Deleting a chat never deletes project files. Deleting a project asks whether to delete its
  chats or move them out.

### How the model uses project files

- Every request lists the project's files.
- Small text files go into the prompt in full, up to a budget (default 20 % of the model's
  context, configurable; long prompts are slow on a local model).
- For the rest the model has tools:
  - `read_file {name, from, to}`: read some lines or pages of a file;
  - `search_files {query}`: full-text search (SQLite FTS5) over the project's files, returning
    file, place and a short excerpt;
  - `run_code` can use project files like chat files.
- Text is pulled out once when a file is added (PDF, office files, Markdown, code, CSV) and kept
  in SQLite.

### Storage

- `folder`: `<files_dir>/<user>/projects/<project>/`.
- `drive`: `AI Chat/<project>/` for project files, `AI Chat/<project>/Chats/<chat>/` for each
  chat's files. A project can also **link an existing Drive folder** instead of holding copies;
  edits made in Drive are then seen by the chats.
- Project files count toward the user's quota.

### Screens

- "Projects" in the sidebar.
- A project page with its chats, instructions and files.
- "New chat" inside a project; "Move to project" on a chat; the project name in the chat header.

## 3. Code runner

### Safety

- The model writes the code, and a web page it has read may steer it, so the code is
  **untrusted**. It never runs in the chat's process, container or host.
- A separate service, **kutup-sandbox**, runs on its own VM (`tools01`, own kernel) and starts
  each run inside **gVisor** (`runsc`): two separate walls. gVisor needs no nested
  virtualisation, so it works on small hardware.
- kutup-sandbox is a small HTTP API with a key (`sandbox_url` in the chat's config, the key in
  the environment). Only the chat may connect to it.

### How a run works

- **Every run starts clean** (like Claude, not like ChatGPT's long-lived Python): the chosen
  files are copied into an empty folder, the code runs, new or changed files are saved back as
  new versions, and the sandbox is removed.
- Work carries over through files, not variables, so nothing is lost overnight and there are no
  idle processes to look after. The model is told to save results to files.
- Limits per run: about 30 s, 512 MB RAM, 1 CPU, 100 MB disk, **no network**.
- One image with **bash** and **Python** (numpy, pandas, matplotlib, sympy, openpyxl,
  python-docx, pypdf) and common tools (ffmpeg, imagemagick, poppler-utils).
- Every run (code, output, time) is logged in SQLite.
- VM size: 2 GB RAM, 2 vCPU, 10 GB disk is enough for 2–3 chats running code at once.

### In the chat

- Tool `run_code {language, code, files}` returns output, errors, exit code and new files.
- Charts the code makes are shown in the reply and passed back to the model, so it can check its
  own plot.
- The reply shows a step like "Ran Python · 0.4 s"; click to see the code and output. New files
  are listed with download links.

## Alternatives considered

- **S3 storage** (e.g. SeaweedFS): one more server, keys and buckets for no gain here.
- **Drive as the only storage:** would make the chat depend on another app. Kept as an option.
- **Long-lived Python per chat** (ChatGPT's way): variables survive between steps, but the process
  dies after an idle time anyway, and idle processes need managing. Files do the job instead.
- **AgentFS:** beta; only redirects file writes, no CPU, memory or network limits.
- **E2B** (Firecracker): strongest walls, but heavy to run yourself (Nomad, Consul).
- **Microsandbox** (libkrun): light, but needs KVM, so nested virtualisation or a daemon on the
  host.
- **Daytona:** open-source status unclear.
- **Piston / Judge0:** Docker-based, no way to move files and images in and out.
- **bubblewrap / nsjail in a container:** shares the host's kernel.

## Plan

1. Storage interface with the `folder` backend; data volume and backup.
2. File uploads and versions in the chat.
3. kutup-sandbox on the `tools01` VM with gVisor.
4. The `run_code` tool.
5. Projects: grouping, instructions, project files, `read_file`, `search_files`.
6. The `drive` backend: attach from Drive, linked Drive folders.

Projects (step 5) can move before steps 3–4; they are useful without the sandbox.

## Open questions

- Should projects come before the code runner?
- Is a 20 % context budget for project files right for the local model?
