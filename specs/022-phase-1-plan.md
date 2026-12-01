# Configuration as a product — phase 1: the store and booting from it

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A deployment's metadata can live in its own database as a release, be imported from and exported to a directory, and be served from there — with nothing else changed.

**Architecture:** A `donat_config` schema (engine migration) holds documents, releases and the current pointer. `donat config import` freezes a metadata directory into a release and makes it current; `donat config export` writes the current release back. Wherever a command accepts `--metadata-dir` today (`serve`, `validate`, `migrate --metadata-dir`), `--config-source database` instead materializes the current release into a private temporary directory and hands that to the existing loader, unchanged — every reader the loader has (templates, knowledge, upstream pins, `!include`, link refusal) keeps working without a second code path.

**Tech Stack:** Rust (tokio-postgres, sha2, tempfile), refinery migrations, the native conformance harness.

## Global Constraints

- Design: `specs/022-configuration-is-a-product.md`; decision: `knowledgebase/platform/decisions/010-*` (proposed). Phase 1 only — no applier, no swap, no editors' tools, no declared schema, no secrets table.
- No admin role, no runtime configuration surface: nothing in this phase is reachable from an HTTP route; `donat config` subcommands are deploy-time, like `migrate` and `auth`.
- The serving binary never runs DDL: `--config-source database` only reads `donat_config`.
- Exported v2 metadata must load without conversion: a directory → import → export round-trip is byte-identical for every file.
- Repo content in English. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` stay green.
- Conformance Postgres for this machine: `PG_URL=postgresql://postgres:postgres@127.0.0.1:15442/postgres`. Rebuild `cargo build -p donat-server --bin donat` before running conformance.

---

## File structure

| File | Responsibility |
|---|---|
| `migrations/V20261201120000__donat_config_store.sql` | `donat_config` schema: `release`, `release_document`, `current`, `journal` |
| `crates/server/src/config_store/mod.rs` | public API of the store: `Document`, `digest`, `import`, `current_release`, `materialize` |
| `crates/server/src/config_store/documents.rs` | directory ↔ documents: walk, relative paths, refusals (links, non-UTF-8, `..`, absolute) |
| `crates/server/src/config_store/db.rs` | SQL against `donat_config` |
| `crates/server/src/main.rs` | `Config` subcommand (`import`, `export`, `show`); `--config-source` on `serve`, `validate`, `migrate` |
| `crates/conformance/tests/it/config_store.rs` + `mod` line + `POSTGRES_REFERENCE` entry | the contract: import, idempotence, export round-trip, serving the same schema from the database |
| `CLAUDE.md` | the commands table row |

---

### Task 1: The store's tables

**Files:**
- Create: `migrations/V20261201120000__donat_config_store.sql`
- Test: `crates/conformance/tests/it/config_store.rs` (new module; add `mod config_store;` to `crates/conformance/tests/it/main.rs` and `"config_store"` to `POSTGRES_REFERENCE` in `crates/conformance/src/lib.rs`)

**Interfaces:**
- Produces: tables `donat_config.release(number bigint PK, digest text unique, status text, created_by text, created_at timestamptz)`, `donat_config.release_document(release bigint FK, path text, content text, PK(release, path))`, `donat_config.current(singleton boolean PK default true check (singleton), release bigint FK)`, `donat_config.journal(id bigserial, at timestamptz, actor text, action text, release bigint)`.

- [ ] **Step 1: Write the failing test** — a suite `.with_migrations()` then `SELECT to_regclass('donat_config.release') IS NOT NULL, to_regclass('donat_config.current') IS NOT NULL`; both true. And `INSERT INTO donat_config.current (singleton, release) VALUES (false, NULL)` fails with a check violation (one current, ever).
- [ ] **Step 2: Run it** — `cargo test -p donat-conformance --test it config_store::` → FAIL (relation does not exist).
- [ ] **Step 3: Write the migration**

```sql
-- Where a deployment's declarations live when they are not files
-- (knowledgebase/platform/decisions/010). Phase 1: releases and the current
-- pointer, written only by deploy-time `donat config` commands.
CREATE SCHEMA donat_config;

CREATE TABLE donat_config.release (
    number     bigserial PRIMARY KEY,
    digest     text NOT NULL UNIQUE,
    status     text NOT NULL DEFAULT 'current'
               CHECK (status IN ('current', 'superseded')),
    created_by text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE donat_config.release_document (
    release bigint NOT NULL REFERENCES donat_config.release (number),
    path    text NOT NULL CHECK (path !~ '(^/|(^|/)\.\.(/|$))'),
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
    action  text NOT NULL CHECK (action IN ('imported', 'reimported_unchanged')),
    release bigint REFERENCES donat_config.release (number)
);
```

