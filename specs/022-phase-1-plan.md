# Configuration as a product — phase 1: the store, the first editor, and serving from it

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A new deployment's metadata lives only in its own database: one deploy-time command creates the first release and names its editor, and the engine is served from it — no metadata directory anywhere.

**Architecture:** A `donat_config` schema (engine migration) holds releases, their documents and the current pointer. `donat config init --editor <role>` writes release 1 — `version.yaml`, `configuration.yaml` naming the editor, the default Postgres source — and makes it current. Import and export of directories are phase 7, for projects that already have files. Wherever a command accepts `--metadata-dir` today (`serve`, `validate`, `migrate --metadata-dir`), `--config-source database` instead materializes the current release into a private temporary directory and hands that to the existing loader, unchanged — every reader the loader has (templates, knowledge, upstream pins, `!include`, link refusal) keeps working without a second code path.

**Tech Stack:** Rust (tokio-postgres, sha2, tempfile), refinery migrations, the native conformance harness.

## Global Constraints

- Design: `specs/022-configuration-is-a-product.md`; decision: `knowledgebase/platform/decisions/010-*` (proposed). Phase 1 only — no applier, no swap, no editors' tools, no declared schema, no secrets table.
- No admin role, no runtime configuration surface: nothing in this phase is reachable from an HTTP route; `donat config` subcommands are deploy-time, like `migrate` and `auth`.
- The serving binary never runs DDL: `--config-source database` only reads `donat_config`. Phase 1 keeps one database role for every command, as today; separate serving, applier and data-change roles arrive with the applier (phase 3), when something other than a deploy-time command first writes `donat_config`.
- What `init` writes is ordinary v2 metadata: the same documents placed in a directory load with `load_metadata_dir`.
- Repo content in English. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` stay green.
- Conformance Postgres for this machine: `PG_URL=postgresql://postgres:postgres@127.0.0.1:15442/postgres`. Rebuild `cargo build -p donat-server --bin donat` before running conformance.

---

## File structure

| File | Responsibility |
|---|---|
| `migrations/V20261201120000__donat_config_store.sql` | `donat_config` schema: `release`, `release_document`, `current`, `journal` |
| `crates/server/src/config_store/mod.rs` | public API of the store: `Document`, `digest`, `init`, `current_release`, `materialize` |
| `crates/server/src/config_store/documents.rs` | documents → a private directory for the loader; path refusals (`..`, absolute); the set's digest |
| `crates/server/src/config_store/init.rs` | the documents of a first release |
| `crates/server/src/config_store/db.rs` | SQL against `donat_config` |
| `crates/server/src/main.rs` | `Config` subcommand (`init`, `show`); `--config-source` on `serve`, `validate`, `migrate` |
| `crates/conformance/tests/it/config_store.rs` + `mod` line + `POSTGRES_REFERENCE` entry | the contract: init once, serve from the database, the same schema as from a directory |
| `CLAUDE.md` | the commands table row |

---

### Task 1: The store's tables

**Files:**
- Create: `migrations/V20261201120000__donat_config_store.sql`
- Test: `crates/conformance/tests/it/config_store.rs` (new module; add `mod config_store;` to `crates/conformance/tests/it/main.rs` and `"config_store"` to `POSTGRES_REFERENCE` in `crates/conformance/src/lib.rs`)

**Interfaces:**
- Produces: tables `donat_config.release(number bigint PK, digest text, created_by text, created_at timestamptz)` — the digest is not unique (publishing an earlier release again repeats it) and there is no status column: which release is current is `current`'s alone, `donat_config.release_document(release bigint FK, path text, content text, PK(release, path))`, `donat_config.current(singleton boolean PK default true check (singleton), release bigint FK)`, `donat_config.journal(id bigserial, at timestamptz, actor text, action text, release bigint)`.

- [ ] **Step 1: Write the failing test** — a suite `.with_migrations()` then `SELECT to_regclass('donat_config.release') IS NOT NULL, to_regclass('donat_config.current') IS NOT NULL`; both true. And, with release 1 present, `INSERT INTO donat_config.current (singleton, release) VALUES (false, 1)` fails with a check violation (one current, ever) — a `NULL` release would fail on `NOT NULL` first and prove nothing about the singleton.
- [ ] **Step 2: Run it** — `cargo test -p donat-conformance --test it config_store::` → FAIL (relation does not exist).
- [ ] **Step 3: Write the migration**

