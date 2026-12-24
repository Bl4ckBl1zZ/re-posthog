# syntax=docker/dockerfile:1@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
# The result holds one static binary, the CA certificates and NOTICE: no shell, no libc.
# The compilers always run on the platform of this machine, and xx makes them build for
# the other one, so nothing here is emulated. tools/release builds both.
FROM --platform=$BUILDPLATFORM tonistiigi/xx:1.10.0@sha256:40fe21f44bb8cddf1eb1226db190d0a984118f62ee02a91b77d99448d28264a6 AS xx

FROM --platform=$BUILDPLATFORM node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS web
WORKDIR /src/web
RUN npm install --global pnpm@12.30.1
COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN --mount=type=cache,id=pnpm,target=/pnpm pnpm install --frozen-lockfile --store-dir /pnpm
COPY assets ../assets
COPY web ./
RUN pnpm build

FROM --platform=$BUILDPLATFORM rust:1.100.1-alpine@sha256:1906bb6dd3d6de828a5b0707f06fb35c1f1de4e79c3bceb0193df54e7caa6d32 AS toolchain
WORKDIR /src
# The memory allocator in the binary: as in .cargo/config.toml.
ENV JEMALLOC_SYS_WITH_MALLOC_CONF=narenas:2,dirty_decay_ms:500,muzzy_decay_ms:0
COPY --from=xx / /
RUN apk add --no-cache clang lld llvm make
ARG TARGETPLATFORM
RUN xx-apk add --no-cache musl-dev gcc && xx-cargo --setup-target-triple

# Where addresses are, for countries and cities: DB-IP City Lite, CC BY 4.0, see NOTICE.
# A new one comes each month, and the maker keeps only the last two: `tools/release
# --places` puts the newest here. What was downloaded once stays in the cache of the builder.
FROM --platform=$BUILDPLATFORM alpine:3.24@sha256:f59abe656b692d901e184be3445e084786602108599d2a51d229c0f5a48c71bf AS places
# 125 MB, so only with PLACES=yes, which is for releases.
ARG PLACES=no
ARG PLACES_MONTH=2026-12
ARG PLACES_SHA256=9d04994aff5295a26485012de9ef78510b62d2855f23b770f6934235afc12ae4
RUN --mount=type=cache,id=places,target=/cache set -e; \
    if [ "$PLACES" != yes ]; then touch /places.mmdb; exit; fi; \
    file=/cache/$PLACES_SHA256; \
    if ! echo "$PLACES_SHA256  $file" | sha256sum -c -s 2> /dev/null; then \
      wget -qO "$file.new" "https://download.db-ip.com/free/dbip-city-lite-$PLACES_MONTH.mmdb.gz" \
        || { echo "ERROR: the places of $PLACES_MONTH are not offered any more. Run: tools/release --places" >&2; exit 1; }; \
      echo "$PLACES_SHA256  $file.new" | sha256sum -c; \
      mv "$file.new" "$file"; \
    fi; \
    gunzip -c "$file" > /places.mmdb

FROM toolchain AS build
ARG CARGO_BUILD_JOBS
# The dependencies alone, with empty crates, so that this layer is reused until a
# manifest changes. `-p` keeps features that only the tests need out of the binary.
COPY Cargo.toml Cargo.lock ./
COPY --parents crates/*/Cargo.toml tests/Cargo.toml ./
RUN for crate in crates/* tests; do mkdir "$crate/src" && touch "$crate/src/lib.rs"; done \
    # Tests that a manifest names must be there too.
    && for manifest in crates/*/Cargo.toml; do sed -n '/^\[\[test\]\]/,/^$/s/^name = "\(.*\)"/\1/p' "$manifest" \
      | while read -r name; do mkdir -p "${manifest%/*}/tests" && touch "${manifest%/*}/tests/$name.rs"; done; done \
    && echo 'fn main() {}' > crates/api/src/main.rs \
    && xx-cargo build --release --locked -p app-api --bin analytics \
    && rm -r crates
COPY migrations migrations
COPY docs/compat/migration docs/compat/migration
COPY crates crates
COPY web/src/features/insights/lost-looks.json web/src/features/insights/
COPY --from=web /src/web/dist web/dist
COPY --from=places /places.mmdb /places.mmdb
COPY NOTICE /out/NOTICE
# Cargo compares times, and the empty crates are newer than the real ones.
RUN find crates -type f -exec touch {} + \
    && if [ -s /places.mmdb ]; then export GEOIP_FILE=/places.mmdb; fi \
    && xx-cargo build --release --locked -p app-api --bin analytics \
    && xx-verify --static "target/$(xx-cargo --print-target-triple)/release/analytics" \
    && mkdir -p /out/data /out/etc/ssl/certs \
    && cp "target/$(xx-cargo --print-target-triple)/release/analytics" /out/ \
    && cp /etc/ssl/certs/ca-certificates.crt /out/etc/ssl/certs/ \
    && chown 65532:65532 /out/data \
    # Or the cache of GitHub gets it with each build, and has no room for what is used again.
    && rm -rf target

FROM scratch
COPY --from=build /out /
# A new volume mounted at /data takes over this owner.
USER 65532:65532
# In GET /_health and at the start of the log.
ARG COMMIT=unknown
ENV ANALYTICS_COMMIT=$COMMIT
ARG PLACES=no
LABEL places=$PLACES
EXPOSE 8000
ENTRYPOINT ["/analytics"]
CMD ["serve"]