- [ ] **Step 4: Run it** — `cargo build -p donat-server --bin donat && cargo test -p donat-conformance --test it config_store::` → PASS.
- [ ] **Step 5: Commit** — `git commit -m "The engine keeps a deployment's releases in its own database"`.

### Task 2: A directory as documents, and back

**Files:**
- Create: `crates/server/src/config_store/mod.rs`, `crates/server/src/config_store/documents.rs`; add `pub mod config_store;` to `crates/server/src/lib.rs`
- Test: unit tests in `documents.rs`

**Interfaces:**
- Produces:
  - `pub struct Document { pub path: String, pub content: String }`
  - `pub fn read_dir(dir: &Path) -> anyhow::Result<Vec<Document>>` — every regular file under `dir`, sorted by `path`, `/`-separated relative paths; refuses a symbolic link, a non-UTF-8 file, a file over 1 MiB, more than 5 000 files.
  - `pub fn write_dir(dir: &Path, documents: &[Document]) -> anyhow::Result<()>` — refuses an absolute path or a `..` component; creates parent directories; files mode 0600.
  - `pub fn digest(documents: &[Document]) -> String` — `sha256:` + hex of `path \0 content \0` over the sorted set.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn a_directory_round_trips_byte_for_byte() {
    let src = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(src.path().join("databases/default/tables")).unwrap();
    std::fs::write(src.path().join("version.yaml"), "version: 3\n").unwrap();
    std::fs::write(src.path().join("databases/default/tables/tables.yaml"), "[]\n").unwrap();
    let documents = read_dir(src.path()).unwrap();
    assert_eq!(documents.iter().map(|d| d.path.as_str()).collect::<Vec<_>>(),
               ["databases/default/tables/tables.yaml", "version.yaml"]);
    let out = tempfile::tempdir().unwrap();
    write_dir(out.path(), &documents).unwrap();
    assert_eq!(read_dir(out.path()).unwrap(), documents);
}

#[test]
fn a_path_out_of_the_directory_is_refused() {
    let out = tempfile::tempdir().unwrap();
    for path in ["../escape.yaml", "/etc/passwd", "a/../../b"] {
        let error = write_dir(out.path(), &[Document { path: path.into(), content: String::new() }]).unwrap_err();
        assert!(error.to_string().contains("outside"), "{path}: {error}");
    }
}

#[test]
fn a_link_is_refused_when_reading() {
    let src = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("/etc/hostname", src.path().join("x.yaml")).unwrap();
    assert!(read_dir(src.path()).unwrap_err().to_string().contains("link"));
}

