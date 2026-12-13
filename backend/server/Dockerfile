# syntax=docker/dockerfile:1
# COPY --exclude needs Dockerfile syntax 1.19, newer than some Docker releases ship.
# Mindstream server, with the browser app it hosts.
#
# Built from the repository root, because the manifest names the client
# library in vendor/ that the tests use, and the app is built from the same
# checkout as the server:
#
#   docker build -t mindstream-server -f backend/server/Dockerfile .
#
# The `server-only` target leaves the app out, for test stacks that do not
# need it and should not wait for it:
#
#   docker build --target server-only -f backend/server/Dockerfile .
#
# What reaches the build is listed in Dockerfile.dockerignore next to this
# file.

FROM rust:1-slim-bookworm@sha256:2c3a22f0a5533ea2dd5a16627bc841228151faa2d4de2644ac9987e4a2f1f2fa AS build
WORKDIR /src/backend/server
# Only the tests compile the client library, but cargo reads its manifest to
# resolve the lockfile.
COPY vendor/etebase-rs /src/vendor/etebase-rs
COPY backend/server/Cargo.toml backend/server/Cargo.lock ./
COPY backend/server/migrations ./migrations
COPY backend/server/src ./src
# The binary alone leaves the stage. Dropping the rest in the same step keeps
# the layer CI caches small.
RUN cargo build --release --locked --bin mindstream-server \
 && mv target/release/mindstream-server /usr/local/bin/ \
 && rm -rf target /usr/local/cargo/registry

# `pnpm build:browser`, as docs/internal/browser-support.md describes it.
# On trixie: the SQLite shim needs a newer clang than bookworm's 14.
FROM rust:1-slim-trixie@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578 AS web
COPY --from=node:22-trixie-slim@sha256:f0960f8dc047f358e3fb428f36ccba21732194fa5f0cac849f401e63e62fb9e6 /usr/local/bin/node /usr/local/bin/node
COPY --from=node:22-trixie-slim@sha256:f0960f8dc047f358e3fb428f36ccba21732194fa5f0cac849f401e63e62fb9e6 /usr/local/lib/node_modules /usr/local/lib/node_modules
RUN apt-get update \
 && apt-get install -y --no-install-recommends clang lld llvm brotli \
 && rm -rf /var/lib/apt/lists/* \
 && ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
 && npm install -g pnpm@10.34.7 \
 && rustup target add wasm32-unknown-unknown \
 && cargo install wasm-bindgen-cli --version 0.2.126 --locked
WORKDIR /src
# Without the server's sources, so a change to them reuses this stage.
COPY --exclude=backend . .
# No git hooks to install, and the bundler needs more than Node's default heap.
ENV HUSKY=0 NODE_OPTIONS=--max-old-space-size=6144
# As above, only the app leaves the step, out of about 3 GB it writes.
RUN pnpm install --frozen-lockfile && pnpm build:browser \
 && mv .output/build /web \
 && cd / && rm -rf /src /root/.local/share/pnpm /root/.cache /usr/local/cargo/registry
# A brotli and a gzip copy beside each text file, which the server sends to
# browsers that take them: the first load shrinks to about a quarter.
RUN find /web -type f -size +1k \( -name '*.html' -o -name '*.js' -o -name '*.mjs' \
      -o -name '*.css' -o -name '*.json' -o -name '*.svg' -o -name '*.wasm' -o -name '*.txt' \
      -o -name '*.webmanifest' \) -print0 \
 | xargs -0 -P"$(nproc)" -n 16 sh -c 'for file; do gzip -9 -k "$file" && brotli -q 11 -k "$file" || exit 1; done' sh

# Pinned by digest so a rebuild builds what was reviewed. Refresh the pins
# when the base images move, and rebuild for their security updates.
FROM debian:bookworm-slim@sha256:7c7b2c966bc9ee8cedfeef67e0e279108992c77681fa595db4a9d65c06ccc587 AS server-only
RUN useradd --system --uid 10001 --no-create-home mindstream \
 && mkdir -p /data/blobs \
 && chown -R mindstream /data
COPY --from=build /usr/local/bin/mindstream-server /usr/local/bin/mindstream-server
COPY backend/server/THIRD-PARTY-NOTICES.txt /usr/share/doc/mindstream-server/THIRD-PARTY-NOTICES.txt
USER mindstream
ENV MINDSTREAM_LISTEN=0.0.0.0:3735
ENV MINDSTREAM_BLOB_DIR=/data/blobs
# glibc keeps a separate heap per thread and is slow to hand freed memory back.
# Two arenas keep a server that has just moved a large attachment from holding
# on to several times its size.
ENV MALLOC_ARENA_MAX=2
VOLUME /data
EXPOSE 3735
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD ["mindstream-server", "healthcheck"]
ENTRYPOINT ["mindstream-server"]

# The default target: the server and the app it serves, from one checkout.
FROM server-only
COPY --from=web /web /usr/share/mindstream-server/web
ENV MINDSTREAM_WEB_DIR=/usr/share/mindstream-server/web
