#!/usr/bin/env bash
# A stand for the end-to-end cases, without containers to build.
#
#   e2e/stack.sh up             # the default deployment: password only, registration closed
#   e2e/stack.sh up open        # the same with registration and recovery open and a provider named
#   e2e/stack.sh up open agent  # the same, with the agent features beside it (what the screenshots walk)
#   e2e/stack.sh up open release  # the default deployment served from a release in its database, operator its editor
#   e2e/stack.sh down
#
# It is what `make up` gives the suite, assembled from parts already on this
# machine: a database in the Postgres the conformance harness uses, the
# engine's own migrations, the operator the cases sign in as, and a debug
# build of the engine serving this panel's `dist/` and the default
# deployment's metadata. Faster than building the image, and it works where
# the object store's image cannot be pulled — nothing here uploads a file.
#
# `agent` serves e2e/metadata instead: the default deployment and the MCP pet
# shop (examples/petshop-mcp) composed unchanged, so the agent screens have
# rules, examples, memory, cubes and a sale that waits for a manager to show.
# It migrates the shop's tables, gives them three weeks of orders
# (e2e/seed.sql), and creates two members of staff and a manager beside the
# operator, with the same password: staff@example.com, sam@example.com,
# manager@example.com. It is a shape of its own because the shop's mcp.yaml
# is a publication list: composed in, it publishes the operator no MCP tool,
# where the default deployment's generic tools are what the connecting case
# opens /mcp with.
#
# `release` keeps the default deployment's metadata in the database instead
# (ADR platform/010): the directory is stored as release 1 with a
# configuration.yaml naming `operator` its editor — the test's own import,
# since importing a directory is not a product command yet — and the engine
# serves with DONAT_CONFIG_SOURCE=database, so the Configuration settings
# screen has editors and a draft to show.
#
# The two shapes exist because a deployment either offers registration,
# recovery and a provider or it does not, and the cases about each are skipped
# on the other.
# Running the suite once against each runs every case.
#
#   PG_URL        the Postgres to create the database in
#                 (default postgresql://postgres:postgres@127.0.0.1:15432/postgres)
#   PG_CONTAINER  the container that Postgres runs in, for a machine with no
#                 `psql` of its own: the database is then created through it
#   DONAT_BIN     the engine (default <repository>/target/debug/donat)
#   E2E_DATABASE  the database it creates, drops and recreates (default e2e_donat)
#   E2E_PORT      the port the engine serves the panel on (default 5180)
#
# Two sessions on one machine sharing one Postgres must each pick their own
# E2E_DATABASE and E2E_PORT: `up` drops its database with (force) and `down`
# stops the engine its pid file names, so a shared name stops the other
# session's stand. The pid file and the log are named by the port.
#
# Then:  PANEL_URL=http://localhost:5180 PANEL_PASSWORD=e2e-operator-passphrase-2026 npm run e2e
set -euo pipefail

here="$(cd "$(dirname "$0")/.." && pwd)"
root="$(cd "$here/../.." && pwd)"
admin="${PG_URL:-postgresql://postgres:postgres@127.0.0.1:15432/postgres}"
engine="${DONAT_BIN:-$root/target/debug/donat}"
database="${E2E_DATABASE:-e2e_donat}"
# Pasted into SQL as an identifier and into a URL, so a plain lower-case name.
case "$database" in
  *[!a-z0-9_]* | "") echo "E2E_DATABASE must be lower-case letters, digits and underscores: $database" >&2; exit 1 ;;
esac
url="${admin%/*}/$database"
port="${E2E_PORT:-5180}"
pidfile="${TMPDIR:-/tmp}/donat-e2e-engine-$port.pid"
log="${TMPDIR:-/tmp}/donat-e2e-engine-$port.log"
password="e2e-operator-passphrase-2026"

