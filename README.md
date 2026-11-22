# kutup-ai-chat

Part of **Kutup Home**: self-hosted apps for the home that do not need Kutup's end-to-end encryption — one static binary + web UI each, one sign-in through kutup-home-accounts.

A small self-hosted chat UI for any OpenAI-compatible endpoint (vLLM, llama.cpp, LiteLLM, …).

- **Static frontend** (`web/`): React 18 + strict TypeScript + Vite. No runtime requests to
  third parties, Light/Dark/System theme, works on phones.
- **API backend** (`src/`): Rust, axum + tokio + sqlx (SQLite). JSON API under `/api`, replies
  streamed as server-sent events. Can also serve the built frontend (`static_dir`).
- **Users:** username + passphrase (argon2id), HttpOnly session cookies, admin user management.
  Every chat belongs to one user; admins see per-user chat counts and token usage.
- **Chats:** streaming with the model's "thinking", stop, edit & resend, retry, per-chat model and
  system prompt, Markdown with code highlighting, Markdown export. The reply is still saved if the
  browser disconnects.
- **Web tools** (per message): `web_search` (SearXNG), `web_fetch` (public pages; through
  [kutup-crawl](https://github.com/kutupbt/kutup-crawl) also pages that need JavaScript and PDFs)
  and `pdf_pages`, which shows PDF pages to a vision model as images.
- Uses ~10–20 MB RAM.

## Layout

```
src/         Rust API (main, api, admin, auth, db, llm, config)
migrations/  SQLite schema (embedded, applied at start)
web/         static frontend (pnpm)
deploy/      systemd unit
```

## Development

```sh
cp config.example.toml config.toml   # listen 127.0.0.1:18090, db ./kutup-ai-chat.db,
                                     # allowed_origins ["http://localhost:5173"], cookie_secure = false
cargo run -- create-admin alice config.toml
KUTUP_AI_CHAT_UPSTREAM_KEY=... cargo run -- config.toml

cd web && pnpm install && pnpm dev   # http://localhost:5173, /api proxied to :18090
```

Checks: `cargo test`, `cargo clippy --all-targets`, `pnpm -C web typecheck`.

## Build

```sh
pnpm -C web install --frozen-lockfile && pnpm -C web build          # web/dist
cargo build --release --target x86_64-unknown-linux-musl            # static binary
```

## Deploy (Debian / systemd)

```sh
install -m 755 kutup-ai-chat /usr/local/bin/kutup-ai-chat
install -d /usr/local/share/kutup-ai-chat && cp -r web/dist /usr/local/share/kutup-ai-chat/web
install -d /etc/kutup-ai-chat && install -m 644 config.toml /etc/kutup-ai-chat/config.toml
install -m 600 /dev/null /etc/kutup-ai-chat/env      # then add: KUTUP_AI_CHAT_UPSTREAM_KEY=...
install -m 644 deploy/kutup-ai-chat.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now kutup-ai-chat
kutup-ai-chat create-admin alice /etc/kutup-ai-chat/config.toml   # first admin (prompts for the passphrase)
```

With `DynamicUser`, run admin commands against the live database as root
(`/var/lib/private/kutup-ai-chat/kutup-ai-chat.db` is what `/var/lib/kutup-ai-chat` points to).

`kutup-ai-chat reset-password USER [CONFIG]` sets a new passphrase, re-enables the user and signs them
out everywhere — the way back in if the only admin forgets their passphrase.

## API

| Method | Path | |
|---|---|---|
| POST | `/api/login`, `/api/logout` | `{username, password}` → session cookie |
| GET | `/api/me` | current user, default model |
| POST | `/api/me/password` | `{current, new}`; signs out other sessions |
| GET | `/api/models` | models from the upstream |
| GET/POST | `/api/conversations` | list / create |
| GET/PATCH/DELETE | `/api/conversations/{id}` | messages, rename / model / system prompt, delete |
| POST | `/api/conversations/{id}/messages` | `{content, replace_from?}` → SSE: `user`, `reasoning`, `delta`, `done`, `error` |
| POST | `/api/conversations/{id}/stop` | stop the running reply |
| GET | `/api/conversations/{id}/export` | Markdown download |
| GET/POST | `/api/admin/users` | admins: list (with usage) / create |
| PATCH/DELETE | `/api/admin/users/{id}` | admins: `{is_admin?, disabled?, password?}` / delete with all chats |

State-changing requests must carry an allowed `Origin` header (CSRF protection on top of
`SameSite=Strict` cookies). Admins cannot demote, disable or delete themselves, and the last active
admin cannot be removed.

## License

**AGPL-3.0-only** — Copyright (c) 2026 Alperen Albayrak. See [LICENSE](LICENSE).

The Kutup name and logo are not granted by the AGPL; see [TRADEMARK.md](https://github.com/kutupbt/kutup/blob/main/TRADEMARK.md) in the main repository.
