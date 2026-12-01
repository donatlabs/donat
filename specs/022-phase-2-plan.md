# Configuration as a product — phase 2: editors write the draft

> **Built** (December 2026). ADR platform/010 was accepted and CLAUDE.md reworded first. A document is at most 60 KiB, not 256 KiB: an MCP call's arguments carry at most 64 KiB, and a document the draft keeps must be writable whole. The loader refusal is a unit test in `crates/metadata` (`a_table_of_the_configuration_store_may_not_be_tracked`).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

**Goal:** The roles a deployment's current release names as `editors` read and write that deployment's draft through MCP tools — documents, a diff against the current release, and the first verbs that edit by meaning — while every other role sees nothing.

**Architecture:** A `donat_config.draft_document` table holds the draft, seeded from the current release on first write. A new MCP module (`crates/server/src/mcp/configuration.rs`) publishes the configuration tools only when the verified session's role is in the current release's `editors`, the way `mcp/context/facts.rs` publishes `remember_fact` only to the roles `store_query` admits. Writes go through the engine's code with the session as actor and land in `donat_config.journal`; nothing is a GraphQL root and nothing is published or applied — that is phase 3.

**Tech Stack:** Rust (axum MCP handler, tokio-postgres), the native conformance harness.

## Global Constraints

- **Gate:** no code of this phase before ADR `platform/010` is accepted and CLAUDE.md's "No Admin Role" rule is reworded with it: "the serving process never changes what it is; only the applier makes a release current; editors write a draft through tools the release grants them". Until then this phase contradicts an accepted rule.
- A role comes from a verified token only; `X-Donat-Role` picks among granted roles. An editor is an ordinary classic role, never built in, never a bypass.
- The draft never changes what the deployment serves. Phase 2 has no publish.
- No GraphQL, REST or MCP *table* tool exposes `donat_config`; tracking one of its tables is refused when metadata loads.
- Document paths: `config_store::is_document_path` (built in phase 1, and the same rule as the `release_document.path` CHECK); a document is valid YAML and at most 256 KiB; a draft has at most 2 000 documents.
- Repo content in English; `cargo fmt --check`, `clippy -D warnings`, `make conformance`, `make conformance-system` green.

---

## File structure

| File | Responsibility |
|---|---|
| `migrations/V…__donat_config_draft.sql` | `draft_document(path PK, content, updated_by, updated_at)`; `draft_seeded_from(release)`; journal actions `draft_written`, `draft_deleted` |
| `crates/server/src/config_store/draft.rs` | seed from current, read, write, delete, list, diff — SQL only |
| `crates/server/src/config_store/verbs.rs` | editing by meaning: pure functions from (documents, request) to changed documents |
| `crates/server/src/mcp/configuration.rs` | tool definitions, the editors gate, dispatch, argument limits |
| `crates/server/src/mcp/mod.rs` | list and call the configuration tools beside the context tools |
| `crates/metadata/src/loader.rs` | refuse tracking a `donat_config` table |
| `crates/conformance/tests/it/config_editors.rs` | the contract |
| `plugins/donat/skills/…` | the agent edits the deployment through the tools, not files |

---

### Task 1: The draft

**Files:** migration; `config_store/draft.rs`; conformance `config_editors.rs`.

**Interfaces — produces:**
- `pub async fn seeded(database_url) -> anyhow::Result<()>` — once per current release: when `donat_config.draft_seeded_from` does not name the current release, copy its documents into `draft_document` and record it (one transaction, `LOCK TABLE draft_document`). Emptiness is not the signal: an editor who deletes every document keeps an empty draft.
- `pub async fn list(database_url) -> Vec<(String, usize)>`, `read(database_url, path) -> Option<String>`, `write(database_url, path, content, actor)`, `delete(database_url, path, actor) -> bool`.
- `pub struct Change { pub path: String, pub kind: Added | Changed | Deleted, pub before: Option<String>, pub after: Option<String> }`; `pub async fn diff(database_url) -> Vec<Change>` against the current release.

- [x] Failing conformance: after `config init`, the draft lists the release's five documents; a write shows one `Changed` in the diff; a delete one `Deleted`; the journal names the actor.
- [x] Implement; pass; commit `"An editor's draft is kept beside the release it starts from"`.

### Task 2: The editors gate and the document tools

**Files:** `mcp/configuration.rs`, `mcp/mod.rs`.

**Interfaces — produces:** `config_list_documents`, `config_read_document {path}`, `config_write_document {path, content}`, `config_delete_document {path}`, `config_diff` — published in `tools/list` only when the session's role is in the current release's `editors`; a call by any other role answers exactly as an unknown tool does.

- [x] Failing conformance, refusals first:
  - a role not in `editors` lists none of the five tools, and calling one answers "tool not found";
  - `X-Donat-Role: owner` with a token that does not grant `owner` is refused before any tool;
  - an editor writes `databases/default/tables/tables.yaml`, reads it back, sees it in `config_diff`;
  - a path that is not a document path, a document that is not YAML, a document over 256 KiB, and the 2 001st document are refused with what is wrong;
  - nothing a tool wrote changes what `/v1/graphql` serves.
- [x] Implement following `mcp/context/facts.rs`; pass; commit `"Editors read and write the draft through MCP; nobody else sees the tools"`.

### Task 3: No table exposes the store

**Files:** `crates/metadata/src/loader.rs`; conformance.

- [x] Failing case: metadata tracking `donat_config.draft_document` (or any `donat_config` table) is refused at load with the reason.
- [x] Implement beside the existing refusal for `donat.approval_request`; pass; commit.

### Task 4: The first verbs

**Files:** `config_store/verbs.rs` (pure, unit-tested with insta snapshots of the documents they write); `mcp/configuration.rs`.

**Interfaces — produces:** `config_add_table {source, schema, name}` (a tracking file `databases/<source>/tables/<schema>_<name>.yaml` and its line in `databases/<source>/tables/tables.yaml`, where the loader reads it), `config_grant_select {table, role, columns, filter?}` (a select permission, or the columns added to an existing one). Each returns the diff it made; neither publishes.

- [x] Failing unit tests: adding a table twice changes nothing the second time; granting adds columns without duplicating; an unknown table is refused naming the tables that exist.
- [x] Failing conformance: an editor's agent adds `public.pets` and grants `customer` its `name`; `config_diff` shows exactly those two documents.
- [x] Implement; pass; commit `"Editing by meaning starts with adding a table and granting a role"`.

### Task 5: Tell the agent

**Files:** the donat skill that covers metadata (`plugins/donat/skills/donat-app-architecture` or a new `donat-configuration`), CLAUDE.md commands, spec 022 phase 2 marked built.

- [x] The skill says: on a deployment whose release names you as an editor, change it through the configuration tools; files are for projects that have them.
- [x] The pull request names the skill measurement (a paired arm where the benchmark corpus has a configuration task) or says why none exists yet.
- [x] `make conformance`, `make conformance-system`, fmt, clippy; commit.

---

## Self-review

- Spec 022 phase 2 (editors write the draft; refusals; first verbs) is covered; publish, the applier and the panel are phases 3 and 5.
- The gate in Global Constraints is a precondition, not a task: the rule change is the owner's decision.
- Names consistent across tasks: `draft::{seeded, list, read, write, delete, diff}`, `Change`, the five `config_*_document`/`config_diff` tools, `config_add_table`, `config_grant_select`.
