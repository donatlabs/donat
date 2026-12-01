---
type: decision
status: accepted
date: 2026-12-01
features:
  - "[[platform/decisions/001-the-admin-panel-is-a-role-rendered-not-a-surface-the-engine-grows]]"
  - "[[platform/decisions/009-an-organization-is-a-deployment-and-the-engine-does-not-know-it-is-hosted]]"
  - "[[declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]]"
---

# Configuration is a product: declarations are releases in the engine's database, applied outside the request path

Accepted by the owner on 2026-12-01, together with the rewording of CLAUDE.md's
"No Admin Role" rule that it asks for.

## Context

The owner wants a deployment's configuration — its databases, tables,
permissions, connectors to outside applications and MCP upstreams — to be
part of the product: edited from the panel and through MCP tools by the
deployment's own agent, not only written as YAML files read at boot.

Until now the engine has had one answer: configuration is deploy-time.
`migrate` runs DDL, YAML is read at boot, and there is no runtime
configuration surface (CLAUDE.md "No Admin Role", platform/001, platform/009,
cloud ADR 002, embedded-sdk/006 and 007). The rule protects four things, and
any design that replaces it has to keep each:

1. **No escalation through the request path.** If a request can change what
   the deployment is — its schema, metadata, permissions, or the identities
   it acts as — a grant mistake becomes a privilege escalation: a role that
   can write the declarations can grant itself everything (declarative-saas/041,
   cloud ADR 002).
2. **The serving process never runs DDL** (embedded-sdk/007). Its database role
   is DML only.
3. **A broken change cannot lock the owner out.** The screen that undoes a
   change must not be served by the configuration the change broke.
4. **Startup secrets come from outside.** The database address and the keys
   needed to boot cannot live in the database they open.

Two things already in the engine make a better answer possible:

- `AppState.engine` is one `Arc<Engine>` snapshot. `publish_candidate`
  swaps it atomically, and a candidate that fails to build leaves the old
  snapshot whole (`failed_candidate_preserves_entire_engine_snapshot`). Only
  boot calls it today.
- Process revisions already live in the database
  (`donat.process_definition_versions`): a deploy-time step writes a verified
  copy, and serving refuses to start when the copy and the metadata disagree.

## Decision

**Declarations become rows in the engine's own database: a draft, and
immutable releases. The request path may edit the draft and ask for a
release to be published. Only a separate applier process — the same binary,
another command, with the DDL role and the secrets key — may make a release
current. The serving process swaps to the current release without a restart.**

What this replaces is where configuration comes from, not who may change it.
The running engine still never changes what it is by itself.

1. **The store.** A `donat_config` schema in the deployment's database holds
   the draft (one set of `path → text` documents in the layout a metadata
   directory has today), releases (frozen sets with a digest, the check's
   verbatim output, the schema plan, author and time), and the pointer to
   the current release. YAML is the format of every document. A new
   deployment never needs a file: everything is written straight into the
   draft. For projects that already have files, a metadata directory is a
   release — `donat config import` loads one, `donat config export` writes
   the current release back — and exported v2 metadata still loads without
   conversion.
2. **The schema is declared, and migrations are derived.** A table's file
   declares its desired shape — columns, types, keys, uniqueness, checks,
   indexes, foreign keys — beside its permissions. The applier compares it
   with the database and writes the plan (add a column, create an index),
   which the release keeps and the editor reads before publishing. A
   destructive step (dropping a column or table, narrowing a type, making a
   column required over rows that are null) is never taken silently: the
   check counts the rows it touches and publishing it needs that step
   confirmed. A rename is declared (`renamed_from:`), never guessed, and applied as expand and contract: the new column is added and filled, the old one dropped by a later release. Nothing is dropped or narrowed while the serving release still reads it, so the snapshot that keeps serving through a publication never names what is gone; an index is built concurrently after the publication's transaction. What a
   declaration cannot say — moving data, an extension, a view the schema
   language does not have — is an optional *data change* document of SQL in
   the release, run once by the applier after the schema plan. A project
   with a `migrations/` directory imports as it is: its migrations are
   history, and the desired shape is read from the database they produce.
3. **Editing is by meaning, storage is documents.** The editors' tools and
   screens speak in the domain — add a column, grant a role a column, connect
   a database — and each change is written into the document that declares
   it, shown as a diff. Neither the agent nor the person handles files; what
   is stored, checked, published and rolled back is still the YAML set.
