#!/bin/sh
# Regenerates web/public/THIRD-PARTY-LICENSES.txt (the licence texts of the Rust crates in the
# binary and of the packages in the frontend build). Run it after changing dependencies.
#
# Needs: cargo-about (`cargo install --locked --features cli cargo-about`), Node.js, pnpm, and
# `pnpm -C web install --frozen-lockfile` done before.
set -eu
cd "$(dirname "$0")/.."
rust=$(mktemp)
trap 'rm -f "$rust"' EXIT
cargo about generate --locked --fail about.hbs -o "$rust"
node web/scripts/third-party-licenses.mjs "$rust" web/public/THIRD-PARTY-LICENSES.txt