# One statement against the admin database, through whichever `psql` there is.
sql() {
  if command -v psql >/dev/null 2>&1; then
    psql "$admin" -q -v ON_ERROR_STOP=1 -c "$1"
  elif [ -n "${PG_CONTAINER:-}" ]; then
    docker exec "$PG_CONTAINER" psql -U postgres -q -v ON_ERROR_STOP=1 -c "$1"
  else
    echo "no psql on this machine: install it, or name the Postgres container in PG_CONTAINER" >&2
    return 1
  fi
}

# A file of statements against the stand's own database.
seed() {
  if command -v psql >/dev/null 2>&1; then
    psql "$url" -q -v ON_ERROR_STOP=1 -f "$1"
  elif [ -n "${PG_CONTAINER:-}" ]; then
    docker exec -i "$PG_CONTAINER" psql -U postgres -d "$database" -q -v ON_ERROR_STOP=1 <"$1"
  else
    echo "no psql on this machine: install it, or name the Postgres container in PG_CONTAINER" >&2
    return 1
  fi
}

down() {
  # The pid file before it was named by the port, for a stand an older copy
  # of this script started on the default port.
  local legacy="${TMPDIR:-/tmp}/donat-e2e-engine.pid"
  for file in "$pidfile" "$pidfile.apply" $([ "$port" = 5180 ] && echo "$legacy"); do
    if [ -f "$file" ]; then
      kill "$(cat "$file")" 2>/dev/null || true
      rm -f "$file"
    fi
  done
  # The port is released a moment after the process is asked to stop; the next
  # `up` must not find it still held — nor answer its health check from an
  # engine this script did not start.
  for _ in $(seq 1 40); do
    (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null || return 0
    sleep 0.25
  done
  echo "port $port is still held by a process this script did not start; pick another E2E_PORT" >&2
  return 1
}

case "${1:-}" in
  up)
    [ -x "$engine" ] || { echo "no engine at $engine — cargo build -p donat-server --bin donat" >&2; exit 1; }
    [ -f "$here/dist/index.html" ] || { echo "no built panel — npm run build" >&2; exit 1; }
    down
    sql "drop database if exists $database with (force)" 2>/dev/null
    sql "create database $database"
    DONAT_DATABASE_URL="$url" "$engine" migrate --migrations-dir "$root/migrations" >/dev/null
    metadata="$root/deploy/metadata"
    people=(operator@example.com:operator)
    if [ "${2:-}" = "agent" ] || [ "${3:-}" = "agent" ]; then
      metadata="$here/e2e/metadata"
      # The pet shop's tables, after the engine's own: what the agent screens read.
      DONAT_DATABASE_URL="$url" "$engine" migrate --migrations-dir "$root/examples/petshop-mcp/migrations" >/dev/null
      seed "$here/e2e/seed.sql" >/dev/null
      people+=(staff@example.com:staff sam@example.com:staff manager@example.com:manager)
    fi
    for person in "${people[@]}"; do
      DONAT_DATABASE_URL="$url" "$engine" auth user --email "${person%%:*}" --role "${person#*:}" >/dev/null
      # The stand's own people keep the password it gives them: without the
      # flag the engine marks it as one somebody else knows, and the first
      # session is good for nothing but changing it.
      printf '%s\n' "$password" \
        | DONAT_DATABASE_URL="$url" "$engine" auth set-password --email "${person%%:*}" --no-change-required >/dev/null
    done
    # Somebody whose first password an operator typed, and who must choose
    # their own before the panel lets them in: the forced-change case.
    DONAT_DATABASE_URL="$url" "$engine" auth user --email firstday@example.com --role operator >/dev/null
    printf '%s\n' "$password" \
      | DONAT_DATABASE_URL="$url" "$engine" auth set-password --email firstday@example.com >/dev/null

    source_env=(DONAT_METADATA_DIR="$metadata")
    if [ "${2:-}" = "release" ] || [ "${3:-}" = "release" ]; then
      release_sql="${TMPDIR:-/tmp}/donat-e2e-release-$port.sql"
      python3 -I - "$metadata" >"$release_sql" <<'PY'