```sql
-- Where a deployment's declarations live when they are not files
-- (knowledgebase/platform/decisions/010). Phase 1: releases and the current
-- pointer, written only by deploy-time `donat config` commands.
CREATE SCHEMA donat_config;

CREATE TABLE donat_config.release (
    number     bigserial PRIMARY KEY,
    digest     text NOT NULL,
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE donat_config.release_document (
    release bigint NOT NULL REFERENCES donat_config.release (number),
    path    text NOT NULL CHECK (path ~ '^[^/]+(/[^/]+)*$' AND path !~ '(^|/)\.\.?(/|$)'),
    content text NOT NULL,
    PRIMARY KEY (release, path)
);

CREATE TABLE donat_config.current (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    release   bigint NOT NULL REFERENCES donat_config.release (number)
);

CREATE TABLE donat_config.journal (
    id      bigserial PRIMARY KEY,
    at      timestamptz NOT NULL DEFAULT now(),
    actor   text NOT NULL,
    action  text NOT NULL CHECK (action IN ('initialized')),
    release bigint REFERENCES donat_config.release (number)
);
```

- [ ] **Step 4: Run it** — `cargo build -p donat-server --bin donat && cargo test -p donat-conformance --test it config_store::` → PASS.
- [ ] **Step 5: Commit** — `git commit -m "The engine keeps a deployment's releases in its own database"`.

### Task 2: Documents to a directory the loader reads

**Files:**
- Create: `crates/server/src/config_store/mod.rs`, `crates/server/src/config_store/documents.rs`; add `pub mod config_store;` to `crates/server/src/lib.rs`; no new dependency: `PrivateDir` (a 0700 directory removed on drop) replaces `tempfile`, which the workspace does not have
- Test: unit tests in `documents.rs`

**Interfaces:**
- Produces:
  - `pub struct Document { pub path: String, pub content: String }` (`Clone, Debug, PartialEq, Eq`)
  - `pub fn write_dir(dir: &Path, documents: &[Document]) -> anyhow::Result<()>` — refuses an absolute path or any component that is not `Component::Normal` ("outside the configuration"); creates parents; files mode 0600.
  - `pub fn digest(documents: &[Document]) -> String` — `sha256:` + hex of `path \0 content \0` over the set sorted by path.

- [ ] **Step 1: Write the failing tests** — `write_dir` places `databases/default/tables/tables.yaml` and `version.yaml` where `load_metadata_dir` finds them (load succeeds); `../escape.yaml`, `/etc/passwd`, `a/../../b` are refused with "outside"; `digest` is the same for the set in any order and differs when one byte of content changes.
- [ ] **Step 2: Run** — `cargo test -p donat-server config_store::` → FAIL (module missing).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** — `"A release's documents become a directory the loader reads, and never a path outside it"`.

### Task 3: `donat config init` — the first release and its editor

**Files:**
- Create: `crates/server/src/config_store/init.rs`, `crates/server/src/config_store/db.rs`
- Modify: `crates/server/src/main.rs` (`Config(ConfigCommand)`: `Init { editor: String, source: String (default "default"), actor: String (default "deploy") }`, `Show`)
- Test: unit test in `init.rs`; `crates/conformance/tests/it/config_store.rs`

**Interfaces:**
- Consumes: `Document`, `digest`, `write_dir` (Task 2); tables (Task 1).
- Produces:
  - `pub fn first_release(editor: &str, source: &str) -> Vec<Document>` — `version.yaml` (`version: 3`), `configuration.yaml` (`editors: [<editor>]`), `permissions.yaml` (`unbounded_permissions: declared`), `databases/databases.yaml` (one Postgres source `<source>` whose URL is `from_env: DONAT_DATABASE_URL`), `databases/<source>/tables/tables.yaml` (`[]`). `editor` must be a role name (`[a-z][a-z0-9_]*`).
  - `pub async fn init(database_url: &str, documents: &[Document], actor: &str) -> anyhow::Result<Initialized>`; `pub enum Initialized { Created(i64), AlreadyCurrent(i64) }` — one transaction, `LOCK TABLE donat_config.current`: when a current release exists, nothing is written and its number is returned; otherwise release 1 + documents + current + journal `initialized`.
  - `pub async fn current_release(database_url: &str) -> anyhow::Result<Option<(i64, String, Vec<Document>)>>` (number, digest, documents).
  - CLI: `donat config init --editor <role>` prints `release <n> is current (created|already current)`; `donat config show` prints number, digest, document count, editors.
  - `configuration.yaml` is read by `config_store::editors` (`deny_unknown_fields`); the metadata loader reads only the files it knows, so it ignores this one until phase 2 gives `editors` a meaning.

