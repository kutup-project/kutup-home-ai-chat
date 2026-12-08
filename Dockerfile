# Builds kutup-ai-chat and its web UI from source into the same image as the published one
# (ghcr.io/kutup-project/kutup-home-ai-chat, made by deploy/release.Dockerfile):
#
#   docker build -t kutup-ai-chat .
#
# distroless, unprivileged (65532); the configuration is mounted at
# /etc/kutup-ai-chat/config.toml, the database lives in the volume /var/lib/kutup-ai-chat.

FROM node:22-alpine AS web
WORKDIR /src/web
COPY web/ ./
RUN npm install -g pnpm@12 >/dev/null 2>&1 && pnpm install --frozen-lockfile --store-dir /tmp/pnpm-store && pnpm build

FROM rust:1-alpine AS server
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
RUN cargo build --release --locked && cp target/release/kutup-ai-chat /kutup-ai-chat

FROM alpine:3 AS dirs
RUN install -d -m 700 -o 65532 -g 65532 /out/var/lib/kutup-ai-chat

FROM gcr.io/distroless/static-debian13:nonroot
COPY --from=dirs --chown=65532:65532 --chmod=700 /out/var/lib/kutup-ai-chat /var/lib/kutup-ai-chat
COPY --from=server /kutup-ai-chat /usr/local/bin/kutup-ai-chat
COPY --from=web /src/web/dist /usr/local/share/kutup-ai-chat/web
COPY config.example.toml LICENSE THIRD-PARTY-LICENSES.txt /usr/share/doc/kutup-ai-chat/
USER 65532:65532
VOLUME /var/lib/kutup-ai-chat
EXPOSE 8090
ENTRYPOINT ["/usr/local/bin/kutup-ai-chat"]
CMD ["/etc/kutup-ai-chat/config.toml"]