import os, sys
root = sys.argv[1]
def quoted(text):
    assert "$release$" not in text
    return "$release$" + text + "$release$"
print("insert into donat_config.release (digest, created_by, state) values ('e2e', 'e2e', 'applied');")
documents = []
for folder, _, files in os.walk(root):
    for name in files:
        path = os.path.join(folder, name)
        documents.append((os.path.relpath(path, root), open(path).read()))
documents.append(("configuration.yaml", "editors:\n- operator\n"))
for path, content in sorted(documents):
    print(f"insert into donat_config.release_document (release, path, content) values (1, {quoted(path)}, {quoted(content)});")
print("insert into donat_config.current (release) values (1);")
PY
      seed "$release_sql" >/dev/null
      # A sealing key, so the editors can keep secrets (a test value).
      source_env=(DONAT_CONFIG_SOURCE=database DONAT_DATABASE_URL="$url" DONAT_CREDENTIAL_KEY=MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY=)
    fi

    extra=()
    if [ "${2:-}" = "open" ]; then
      # The provider's addresses are never reached: the cases about it only
      # check that the sign-in screen offers it and leads to the engine.
      extra=(
        DONAT_AUTH_PASSWORD=true
        DONAT_AUTH_SIGNUP_ROLE=operator
        # Nothing here delivers the link; the case reads it the way an
        # operator would, off the invitations the role may see.
        DONAT_AUTH_RECOVERY=true
        DONAT_SSO_GENERIC_CLIENT_ID=e2e-client
        "DONAT_SSO_GENERIC_DISPLAY_NAME=Company SSO"
        DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT=https://idp.example.test/authorize
        DONAT_SSO_GENERIC_TOKEN_ENDPOINT=https://idp.example.test/token
        DONAT_SSO_GENERIC_USERINFO_ENDPOINT=https://idp.example.test/userinfo
      )
    fi
    # A clean environment: whatever this shell has configured for another
    # engine must not reach this one. The applier, when there is one, gets
    # the same environment as `serve`: it decides what `serve` will serve.
    # Only ever run in the background: it `exec`s, so `$!` is the engine.
    engine_env() {
      exec env -i PATH="$PATH" HOME="$HOME" \
        "${source_env[@]}" \
        DONAT_PORT="$port" \
        DONAT_GRAPHQL_DATABASE_URL="$url" \
        DONAT_AUTH_PUBLIC_URL="http://localhost:$port" \
        DONAT_AUTH_SESSION_KEY="e2e-session-signing-key-0123456789abcdef0123" \
        DONAT_S3_KEY=e2e-key DONAT_S3_SECRET=e2e-secret \
        DONAT_FILE_SIGNING_SECRET=e2e-file-signing-secret \
        DONAT_UI_DIR="$here/dist" \
        "${extra[@]}" \
        "$engine" "$@"
    }
    engine_env serve >"$log" 2>&1 &
    echo $! >"$pidfile"
    if [ "${source_env[0]}" = DONAT_CONFIG_SOURCE=database ]; then
      # Beside `serve`, the applier that decides what editors publish.
      engine_env apply >"$log.apply" 2>&1 &
      echo $! >"$pidfile.apply"
    fi
    for _ in $(seq 1 120); do
      if curl -sf "http://localhost:$port/healthz" >/dev/null; then
        echo "panel at http://localhost:$port — operator@example.com / $password"
        exit 0
      fi
      kill -0 "$(cat "$pidfile")" 2>/dev/null || { echo "the engine exited; see $log" >&2; exit 1; }
      sleep 0.5
    done
    echo "the engine did not come up; see $log" >&2
    exit 1
    ;;
  down)
    down
    sql "drop database if exists $database with (force)" 2>/dev/null || true
    ;;
  *)
    sed -n '2,38p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
