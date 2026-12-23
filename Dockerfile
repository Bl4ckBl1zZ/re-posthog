# syntax=docker/dockerfile:1@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
# The result holds one static binary and the CA certificates: no shell, no libc.
# Each platform builds natively; nothing here cross-compiles.

FROM --platform=$BUILDPLATFORM node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS web
WORKDIR /src/web
RUN npm install --global pnpm@12.30.1
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN --mount=type=cache,id=pnpm,target=/pnpm pnpm install --frozen-lockfile --store-dir /pnpm
COPY assets ../assets
COPY web ./
RUN pnpm build

FROM rust:1.100.1-alpine@sha256:1906bb6dd3d6de828a5b0707f06fb35c1f1de4e79c3bceb0193df54e7caa6d32 AS build
WORKDIR /src
ARG CARGO_BUILD_JOBS
# The memory allocator in the binary: as in .cargo/config.toml.
ENV JEMALLOC_SYS_WITH_MALLOC_CONF=narenas:2,dirty_decay_ms:500,muzzy_decay_ms:0
RUN apk add --no-cache make
# The dependencies alone, with empty crates, so that this layer is reused until a
# manifest changes. `-p` keeps features that only the tests need out of the binary.
COPY Cargo.toml Cargo.lock ./
COPY --parents crates/*/Cargo.toml tests/Cargo.toml ./
RUN for crate in crates/* tests; do mkdir "$crate/src" && touch "$crate/src/lib.rs"; done \
    && echo 'fn main() {}' > crates/api/src/main.rs \
    && cargo build --release --locked -p app-api --bin analytics \
    && rm -r crates
COPY migrations migrations
COPY docs/compat/migration docs/compat/migration
COPY crates crates
COPY --from=web /src/web/dist web/dist
# Cargo compares times, and the empty crates are newer than the real ones.
RUN find crates -type f -exec touch {} + \
    && cargo build --release --locked -p app-api --bin analytics \
    && mkdir -p /out/data /out/etc/ssl/certs \
    && cp target/release/analytics /out/ \
    && cp /etc/ssl/certs/ca-certificates.crt /out/etc/ssl/certs/ \
    && chown 65532:65532 /out/data

FROM scratch
COPY --from=build /out /
# A new volume mounted at /data takes over this owner.
USER 65532:65532
EXPOSE 8000
ENTRYPOINT ["/analytics"]
CMD ["serve"]
