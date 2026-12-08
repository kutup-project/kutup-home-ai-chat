# The published images, made from the files scripts/build-dist.sh left in dist/<arch>/ for each
# architecture (no compiling here, so every platform builds in seconds):
#
#   docker buildx build -f deploy/release.Dockerfile --platform linux/amd64,linux/arm64 .
#
# The same layout as the Dockerfile at the top of the repository, which builds from source:
# distroless, unprivileged (65532), /etc/kutup-ai-chat/config.toml, /var/lib/kutup-ai-chat.

FROM --platform=$BUILDPLATFORM alpine:3 AS dirs
RUN install -d -m 700 -o 65532 -g 65532 /out/var/lib/kutup-ai-chat

FROM gcr.io/distroless/static-debian13:nonroot
ARG TARGETARCH
COPY --from=dirs --chown=65532:65532 --chmod=700 /out/var/lib/kutup-ai-chat /var/lib/kutup-ai-chat
COPY --chmod=755 dist/${TARGETARCH}/kutup-ai-chat /usr/local/bin/kutup-ai-chat
COPY dist/${TARGETARCH}/web /usr/local/share/kutup-ai-chat/web
COPY dist/${TARGETARCH}/config.example.toml dist/${TARGETARCH}/LICENSE dist/${TARGETARCH}/THIRD-PARTY-LICENSES.txt /usr/share/doc/kutup-ai-chat/
USER 65532:65532
VOLUME /var/lib/kutup-ai-chat
EXPOSE 8090
ENTRYPOINT ["/usr/local/bin/kutup-ai-chat"]
CMD ["/etc/kutup-ai-chat/config.toml"]