#[test]
fn the_digest_names_the_set_not_the_order_it_was_read_in() {
    let a = vec![Document { path: "a".into(), content: "1".into() }, Document { path: "b".into(), content: "2".into() }];
    let mut b = a.clone();
    b.reverse();
    assert_eq!(digest(&a), digest(&b));
    assert_ne!(digest(&a), digest(&[Document { path: "a".into(), content: "2".into() }]));
}
```

- [ ] **Step 2: Run** — `cargo test -p donat-server config_store::` → FAIL (module missing).
- [ ] **Step 3: Implement** `read_dir` (walk with `std::fs::symlink_metadata`, refuse `file_type().is_symlink()`), `write_dir` (validate with `Path::components()`: only `Component::Normal`), `digest` (sort a copy by path, `sha2::Sha256`).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** — `"A metadata directory reads as documents and writes back byte for byte"`.

### Task 3: `donat config import` and `export`

**Files:**
- Create: `crates/server/src/config_store/db.rs`
- Modify: `crates/server/src/main.rs` (new `Config(ConfigCommand)` with `Import { metadata_dir, actor }`, `Export { out }`, `Show`)
- Test: `crates/conformance/tests/it/config_store.rs`

**Interfaces:**
- Consumes: `read_dir`, `write_dir`, `digest` (Task 2); tables (Task 1).
- Produces:
  - `pub async fn import(database_url: &str, documents: &[Document], actor: &str) -> anyhow::Result<Imported>` where `pub enum Imported { New(i64), Unchanged(i64) }` — one transaction: if a release with this digest exists, make it current if it is not and journal `reimported_unchanged`; else insert release + documents, supersede the previous current, set `current`, journal `imported`. `SELECT … FOR UPDATE` on `current` serializes concurrent imports.
  - `pub async fn current_release(database_url: &str) -> anyhow::Result<Option<(i64, Vec<Document>)>>`.
  - CLI: `donat config import --metadata-dir <dir> [--actor <who>]` (default actor `deploy`), prints `release <n> is current (new|unchanged)`; it also **loads** the directory with `donat_metadata::load_metadata_dir` first and refuses to import what does not load. `donat config export --out <dir>` refuses a non-empty `<dir>`. `donat config show` prints the current number, digest and file count.

- [ ] **Step 1: Write the failing conformance cases**
  - importing `examples/petshop/metadata` makes release 1 current; importing it again prints `unchanged` and leaves one release;
  - export of the current release into an empty directory equals the source tree file for file (compare `read_dir` of both);
  - importing a directory whose `version.yaml` is broken exits non-zero and creates no release;
  - export into a non-empty directory exits non-zero and writes nothing.
- [ ] **Step 2: Run** — `cargo build -p donat-server --bin donat && cargo test -p donat-conformance --test it config_store::` → FAIL (no `config` subcommand).
- [ ] **Step 3: Implement** `db.rs` and the subcommand, following `AuthCommand`'s shape in `main.rs` (deploy-time, `DONAT_DATABASE_URL`).
- [ ] **Step 4: Run** → PASS.
- [ ] **Step 5: Commit** — `"A metadata directory is imported as a release and exported back"`.

### Task 4: Serving, validating and migrating from the current release

**Files:**
- Modify: `crates/server/Cargo.toml` (`tempfile` moves from dev-dependencies to dependencies, or is added from the workspace), `crates/server/src/config_store/mod.rs` (add `materialize`), `crates/server/src/main.rs` (`--config-source <dir|database>` on `serve`, `validate`, `migrate`; env `DONAT_CONFIG_SOURCE`)
- Test: `crates/conformance/tests/it/config_store.rs`

**Interfaces:**
- Consumes: `current_release` (Task 3), `write_dir` (Task 2).
- Produces: `pub async fn materialize(database_url: &str) -> anyhow::Result<(i64, tempfile::TempDir)>` — the current release written into a fresh directory with mode 0700, kept alive for the process's life; refuses when there is no current release with "no current release: run `donat config import --metadata-dir <dir>` first". `--config-source database` replaces `--metadata-dir` with that directory before any existing code runs; giving both is refused.

- [ ] **Step 1: Write the failing conformance cases**
  - **Same schema from either place:** a suite serving `examples/petshop/metadata` from its directory, and a suite that imports it and serves with `DONAT_CONFIG_SOURCE=database`; the introspected `__schema` for roles `customer` and `staff` is equal JSON.
  - `validate --config-source database` exits 0 for the imported petshop.
  - `migrate --metadata-dir` replaced by `migrate --config-source database` reconciles petshop's processes (`donat.process_definition_versions` has its active revisions).
  - Serving with `DONAT_CONFIG_SOURCE=database` and no release exits non-zero with the message above.
- [ ] **Step 2: Run** → FAIL.
- [ ] **Step 3: Implement** — resolve the source once at the top of each command; log `serving release <n> (<digest>)`.
- [ ] **Step 4: Run** the module, then `make conformance` → PASS.
- [ ] **Step 5: Commit** — `"A deployment can be served, validated and migrated from its current release"`.

### Task 5: Say it where people look

**Files:**
- Modify: `CLAUDE.md` (Commands table: `donat config import/export/show`, `--config-source database`), `specs/022-configuration-is-a-product.md` (phase 1 marked built, and the materialize decision: phase 1 keeps the directory loader by writing the release to a private temporary directory)

- [ ] **Step 1:** Edit both; run `make gate` with the PR body to see what the change gate asks.
- [ ] **Step 2:** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `make conformance`, `make conformance-system`.
- [ ] **Step 3: Commit** — `"Say how a deployment is served from its own database"`.

---

## Self-review

- Every phase-1 item in spec 022 (store, import/export, boot from the database, petshop equivalence) has a task; the applier, swap, editors, declared schema and secrets are explicitly later phases.
- Names used across tasks: `Document`, `read_dir`, `write_dir`, `digest`, `import`, `Imported`, `current_release`, `materialize` — consistent.
- No HTTP surface is added; the serving process only reads `donat_config`.
