# donat

A GraphQL engine over Postgres, compatible with the Donat v2 surface
(metadata format, API shape), developed TDD-style against a native
conformance harness with Donat-derived fixtures (`crates/conformance`).

## Who This Is For

**donat is for an analyst working with an AI agent, not for a developer.**
The person says what the business needs; the agent declares it — schema,
rules, permissions, processes, integrations, and tests — in SQL migrations
and YAML, and nothing else. Nobody writes code, and nobody should have to
read code to check the result. So the measure of every engine feature is two
questions: can an agent produce the right declaration from a plain sentence
on the first try, and can the analyst read what came out and see their own
requirement in it? A feature that needs a script, a service, a Rust file, or
a developer's eye on the application side is not finished. What the agent
reads before it acts — the skills in `plugins/donat/skills` — and what the
engine says when a declaration is wrong — `validate`, `donat test`, the
error bodies — are the product's surface as much as the API is. Rust is the
engine's language only: `crates/*` and their tests are about the engine,
never a stand-in for what should have been declarable. `examples/petshop` is
the proof — a whole store, tests included, with not one line of code.

## Tech Stack

Rust workspace (axum, tokio, serde, insta), Postgres 16 (postgis), native
conformance harness (`crates/conformance`).

## Layout

| Path | Purpose |
|---|---|
| `crates/metadata` | Donat v2 metadata types + YAML directory loader (`!include`) |
| `crates/catalog` | Postgres introspection (pg_catalog) |
| `crates/schema` | Per-role GraphQL schema generation, introspection |
| `crates/ir` | Intermediate representation — the SQL-free boundary |
| `crates/sqlgen` | IR → one Postgres SQL statement (insta snapshot tests) |
| `crates/storage` | File attachments: the resolved S3-compatible store and the URL signing shared by planner and server |
| `crates/server` | axum server: `/v1/graphql` (+ws), relay, `/api/rest` (RESTified endpoints), `/mcp` (MCP server), the engine's own login (`/auth/*` password, registration, invitations, recovery; `/sso/*` single sign-on; `/oauth/*` the authorization server MCP clients sign in through), `/scim/v2` (an identity provider provisions people, as the role `scim.yaml` names); `migrate`/`validate`/`auth`. No runtime admin/`run_sql` API (deleted) |
| `crates/testkit` | Test stand + the `*_test.yaml` runner behind `donat test`; the stubs and matching `crates/conformance` shares |
| `crates/conformance` | Native conformance harness + fixtures (the conformance source of truth) |
| `apps/ui` | Platform UI (`@refinest/*` + React) over the engine's GraphQL. Its own npm project, outside the Cargo workspace and `make test`. Not an admin surface — an ordinary role rendered; see `knowledgebase/platform/decisions/001-*` |
| `deploy/helm/donat`, `deploy/terraform/donat` | Helm chart (`serve`, plus a pre-upgrade Job that migrates and validates) and the Terraform module that installs it; checked by `scripts/check_helm_chart.py` and `terraform test` in `.github/workflows/deploy.yml` |
| `examples/pethub` | Petshop composed unchanged (`extends:`) plus a platform layer: tenancy, in-tenant grants, plan ceilings |
| `knowledgebase/` | Design notes and ADRs (Obsidian-style, see `_index.md`) |
| `PLAN.md` | Architecture, milestones, decision log |
| [`donatlabs/cloud`](https://github.com/donatlabs/cloud) (private, separate) | The hosted service: control plane, provisioner, cells. Not in this repository. An **organization** there is one stock deployment of this engine; nothing in `crates/*` names one. What the engine owes a host that serves declarations it did not write is `knowledgebase/platform/decisions/009-*` — each item a test here, never a fork there |

## Commands

| Task | Command |
|---|---|
| Build | `make build` |
| Unit/snapshot tests | `make test` (or `cargo test -p <crate>`) |
| Run with fixture metadata | `make run` (serves :8080) |
| Apply schema migrations (DDL) | `donat migrate --migrations-dir migrations` (refinery; the engine's own set is recorded in `donat.engine_migration_history`, an application's in `refinery_schema_history`; a run is checked whole before anything is applied, then each migration commits on its own; `--check` prints the plan and changes nothing); a second Postgres source's schema, in its own database: `donat migrate --schema-only --metadata-dir <dir> --source <name> --migrations-dir <dir>` |
| Validate metadata vs DB | `donat validate --metadata-dir <dir>` (non-zero exit on inconsistency; reads the serving environment and refuses what `serve` would refuse about sessions — `--embedded` for metadata an embedding program serves) |
| Conformance, the engine's contract | `make conformance` (or `cargo test -p donat-conformance [--test it <module>::]`) |
| Conformance, whole applications and the object store | `make conformance-system` (or `cargo test -p donat-conformance --test system [<module>::]`); `make conformance-all` runs both, as CI does |
| An application's own tests (`*_test.yaml` beside its metadata) | `make app-test` (`APP_DIR=examples/petshop`) or `donat test --app-dir <app>`; in cargo, `cargo test -p donat-conformance --test system petshop_yaml::` |
| Review snapshot changes | `cargo insta review` |
| Format and lint gates (CI blocks on both) | `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` |
| What the change gate will ask this branch to declare | `make gate` (`GATE_BASE=<target branch>`, `GATE_BODY=<file holding the PR description>`) |
| Release notes: check the pending fragments, assemble a version | `python3 scripts/release_notes.py check`; at release, `python3 scripts/release_notes.py render <version>` (writes `.changes/<version>.md` and `CHANGELOG.md`, removes the fragments) |
| Which CI jobs a pull request from this branch will run, and why | `make affected` (`AFFECTED_BASE=<target branch>`); a push to main runs all of them (`knowledgebase/engineering/decisions/003-*`) |
| A data change left `started` (the applier stopped while it ran) | `donat config data-change --forget data/<n>-<slug>.sql`, once a person has checked whether it changed the data — deploy-time only |
| Inspect one Process instance | `donat process inspect --source <name> --instance <uuid>` (read-only) |
| Check one instance's history | `donat process verify-history --source <name> --instance <uuid>` (read-only, non-zero exit on inconsistency) |
| Create the first users of the engine's own login | `donat auth user --email <e> --role <r>` (idempotent), `donat auth invite --email <e> --role <r>` (prints a one-time link), `donat auth set-password --email <e>` (password on stdin; the person must change it at first sign-in unless `--no-change-required`), `donat auth key --email <e> --name <n> [--expires-in-days N] [--if-missing | --replace]` (prints an access key once, for a service account; `--if-missing` leaves a live key of that name alone, `--replace` revokes it and issues a new one), `donat auth revoke-key --email <e> --name <n>`, `donat auth block|unblock --email <e>` (a block ends the person's sessions and keys; unblocking does not bring them back), `donat auth delete --email <e> --confirm <e>` — deploy-time only |
| Authorize an OAuth2 connector instance, or an `mcp.yaml` upstream | `donat connector authorize --source <name> --instance <name>` (deploy-time only; needs `DONAT_CREDENTIAL_KEY`); for an upstream with `holder: person`, `... --holder <person> [--tenant <t>]` while that person signs in at the printed URL |
| What agents stored through `store_query` | `donat memory list --source <name>` (read-only; `--subject`, `--role`, `--tenant`, `--include-superseded`, `--with-arguments`), `donat memory forget --source <name> --id <uuid>`, `--subject <id> --confirm <id>` or `--expired` (what the sweep removes, for a deployment that no longer declares `store_query` and so runs none), `donat memory dump --source <name> --out <dir>` (writes knowledge example files for review; shares nothing by itself, never rewrites a file a person wrote, and a dumped file does not load until its `source: stored query` is replaced) |
| Inspect / remove stored credentials | `donat connector credentials list --source <name>` (read-only, non-zero exit when a configured instance has none), `... credentials revoke --source <name> --instance <name> --subject <id>` (or `--holder <person> [--tenant <t>]` for one person's upstream account) |
| Keep the configuration in the deployment's own database (ADR platform/010, spec 022, phases 1–2) | `donat migrate` (creates `donat_config`), then `donat config init --editor <role>` (the first release, once; idempotent), `donat config show`; `donat config import --metadata-dir <dir> [--editor <role>]` (a metadata directory as the first release, or — when one is current — as the draft for an editor to publish), `donat config export --out <dir>` (the current release as a metadata directory); `--config-source database` (or `DONAT_CONFIG_SOURCE=database`) on `serve`, `validate`, `migrate` and `dump-core-config` reads the current release instead of a metadata directory. Serving from it, the roles the release names as `editors` get the MCP tools `config_list_documents`, `config_read_document`, `config_write_document`, `config_delete_document`, `config_diff`, `config_add_table`, `config_grant_select`, `config_editors`, `config_set_editors`, `config_publish`, `config_releases`, `config_republish`, `config_create_table`, `config_add_column`, `config_add_index`, `config_add_source`, `config_tables`, `config_rename_column`, `config_drop_column`, `config_set_secret`, `config_secrets`, `config_delete_secret` — they write a draft and queue it, and keep secrets sealed under `DONAT_CREDENTIAL_KEY` that a declaration reads by its variable's name (never returned; never a `DONAT_` variable or one the environment sets), never what is served. `donat apply` (beside `serve`, `--once` to decide what waits and exit) checks a queued release as `validate` and `migrate --metadata-dir` would, creates the tables, columns, checks, unique keys, foreign keys and indexes the release declares and takes its renames and confirmed drops (`columns:` with `check` and `renamed_from`, `unique`, `references`, `indexes`, `drop_columns` in a table's file; additive steps only — a key over rows that break it, or any other change, refused with the reason; indexes built concurrently), deploys its processes and event triggers, and makes it current or refuses it with the reason; serving processes swap to it without a restart |
| Track an existing database's tables | `donat introspect --metadata-dir <dir> --source <name> [--schema <s>]... [--summary <file.json>]` (the source declared with `tables: "!include <name>/tables/tables.yaml"`; writes one tracking file per untracked table with relationships from its foreign keys and no permissions; never rewrites a file, never reads a row; `--check` writes nothing and exits non-zero on drift) |
| Pin what a company's MCP server says, for review | `donat mcp pin --metadata-dir <dir> --upstream <name>` (writes `mcp_upstreams/<name>.yaml` with the published tools only; `--check` writes nothing and exits non-zero on drift) |
| Remove a person's notification bindings | `donat notifications forget --source <name> --subject <id> --confirm <id>` (their chats, codes and deliveries, in every role and tenant; `donat memory forget --subject` removes them too) |
| Inspect / remove calls that waited for approval | `donat approvals list --source <name>` (read-only; `--arguments` to print what each call was asked with), `donat approvals forget --source <name> --expired` (the engine's sweep, once), `... forget --source <name> --subject <id> --confirm <id> [--tenant <id>]` (one person, as requester and as decider; every tenant unless `--tenant` names one) |

The conformance harness needs Postgres (`postgis/postgis:16-3.4`) at
`PG_URL` (default `postgresql://postgres:postgres@127.0.0.1:15432/postgres`).
It builds/spawns the engine itself — REBUILD `cargo build -p donat-server
--bin donat` after engine changes before re-running conformance, the
harness uses the existing binary. One database per suite (`conf_<name>`),
parallel-safe. Conventions: `crates/conformance/PORTING.md`.

## The TDD Loop (how all engine work is done)

1. Engine-behavior changes start from a failing conformance case: a fixture
   in `crates/conformance/fixtures` + a call in `crates/conformance/tests/it/`.
2. Implement; add/adjust unit + insta tests in the touched crate.
3. `cargo build -p donat-server --bin donat && cargo test -p
   donat-conformance --test it <module>::` until green; then `make conformance` —
   the contract suites share engine semantics and regress together. The
   application suites (`make conformance-system`: Petshop, Pethub, file
   attachments) are the slow tier: run them before a pull request; CI runs
   them on every one.
4. Fixtures are ground truth (exact bodies, error codes, paths, status).
   Local fixture edits are allowed ONLY for documented known-diffs and must
   carry a `# donat:` comment (see fixtures/README.md).

Quirks to remember: some fixtures `!include` files as quoted strings;
legacy `$op` permission spellings are valid input; three insert fixtures
expect status 400 with bodies identical to our deliberate 200 — they are
patched copies with comments, do not "fix" the engine to 400. The legacy
pytest harness only WARNED on error-body mismatches; the native harness is
strict — pytest greenness is not evidence of exact conformance.

## BLOCKING RULE: No Admin Role

**This engine has no admin role, and no admin secret.** Only classic explicit
roles work — every data access goes through an explicit per-role permission.
There is no permission-bypass role and no admin-over-HTTP surface at all: the
runtime admin/management API (`run_sql`, metadata mutation) was deleted, the
admin DATA role (the `ADMIN_ROLE` permission bypass) was removed, and
`DONAT_GRAPHQL_ADMIN_SECRET` with it.

**A role is established by a verified JWT or an authentication hook, and by
nothing else.** No header names one — `X-Donat-Role` only *picks* between roles
a token already granted. A request nothing authenticated runs as
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` when one is set and is refused otherwise, and
a deployment configuring none of the three refuses to boot. The engine signs
people in itself (`DONAT_AUTH_*`, `DONAT_SSO_*` → `/auth/*`, `/sso/*`): it
keeps its own users in `donat.auth_user`, checks a password or takes a single
sign-on provider's word for who somebody is, and issues its own session —
which is still a JWT, verified by the same code as anybody else's, for exactly
one role the deployment's metadata declares, and ended when its row is blocked
or changed. The key that signs it is never a request credential, no row or
claim carries a built-in or bypassing role, and there is no management API
over users: they are a table under ordinary permissions, and the first one is
created by the deploy-time `donat auth` commands. See
`knowledgebase/api-surfaces/decisions/014-*`. Any diff that re-introduces an
admin role, a shared secret, a permission bypass, or a header that grants a
role must be rejected. The change gate (`make gate`, CI job `change-gate`)
rejects the retired names mechanically — `ADMIN_ROLE`,
`DONAT_GRAPHQL_ADMIN_SECRET`, `X-Donat-Admin-Secret` in engine sources,
`run_sql` in `crates/server/src` — so engine code does not spell them even in
a comment.

**The serving process never changes what it is; only the applier makes a
release current; editors write a draft through tools the release grants
them** (`knowledgebase/platform/decisions/010-*`). A deployment's
configuration is either a metadata directory read at boot or releases kept in
its own database (`donat_config`). The roles the current release names as
`editors` — ordinary classic roles from a verified session, never built in —
read and write its draft through the configuration tools; nobody else sees
them, no GraphQL root or tracked table exposes `donat_config`, and nothing in
the draft is served until a separate applier, outside the request path,
makes it current. The serving process still runs no DDL.

## BLOCKING RULE: Knowledgebase First

Read relevant `knowledgebase/` files BEFORE analyzing, planning, or
implementing. `ls knowledgebase/` + `grep -ri "topic" knowledgebase/`;
check `knowledgebase/<domain>/decisions/` — ADRs explain *why*. Plans or
code written without this are invalid and must be redone. After work with
meaningful trade-offs, capture an ADR (template:
`knowledgebase/_templates/decision.md`).

## BLOCKING RULE: The Design System Is the Reference (apps/ui)

**Every screen and component in `apps/ui` starts from the "Donat" design
system, never from a blank file or from memory.** Before writing or changing
markup:

1. Find the reference in DS Manager through the `ds-manager` MCP server
   (`get_skill`, `list_blocks`, `view_page`, `find_rules`/`read_rules`,
   `list_components`): the ProBlocks block closest to the screen (account,
   settings, sign-in, tables, description lists, forms, empty states, app
   shells…) and the rules of every kit component it uses. The shadcn MCP
   server and the `shadcn` skill cover component APIs and examples.
2. Build from that reference: its layout, its component choices, its spacing
   and states. Use only `src/components/ui/*` and the system's tokens — no
   other kit, no raw colours (`src/design-system.test.ts` refuses them).
3. Name the block the screen follows in its doc comment
   (`/** … the account block (account-1) … */`), so a reviewer can open it.
4. If no block or component fits, say so to the user and propose one; do not
   improvise a look. A visual change to the system itself happens in DS
   Manager and is reinstalled (`components.json`, `src/components/ui`,
   `src/styles.css` are the system's files — never edited by hand). Blocks
   are read with `npx shadcn@latest view @citrus/<block>` from `apps/ui`; the
   registry URL takes the private account from `DONAT_DS_ACCOUNT`, which is
   set on the machine and never committed.

UI work is handed over as screenshots of every screen through the
`ui-screenshots` skill (`.claude/skills/ui-screenshots`). See
`knowledgebase/platform/decisions/005-*`.

## Quality Review at Feature Completion

There is no per-commit review gate. Each TDD slice must still have its focused
test evidence and the required suite verification. Run one independent code
review for the complete, cohesive feature range before it is merged, handed
off, or declared ready. Address material findings with a regression test and
fresh verification before completion.

Every material finding lands on the lowest rung that can hold it, and the pull
request says which: a test or fixture first; then a mechanical gate
(`scripts/check_*.py`, clippy, CI); then a skill in `plugins/donat/skills`;
then an ADR. A lesson that only becomes a sentence in a document is read by
whoever reads it, and the mistake is made again. The model does not learn
between sessions — the repository does, and only on the rungs that refuse.

## When CI Is Red

Classify before touching anything:

- **Flake** — failed with no code change, or passes on rerun. Record the test;
  change neither code nor timeout. Conformance tests that wait on time
  (`sleep` in `event_triggers`, `file_attachments`; the `await` steps of
  `*_test.yaml` files) are the
  usual source. A flake seen twice is a task about the *wait* — wait on the
  event, not on the clock — never a bigger `sleep`.
- **Regression** — fails deterministically after a change. The TDD loop.
- **Infrastructure** — container, registry, runner. Rerun; nothing to fix here.

Three attempts on one failure, then stop and write down what was tried and why
it did not work. A fourth attempt that nobody asked for is how a wrong fix
gets merged.

Never a way to make CI green: `cargo insta accept` without reading every diff,
editing an existing fixture to match the engine, raising a `sleep`,
`#[ignore]`, deleting the test, excusing an advisory. Each is occasionally the
right change, so the change gate does not forbid them — it asks for the reason
in the pull request description, one line per kind, `gate:<kind> <reason>`.
`make gate` prints the lines it is missing. A new fixture or snapshot is free;
rewriting an existing one is what needs a reason.

A change somebody running or using donat would notice adds one release-notes
fragment, `.changes/unreleased/<slug>.yaml`, written for the person upgrading
(`.claude/skills/release-notes-fragment`); the release's notes are assembled
from them and nobody writes notes at release time. A change nobody outside the
repository can notice says so instead: `gate:changelog <reason>`.

A change under `plugins/donat/skills/` names a measurement that the edit helps
a skill — a paired benchmark arm, where a corpus to run one exists — or says why
it needs none. A skill with a wrong rule in it makes every later agent worse and
never cleans itself up.

## Essential Rules

- **Repo content in English** (docs, comments, specs, ADRs). Chat language
  may differ; the repo never does.
- **Exact Donat error shapes.** Error `code`/`path`/message text and HTTP
  status are part of the conformance contract — never invent error formats.
- **One SQL statement per operation** (M4 invariant): response JSON is
  assembled in Postgres (`json_build_object`/`json_agg`, correlated
  subqueries). Don't add row-by-row post-processing in Rust. Documented
  carve-out: SQLite *mutations* fold one DML statement's `RETURNING` rows in
  the Rust executor, because SQLite forbids DML inside a CTE/subquery (so it
  cannot aggregate `RETURNING` in SQL). The "one statement per root, no N+1"
  core still holds; see `knowledgebase/multi-backend/decisions/003-*`. Postgres
  mutations and all SQLite queries keep full in-database assembly.
- **SQL injection safety.** sqlgen currently renders literals inline with
  strict quote-escaping helpers (parameterized execution is a planned
  refactor — see crates/sqlgen/src/lib.rs header). Never format user input
  into SQL except through those helpers.
- **insta snapshots are reviewed, never blind-accepted.** `cargo insta
  review` and read every diff; an unexplained snapshot change is a bug.
- **Full v2 metadata format** — metadata exported from existing Donat
  projects must load without conversion.
- **Every change needs tests**: unit/insta in the touched crate AND the
  conformance contract green (`make conformance`) after rebuilding the engine
  binary; `make conformance-system` as well before a pull request.
- **A tenant is declared, never repeated.** Where `tenancy.yaml` exists the
  predicate is ANDed at one choke point and the preset injected into every
  write; a tracked table with neither the key nor a declared exemption stops
  the boot. The tenant is a claim and never a header, for the same reason a
  role is. Isolation is not ownership: scoping only by tenant still hands every
  seller every other seller's rows.
- **What a permission does not bound, it declares.** `permissions.yaml` with
  `unbounded_permissions: declared` makes every permission that admits rows it
  does not bound to the caller name a reason — `catalogue`, `operator`,
  `worker` or `command`. Default is `unchecked`, so v2 metadata still loads.
- **An application's tests are declarations beside the thing they test.** A
  `*_test.yaml` sits next to the metadata file it exercises
  (`public_orders.yaml` → `public_orders_test.yaml`), never in Rust; `donat
  test` runs them. A table that grants a role something has a test beside it
  that proves the refusal (`scripts/check_app_tests.py`, CI). See
  `knowledgebase/engineering/decisions/002-*`.
- **The toolchain is pinned** in `rust-toolchain.toml`, because `cargo fmt
  --check` and `clippy -D warnings` are CI gates and both change meaning
  between releases. Bumping it is a deliberate commit that carries whatever
  reformatting the new toolchain wants.
- **A trigger that needs no receiver names an `invoke`.** A cron or event
  trigger may run an existing action or command in the engine, as a declared
  classic role with session variables bound from the row (`invoke:` in
  `cron_triggers.yaml` / `event_triggers`). It is the same resolver a GraphQL
  call takes; the only privilege it has is reading the row it binds from, and
  what it journals is redacted by that role's select permission. Never a
  request back to `/v1/graphql`, never a minted token, never a bypass role.
  See `knowledgebase/embedded-sdk/decisions/010-*`.
- **A background loop must be drainable.** Wait with
  `donat_server::shutdown::idle`, never a bare `tokio::time::sleep`: a loop
  that cannot observe the shutdown token cannot be drained on `SIGTERM`, which
  is what a rolling deployment needs (see
  `knowledgebase/operations/decisions/001-*`).

## Agents

- `.claude/agents/spec-writer.md` — researches the codebase + conformance
  fixtures and writes specs to `specs/NNN-<slug>.md`.
