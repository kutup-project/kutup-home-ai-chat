<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/chat-dark.png" />
  <img src="docs/screenshots/chat.png" alt="Kutup Home AI Chat: a conversation with code" width="900" />
</picture>

# kutup-home-ai-chat

**Chat with your own models: a fast web UI for any OpenAI-compatible server, with web search, page reading and long conversations that compact themselves.**

![Rust](https://img.shields.io/badge/Rust-1.94-000000?logo=rust) ![React](https://img.shields.io/badge/React-18-61DAFB?logo=react) ![TypeScript](https://img.shields.io/badge/TypeScript-7-3178C6?logo=typescript) ![SQLite](https://img.shields.io/badge/SQLite-embedded-003B57?logo=sqlite) ![License](https://img.shields.io/badge/License-AGPL--3.0--only-green)

</div>

---

A small self-hosted chat UI for any OpenAI-compatible endpoint (vLLM, llama.cpp, LiteLLM, …): a
static web frontend and one Rust binary that keeps users and chat history in SQLite. It is part of
**Kutup Home**, a set of self-hosted apps by the author of [Kutup](https://github.com/kutup-project/kutup);
each app can be used alone. This one optionally works with
[kutup-home-ai-gateway](https://github.com/kutup-project/kutup-home-ai-gateway) (or any other
OpenAI-compatible endpoint) as the model server,
[kutup-home-crawl](https://github.com/kutup-project/kutup-home-crawl) to read web pages and PDFs,
[SearXNG](https://github.com/searxng/searxng) for web search and
[kutup-home-account](https://github.com/kutup-project/kutup-home-account) (or another OpenID Connect
provider) for sign-in.

The repository is `kutup-home-ai-chat`; the binary, the systemd unit, the default paths and the
environment variables are named `kutup-ai-chat` / `KUTUP_AI_CHAT_*`.

> **Status:** version 0.1.0, early. It is used by its author at home, and the configuration and
> API may still change.

## Features

- **Static frontend** (`web/`): React 18 + strict TypeScript + Vite. No requests to third parties
  at run time (fonts and scripts are bundled), Light/Dark/System theme, English and Turkish,
  works on phones.
- **API backend** (`src/`): Rust, axum + tokio + sqlx (SQLite). JSON API under `/api`, replies
  streamed as server-sent events. Can also serve the built frontend (`static_dir`).
- **Users:** username + passphrase (argon2id), HttpOnly session cookies, admin user management.
  Every chat belongs to one user; admins see per-user chat counts and token usage.
- **Sign-in with an OpenID Connect provider** (optional, `[oidc]`): next to or instead of
  passphrases; admin rights and access can follow the provider's groups, and signing out also
  ends the provider's session.
- **App switcher** (with `[oidc]` and kutup-home-account): a menu next to the account menu
  with every app the signed-in person may open. The server asks kutup-home-account with this
  app's client secret, for users linked to an account that has signed in to this app at least
  once, however the current session began. A change there shows within a minute, on the next
  page load. When accounts cannot answer, the last list stays for up to 15 minutes, then the
  menu is empty; the app itself is unaffected.
- **Chats:** streaming with the model's "thinking", stop, edit & resend, retry, per-chat model and
  system prompt, Markdown with code highlighting, math (KaTeX) and Mermaid diagrams, Markdown
  export, full-text search in your own messages. The reply is still saved if the browser
  disconnects.
- **Long chats:** the older part of a chat is summarized before it would overflow the model's
  context window (`[compaction]`), automatically or on request.
- **Web tools** (per message, optional): `web_search` (SearXNG), `web_fetch` (public pages;
  through kutup-home-crawl also pages that need JavaScript and PDFs) and `pdf_pages`, which shows
  PDF pages to a vision model as images. `web_fetch` refuses addresses that are not public.
- **Usage limits:** tokens and messages per hour / day / week / 30 days and a cap on reply
  length, as a default for everyone and per user; admins are not limited.
- **Feedback:** users can send a bug report or request to this server's admins (it is stored
  here and sent nowhere else).

Not implemented: file uploads and running code. [docs/files-and-code-runner.md](docs/files-and-code-runner.md)
is a design note for that, not a description of something that exists.

## Layout

```
src/         Rust backend (main, config, api, admin, auth, db, llm, tools, prompt, compaction,
             limits, search, feedback, error). The OpenID Connect client is the shared crate
             kutup-home-oidc-client (a git dependency).
migrations/  SQLite schema (embedded in the binary, applied at start)
web/         static frontend (pnpm)
deploy/      systemd unit, compose example (compose/compose.yaml), release image (release.Dockerfile)
scripts/     build-dist.sh (release build in Docker), third-party-licenses.sh
docs/        design notes
```

## Requirements

- Rust 1.94 or newer (`rust-version` in `Cargo.toml`); a C compiler for the bundled SQLite.
  For the static binary: the `x86_64-unknown-linux-musl` target and a musl C toolchain
  (`rustup target add x86_64-unknown-linux-musl`; on Alpine `apk add musl-dev` is enough).
- Node.js 22.12 or newer and pnpm (the lock file is `web/pnpm-lock.yaml`, format 9; `corepack enable`
  provides pnpm).
- To run it: Linux and an OpenAI-compatible endpoint. Everything else is optional.

## Build

`scripts/build-dist.sh . dist` builds both parts in Docker (static, musl) and collects
everything an installation needs in `dist/`; the release workflow and `install.sh` use it.
Without it:

```sh
pnpm -C web install --frozen-lockfile && pnpm -C web build   # -> web/dist/
cargo build --release --locked                               # -> target/release/kutup-ai-chat
# or a static binary:
cargo build --release --locked --target x86_64-unknown-linux-musl
                                    # -> target/x86_64-unknown-linux-musl/release/kutup-ai-chat
```

## Install (Debian / systemd)

On Linux with systemd (x86-64 or ARM64), as root. The latest release, a static binary and the
web UI, checked against its SHA-256:

```sh
curl -fsSL https://raw.githubusercontent.com/kutup-project/kutup-home-ai-chat/main/install.sh | sudo sh
```

Or from a clone, which builds the checked-out commit in Docker (nothing else is needed):

```sh
git clone https://github.com/kutup-project/kutup-home-ai-chat
cd kutup-home-ai-chat
sudo ./install.sh                 # sudo ./install.sh --release   installs the latest release instead
```

A first install puts the files in place, creates an empty `/etc/kutup-ai-chat/env` (mode 600)
and enables the service without starting it. Then:

```sh
"${EDITOR:-vi}" /etc/kutup-ai-chat/config.toml   # at least allowed_origins and [upstream]
"${EDITOR:-vi}" /etc/kutup-ai-chat/env           # KUTUP_AI_CHAT_UPSTREAM_KEY=... if the upstream needs a key
systemctl start kutup-ai-chat
kutup-ai-chat create-admin alice                 # first admin (prompts for the passphrase)
```

Running the installer again upgrades: it stops the service (replies still streaming to a
browser finish first), backs up the database to `/var/backups/kutup-ai-chat/`, replaces the
program and the web UI, and starts the service again. It never overwrites `config.toml`, `env`
or the unit file; the shipped versions are kept in `/usr/local/share/kutup-ai-chat/` for
comparison. A specific release: `... | sudo sh -s -- --release v0.1.0`.

By hand, with the binary path from the [build](#build) step you used:

```sh
install -m 755 target/x86_64-unknown-linux-musl/release/kutup-ai-chat /usr/local/bin/kutup-ai-chat
install -d /usr/local/share/kutup-ai-chat && cp -r web/dist /usr/local/share/kutup-ai-chat/web
install -d /etc/kutup-ai-chat
install -m 644 config.example.toml /etc/kutup-ai-chat/config.toml   # then edit it
install -m 600 /dev/null /etc/kutup-ai-chat/env      # then add: KUTUP_AI_CHAT_UPSTREAM_KEY=...
install -m 644 deploy/kutup-ai-chat.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now kutup-ai-chat
kutup-ai-chat create-admin alice /etc/kutup-ai-chat/config.toml   # first admin (prompts for the passphrase)
```

The service listens on plain HTTP; put the reverse proxy in front of it and list its public
origin in `allowed_origins`. The supported proxy is [koru](https://github.com/koru-project/koru), which terminates TLS:

```toml
[[site]]
hosts = ["chat.example.com"]
upstreams = ["http://127.0.0.1:8090"]
read_timeout_secs = 600     # a reply can take a while before its first token
```

The unit uses `DynamicUser`: run the commands below as root (`/var/lib/kutup-ai-chat` then points
to `/var/lib/private/kutup-ai-chat`).

### Commands

```
kutup-ai-chat [CONFIG]                          run the server
kutup-ai-chat create-admin USERNAME [CONFIG]    create an admin (prompts for the passphrase)
kutup-ai-chat reset-password USERNAME [CONFIG]  set a new passphrase, re-enable the user, sign them out everywhere
kutup-ai-chat link-oidc USERNAME SUBJECT [CONFIG]  link a user to a provider account by its subject (`sub`)
kutup-ai-chat unlink-oidc USERNAME [CONFIG]     remove that link and end the user's provider sessions
kutup-ai-chat --help | --version
```

`CONFIG` defaults to `$KUTUP_AI_CHAT_CONFIG`, then `/etc/kutup-ai-chat/config.toml`. There is no
first-run setup in the browser: the first admin is created with `create-admin`; further users
are added by an admin on the Users page (or created at their first OIDC sign-in).
`reset-password` is the way back in if the only admin forgets their passphrase; `link-oidc` is
the way in when `password_login = false` and no admin is linked yet.

### Docker

Images for linux/amd64 and linux/arm64 are published with each release:
`ghcr.io/kutup-project/kutup-home-ai-chat:<version>` (and `:latest`). They are distroless and
run unprivileged; the configuration is mounted at `/etc/kutup-ai-chat/config.toml` and the
database lives in the volume `/var/lib/kutup-ai-chat`. The paths and the listen address in
`config.example.toml` already fit the image. With
[`deploy/compose/compose.yaml`](deploy/compose/compose.yaml) (Docker Compose 2.24 or newer):

```sh
mkdir kutup-ai-chat && cd kutup-ai-chat
curl -fsSLO https://raw.githubusercontent.com/kutup-project/kutup-home-ai-chat/main/deploy/compose/compose.yaml
curl -fsSL -o config.toml https://raw.githubusercontent.com/kutup-project/kutup-home-ai-chat/main/config.example.toml
"${EDITOR:-vi}" config.toml        # allowed_origins and [upstream]
install -m 600 /dev/null env       # then add KUTUP_AI_CHAT_UPSTREAM_KEY=... if the upstream needs a key
docker compose up -d
docker compose exec chat kutup-ai-chat create-admin alice
```

`docker build -t kutup-ai-chat .` builds the same image from source.

## Configuration

One TOML file; [config.example.toml](config.example.toml) lists every key. Unknown keys are an
error. Secrets come from the environment, not from the file:

| Variable | |
|---|---|
| `KUTUP_AI_CHAT_CONFIG` | path of the config file when it is not given as an argument |
| `KUTUP_AI_CHAT_UPSTREAM_KEY` | API key sent to `upstream.base_url` (without it requests carry no key) |
| `KUTUP_AI_CHAT_CRAWL_KEY` | API key sent to `tools.crawl_url` (optional) |
| `RUST_LOG` | log filter, default `kutup_ai_chat=info,tower_http=warn` |

| Key | Default | |
|---|---|---|
| `listen` | `127.0.0.1:8090` | address and port (plain HTTP) |
| `db` | `/var/lib/kutup-ai-chat/kutup-ai-chat.db` | SQLite database, created if missing |
| `static_dir` | unset | built frontend (`web/dist`); unset = only the API is served |
| `allowed_origins` | required | origins allowed to make state-changing requests, e.g. `["https://chat.example.com"]`: exact match, no trailing slash, at least one. The first is the app's public URL for `[oidc]` |
| `cookie_secure` | `true` | `Secure` cookies; `false` only for plain-HTTP development |
| `session_days` | `30` | a session ends after this many days without use |
| `upstream.base_url` | required | OpenAI-compatible base URL ending in `/v1` |
| `upstream.default_model` | required | model of new chats while the upstream serves it; otherwise new chats start with the first model it serves |
| `upstream.system_prompt` | unset | system prompt of chats without their own |
| `upstream.read_timeout_secs` | `300` | a stream that sends nothing for this long fails |
| `upstream.context_window` | `131072` | context window (tokens, at least 4096) of models that are not in `context_windows` and whose size the upstream does not report (`context_length` in `/v1/models`) |
| `upstream.context_windows` | `{}` | per-model context windows, e.g. `{ "provider/model" = 32768 }` |
| `tools.searxng_url` | unset | SearXNG base URL (JSON format enabled); enables `web_search` |
| `tools.web_fetch` | `false` | enables `web_fetch` |
| `tools.crawl_url` | unset | kutup-home-crawl base URL; `web_fetch` then reads through it |
| `tools.pdf_pages` | `false` | enables `pdf_pages`; needs `crawl_url` |
| `tools.search_results` | `8` | search results passed to the model |
| `tools.fetch_timeout_secs` | `20` | timeout per fetched page |
| `tools.fetch_max_bytes` | `3000000` | download limit per fetched page |
| `tools.fetch_chars` | `15000` | characters of page text passed to the model per fetch |
| `tools.max_rounds` | `6` | tool rounds per reply before the model must answer (1-20) |
| `compaction.auto` | `true` | summarize older messages before a message would overflow the context window |
| `compaction.reserve_percent` | `15` | tokens kept free below the window: the larger of this share (0-50) and `reserve_tokens` |
| `compaction.reserve_tokens` | `16384` | |
| `compaction.keep_tokens` | `20000` | recent tokens kept word for word |
| `compaction.summary_max_tokens` | `4096` | upper bound for the summary |
| `oidc.issuer` | required in `[oidc]` | issuer URL of the provider, e.g. `https://account.example.com` |
| `oidc.client_id` | required in `[oidc]` | |
| `oidc.client_secret_file` | required in `[oidc]` | file that holds the client secret |
| `oidc.label` | `Kutup Home` | name on the sign-in button |
| `oidc.password_login` | `true` | keep the username + passphrase form as well |
| `oidc.auto_create` | `true` | create a local user at the first sign-in of an account that is not linked to one; `false`: only accounts linked beforehand can sign in |
| `oidc.admin_group` | `admins` | members of this group are admins here, others are not (applied at every sign-in); `""` leaves admin rights as they are set here |
| `oidc.allowed_groups` | `[]` | only members of these groups may sign in; empty = everyone |
| `oidc.session_hours` | `24` | a session that began with the provider's sign-in ends after this, used or not |
| `oidc.ca_file` | unset | PEM file with the certificate of the CA that issued the provider's certificate, when that is a private CA (see below) |

### Sign-in with an OpenID Connect provider

Without `[oidc]` there is only the username + passphrase form. With it, the sign-in page gets a
"Sign in with …" button. The client is the shared crate
[kutup-home-oidc-client](https://github.com/kutup-project/kutup-home-oidc-client): authorization code
flow with PKCE, scopes `openid profile email groups`, ID tokens signed with ES256.

The provider must be reachable over HTTPS from this server. Its certificate is checked against
the public CAs built into the program; the system's certificate store is not used. For a provider
whose certificate comes from a private CA (for example a reverse proxy's internal CA), set
`ca_file` to that CA's certificate; without it every sign-in comes back with
`login_error=unavailable`, and the log names the certificate as the reason.

Register at the provider, for this client:

- redirect URI: `<first allowed origin>/auth/kutup/callback`
- post-logout redirect URI: `<first allowed origin>/` (with the trailing slash)

A local user is tied to a provider account by the account's stable subject (`sub`), never by its
username:

- An account that is not linked to a local user gets a new one named after its
  `preferred_username` (with `auto_create`).
- If a local user with that name already exists, the sign-in is refused; nothing is linked by
  name. To connect the two, the user signs in with their passphrase and chooses
  "Link … account" in Settings, which sends them through the provider's sign-in once.
- An admin can link a user to an account by its subject: "Link Kutup account" in the user's menu
  on the Users page, or `kutup-ai-chat link-oidc USERNAME SUBJECT`. The subject is the account's
  ID at the provider; this app also logs it (`sub=…`) when it refuses a sign-in. "Remove Kutup
  link" and `unlink-oidc` remove a link and end the user's sessions that began with the
  provider's sign-in.

With `admin_group` (set by default), admin rights follow the provider at every provider sign-in:
a linked local admin who is not in that group stops being an admin here. With `admin_group = ""`
admin rights are only what is set on the Users page.

A session that began with the provider's sign-in ends after `session_hours`, however active it
is, so that changes at the provider (groups, a disabled account) reach this app. Signing out of
such a session also signs out at the provider: the browser is sent to the provider's
end-session endpoint with the session's ID token (`id_token_hint`) and comes back to the
post-logout redirect URI. Passphrase sessions are not affected by either.

## Development

```sh
cp config.example.toml config.toml   # then edit: listen = "127.0.0.1:18090", db = "./kutup-ai-chat.db",
                                     # allowed_origins = ["http://localhost:5173"], cookie_secure = false,
                                     # remove static_dir, set [upstream]
cargo run -- create-admin alice config.toml
KUTUP_AI_CHAT_UPSTREAM_KEY=... cargo run -- config.toml

cd web && pnpm install && pnpm dev   # http://localhost:5173, /api and /auth proxied to :18090
```

Checks: `cargo test`, `cargo clippy --all-targets`, `pnpm -C web typecheck`.

## Operation

- **Health:** `GET /healthz` answers `200 ok` without authentication as soon as the server
  accepts requests. It does not check the database or the upstream.
- **Logs** go to standard output (journald under systemd).
- **Backup:** everything is in the SQLite database (`db`), which runs in WAL mode. Copy it with
  `sqlite3 /var/lib/kutup-ai-chat/kutup-ai-chat.db ".backup '/path/to/backup.db'"` while the
  service runs, or stop the service and copy the `.db` file together with its `-wal` and `-shm`
  files. Keep the config file, the `env` file and the OIDC client secret as well.
- **Upgrade:** run `install.sh` again (see [Install](#install-debian--systemd)); by hand, back
  up the database, replace the binary and `web/dist`, restart. Schema
  migrations are embedded and applied at start. There are no downgrade migrations: an older
  binary does not start on a database a newer one has migrated, so going back means restoring
  the backup.

## API

Everything under `/api` is JSON and needs the session cookie unless noted.

| Method | Path | |
|---|---|---|
| GET | `/healthz` | `ok`; no authentication |
| GET | `/api/auth-options` | `{password, kutup}`: which sign-in methods the sign-in page offers; no authentication |
| POST | `/api/login` | `{username, password}` → session cookie |
| POST | `/api/logout` | ends the session → `{redirect}`: the provider's sign-out URL for a session that began with OIDC sign-in, else `null` |
| GET | `/auth/kutup/login?next=/path` | starts an OIDC sign-in (redirect to the provider) |
| GET | `/auth/kutup/callback` | the provider's redirect back → session cookie |
| GET | `/api/me` | current user, configured default model, version, whether web tools are configured, `kutup`: `{label, linked}` when OIDC is configured |
| GET | `/api/apps` | the app switcher's list → `{current, apps: [{id, name, url, kind, icon}]}`; empty without a linked account |
| POST | `/api/me/password` | `{current, new}`; signs out other sessions |
| GET | `/api/me/usage` | the caller's usage per window and the limits that apply |
| POST | `/api/me/kutup-link` | starts linking the caller to their provider account → `{url}` to go to; the outcome comes back as `/settings?kutup_link=linked\|in_use\|already_linked\|denied\|failed` |
| GET | `/api/models` | models from the upstream and `default`: the configured model while served, else the first served |
| GET | `/api/search?q=…&limit=…` | full-text search in the caller's messages |
| POST | `/api/feedback` | `{kind: bug\|feature\|other, message, details?}` for the admins |
| GET/POST | `/api/conversations` | list / create (`{title?, model?, system_prompt?}`) |
| GET/PATCH/DELETE | `/api/conversations/{id}` | messages; rename / model / system prompt; delete |
| POST | `/api/conversations/{id}/messages` | `{content, replace_from?, tools?}` → SSE: `user`, `title`, `queued`, `reasoning`, `delta`, `tool_start`, `tool_end`, `compaction_start`, `compaction`, `compaction_failed`, `done`, `error` |
| POST | `/api/conversations/{id}/stop` | stop the running reply |
| POST | `/api/conversations/{id}/compact` | `{focus?}`: summarize the older part now |
| GET | `/api/conversations/{id}/export` | Markdown download |
| GET/POST | `/api/admin/users` | admins: list (with usage) / create (`{username, password, is_admin?}`) |
| PATCH/DELETE | `/api/admin/users/{id}` | admins: `{is_admin?, disabled?, password?}` / delete with all chats |
| PUT/DELETE | `/api/admin/users/{id}/kutup-link` | admins: link the user to the provider account `{subject}` / remove the link |
| GET/PUT | `/api/admin/limits` | admins: default usage limits |
| GET/PUT/DELETE | `/api/admin/users/{id}/limits` | admins: a user's own limits |
| GET | `/api/admin/feedback?status=open\|resolved` | admins: feedback list |
| POST | `/api/admin/feedback/{id}/resolve` | admins: `{resolution: done\|dismissed}` |
| DELETE | `/api/admin/feedback/{id}` | admins: delete feedback |

State-changing requests must carry an allowed `Origin` header (CSRF protection on top of
`SameSite=Strict` session cookies). Admins cannot demote, disable or delete themselves, and the
last active admin cannot be removed. Ten failed sign-ins for one username within 15 minutes
block further attempts for that username until the window has passed.

## Languages

The web interface ships English and Turkish and follows the browser until someone picks a
language in the language menu (the choice is kept per browser, in local storage and in the
`kutup-lang` cookie). Adding a language:

1. `web/src/locales/<code>.ts`: a copy of `en.ts` translated, typed `Messages`; the compiler
   lists every text that is missing.
2. One line in `web/src/languages.ts` (code, name in the language itself, Intl locale).
3. `src/i18n.rs`: one more `Catalog` for the little text the server writes itself (the labels
   of a Markdown export) and its entry in `LANGUAGES`.

Refusals from the API carry a stable `code` next to the English `error` text
(`{"error": "...", "code": "message_too_long", "params": {"max": 200000}}`), and so does the
`error` event of a reply stream; the interface shows `errors.<code>` from the locale files and
falls back to the English text. A reached usage limit is `"code": "limit"` with `window`,
`kind`, `limit` and `retry_at` in `params` (and, as before, at the top level). `cargo test`
fails when the server can send a code that `en.ts` has no text for.

## Security

See [SECURITY.md](SECURITY.md) for how to report a vulnerability.

## Third-party software

The binary and the built frontend contain third-party software under their own licences
(mostly MIT, Apache-2.0, BSD, ISC; the fonts IBM Plex and KaTeX under the SIL Open Font License
1.1). [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) (a link to the file in `web/public/`) lists
the packages with their licence texts; the frontend build copies it to `web/dist/`, so an app
that serves `static_dir` also serves it at `/THIRD-PARTY-LICENSES.txt`. It is generated; after changing dependencies regenerate it with
`scripts/third-party-licenses.sh` (needs `cargo-about`, Node.js and pnpm).

## License

**AGPL-3.0-only** — Copyright (c) 2026 Alperen Albayrak. See [LICENSE](LICENSE).

The Kutup names and the three-diamond mark are not granted by the AGPL; see [TRADEMARK.md](TRADEMARK.md).