4. **Who edits.** The release itself declares its editors
   (`configuration.yaml`: `editors: [<role>, …]`) — ordinary classic roles
   granted by a verified session, never a built-in or bypassing role. The
   first release is created at deploy time by `donat config init --editor
   <role>`, as the first person is created by `donat auth user`; the hosted
   service runs it when an organization is created, naming the creator's
   role, so nobody types it. After that, who edits is chosen in the panel:
   its screen for the configuration's editors writes `configuration.yaml` in
   the draft like any other change, so it is published, journalled and
   rolled back like one — a person who removes their own access gets it back
   by publishing the earlier release again. Editors get the engine's configuration tools (MCP) and
   screens (panel): read, write and delete a draft document, diff against the
   current release, check, publish, publish an earlier release again. Nobody
   else sees them; no GraphQL root exposes `donat_config`.
5. **What the request path cannot do.** It cannot move the current pointer,
   run DDL, or read a secret's value: what it may write is the draft and a
   release *queued* for the applier (a column default the serving role cannot
   change). The serving role may insert a queued release and read releases
   and sealed secrets; it has no grant to change a release's state and none
   on `donat_config.current` — the database refuses what the code does not
   offer.
6. **The applier.** `donat apply` runs beside `donat serve`. For a queued
   publication it checks the release in a separate scratch database (the
   schema plan and any data change, `validate`, the serving candidate, the
   release's own `*_test.yaml`); then, in one transaction under
   `lock_timeout`, applies the plan as `donat_applier` and the data changes
   as `donat_data_change`, a role with rights on the application's schemas
   and none on `donat_config` or the secrets — so an editor's SQL cannot move
   the pointer, grant a role or read a secret — and moves the current
   pointer; builds indexes concurrently after it; and notifies the serving
   processes (`NOTIFY`). A refused check changes nothing and says why on the
   release.
7. **The swap.** Each serving process listens, builds a candidate from the
   current release, and calls `publish_candidate`. A candidate that fails to
   build keeps the old snapshot and reports the failure on the release, so
   the owner's screens stay served by the configuration that worked.
   Several serving processes converge on the same release.
8. **Secrets.** A connector's or source's secret is written once through the
   configuration tools, sealed under `DONAT_CREDENTIAL_KEY`, and never read
   back by any surface. A declaration names it (`value_from_secret: <name>`)
   as it names an environment variable today. The serving process unseals
   what the current release names while it builds its snapshot — it holds
   the key already, for connector credentials — and the applier while it
   checks; no tool, route or role returns a value. What boot needs — the
   database address, the session key, the credential key itself — stays
   environment.
9. **Personal connections are not configuration.** A person connecting their
   own account to an upstream the release declares stays what it is
   (api-surfaces/033): a credential, not a declaration. The owner declares
   which applications may be connected; each person connects their own.

## Alternatives

| Option | Why not |
|--------|---------|
| A runtime API that mutates the live metadata (Hasura's `metadata` API) | Every protection above is lost at once: the request path changes what the deployment is, the serving process needs DDL, and a bad change takes down the screen that would undo it. |
| YAML stays the source; databases, connectors and upstreams are added as rows on top | Two sources of truth: what was added cannot be checked, rolled back or exported as one release, and every check has to merge them. |
| The panel edits files on a volume and restarts the engine | Files remain the truth: several instances drift, the hosted service has no volume, and a restart is a gap in service for a change that the snapshot swap applies in milliseconds. |
| Store every kind of declaration as its own relational tables (`config_table`, `config_column`, `config_permission`, …) | The metadata format has dozens of nested kinds; each becomes tables, and each extension of the format a migration of the configuration schema. YAML would remain for import and export, so there are two representations to keep equal, and a release's diff and rollback become their own problem. The editors' tools give the same experience on top of documents: they edit by meaning (add a column, grant a role) and write the document. |
| Keep hand-written SQL migrations as the only way to change the schema | The analyst reads a table's shape in its YAML; a migration directory is a second description of the same table, in a language the person does not read, that drifts from the first. SQL stays for what a declaration cannot say, as an explicit data change. |
| Keep configuration in the hosted service's control plane only | Only hosted organizations get it; a self-hosted deployment keeps files, and the product is two products. |

## Consequences

- A deployment is configured the same way hosted and self-hosted: through its
  own panel and its own agent. The cloud's control plane keeps creating
  organizations, plans and billing, and no longer holds their drafts and
  releases; its console becomes each organization's own panel.
- The rule in CLAUDE.md changes from "configuration is deploy-time" to "the
  serving process never changes what it is; only the applier makes a release
  current". It supersedes the "no runtime configuration surface" sentences of
  platform/001 and platform/009, and the deferral in the cloud's ADR 002,
  when this is accepted.
- New surface to defend: the configuration tools, the editors declaration,
  the applier's credentials. Each is a conformance case before it is code,
  starting with the refusals: a non-editor sees no tool, the serving role
  cannot move the pointer, a secret is never returned.
- `migrate --metadata-dir` and boot-from-directory remain for deployments that
  want files; a directory is imported as a release, so both paths meet in the
  same store.
- Design and phases: `specs/022-configuration-is-a-product.md`.