- [ ] **Step 1: Write the failing tests**
  - unit: the documents of `first_release("owner", "default")`, written by `write_dir`, load with `load_metadata_dir`; `first_release("Owner; drop", …)` is refused.
  - conformance: `init --editor owner` on a migrated suite database creates release 1 and prints `created`; a second `init` prints `already current` and leaves one release; `show` names `owner`.
- [ ] **Step 2: Run** — `cargo build -p donat-server --bin donat && cargo test -p donat-conformance --test it config_store::` → FAIL.
- [ ] **Step 3: Implement**, following `AuthCommand`'s deploy-time shape in `main.rs` (`DONAT_DATABASE_URL`).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** — `"A deployment's first release is created in its database, naming its editor"`.

### Task 4: Serving, validating and migrating from the current release

**Files:**
- Modify: `crates/server/src/config_store/mod.rs` (add `materialize`), `crates/server/src/main.rs` (`--config-source <dir|database>` on `serve`, `validate`, `migrate`; env `DONAT_CONFIG_SOURCE`)
- Test: `crates/conformance/tests/it/config_store.rs`

**Interfaces:**
- Consumes: `current_release` (Task 3), `write_dir` (Task 2).
- Produces: `pub async fn materialize(database_url: &str) -> anyhow::Result<(i64, tempfile::TempDir)>` — the current release written into a fresh directory with mode 0700, kept for the process's life; with no current release: "no current release: run `donat config init --editor <role>` first". `--config-source database` replaces `--metadata-dir` with that directory before any existing code runs; giving both is refused.

- [ ] **Step 1: Write the failing conformance cases**
  - A suite after `init`, served with `DONAT_CONFIG_SOURCE=database`, answers `/healthz` and logs `serving release 1`.
  - **Same schema from either place:** the test writes petshop's metadata files as release rows directly (a helper in the test module walks `examples/petshop/metadata` and inserts `release`, `release_document`, `current` with SQL — the test's own setup, not a product path; import is phase 7); a suite serving that release and a suite serving the directory return equal `__schema` JSON for roles `customer` and `staff`.
  - `validate --config-source database` exits 0 for that release.
  - `migrate --config-source database` reconciles petshop's processes (`donat.process_definition_versions` has its active revisions).
  - Serving with `DONAT_CONFIG_SOURCE=database` and no release exits non-zero with the message above.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** — resolve the source once at the top of each command; log `serving release <n> (<digest>)`.
- [ ] **Step 4: Run** the module, then `make conformance` → PASS.
- [ ] **Step 5: Commit** — `"A deployment is served, validated and migrated from its current release"`.

### Task 5: Say it where people look

**Files:**
- Modify: `CLAUDE.md` (Commands table: `donat config init/show`, `--config-source database`), `specs/022-configuration-is-a-product.md` (phase 1 marked built, and the materialize decision: phase 1 keeps the directory loader by writing the release to a private temporary directory)

- [ ] **Step 1:** Edit both; run `make gate` with the PR body to see what the change gate asks.
- [ ] **Step 2:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `make conformance`, `make conformance-system`.
- [ ] **Step 3: Commit** — `"Say how a deployment is served from its own database"`.

---

## Self-review

- Every phase-1 item in spec 022 (store, first editor, boot from the database, petshop equivalence) has a task; editors' tools, the applier, declared schema, secrets and import/export are later phases.
- Names used across tasks: `Document`, `write_dir`, `digest`, `first_release`, `init`, `Initialized`, `current_release`, `materialize` — consistent.
- No HTTP surface is added; the serving process only reads `donat_config`.
