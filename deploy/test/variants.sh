#!/usr/bin/env bash
# Builds the image of this version, of a newer one with more migrations, and of one
# with a migration that fails: analytics:old, analytics:new and analytics:broken.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "${work:?}"' EXIT
build() { # name folder
  # shellcheck disable=SC2086
  docker build ${BUILD_OPTIONS:-} --progress plain --label job=rewrite -t "analytics:$1" "$2" > "$work/log" 2>&1 || { tail -40 "$work/log"; return 1; }
  echo "analytics:$1 after $SECONDS s, $(docker image inspect -f '{{.Size}}' "analytics:$1") bytes"
}
if ! docker image inspect analytics:old > /dev/null 2>&1; then build old .; fi
mkdir "$work/new"
tar -c --exclude=./target --exclude=node_modules --exclude=./web/dist Cargo.toml Cargo.lock Dockerfile .dockerignore clippy.toml rust-toolchain.toml \
  assets crates migrations docs/compat/migration tests/Cargo.toml web | tar -x -C "$work/new"
cat > "$work/new/migrations/postgres/0900_newer.sql" <<'END'
ALTER TABLE persons ADD COLUMN newer text NOT NULL DEFAULT 'x';
CREATE TABLE newer (id bigint PRIMARY KEY);
END
cat > "$work/new/migrations/clickhouse/0900_newer.sql" <<'END'
ALTER TABLE events ADD COLUMN IF NOT EXISTS newer String DEFAULT 'x';
END
python3 - "$work/new/crates/core/src/schema.rs" <<'END'
import re, sys
text = open(sys.argv[1]).read()
count = int(re.search(r"const CLICKHOUSE: \[\(&str, &str\); (\d+)\]", text).group(1))
text = text.replace(f"&str); {count}]", f"&str); {count + 1}]")
start = text.index("const CLICKHOUSE")
end = text.index("\n];", start)
text = text[:end] + '\n    ("0900_newer", include_str!("../../../migrations/clickhouse/0900_newer.sql")),' + text[end:]
open(sys.argv[1], "w").write(text)
END
build new "$work/new"
echo 'CREATE TABLE half (id bigint); ALTER TABLE persons ADD CONSTRAINT never CHECK (team_id < 0);' > "$work/new/migrations/postgres/0901_broken.sql"
build broken "$work/new"
