# 022 — Configuration is a product

Status: design, for review. Decision: `knowledgebase/platform/decisions/010-*`
(proposed). Nothing here is built.

## Goal

A deployment's configuration — databases, tables and their shape,
permissions, rules, commands, processes, connectors, MCP upstreams — is
edited from the deployment's own panel and through its own MCP tools, by the
roles the configuration names as editors, and applied without a restart. YAML
stays the format; a metadata directory still loads. Hand-written SQL
migrations stop being the way to change a schema.

Success is the analyst's sentence turned into a published release by their
agent, first try, with no file and no terminal:

> "Add a `discount` column to products, a percentage from 0 to 50, visible to
> staff, and let the shop manager change it."

→ the agent edits `tables/public_products.yaml` in the draft, reads the
check (plan: add column `discount numeric CHECK (discount BETWEEN 0 AND 50)`;
tests pass), publishes; the column is live and the manager's role can write
it, in seconds.

## Who may do what (option C)

| Who | What | How |
|---|---|---|
| A role named in `configuration.yaml` `editors` (the owner, their agent) | read, write, delete draft documents; diff; check; publish; publish an earlier release again; write a secret | configuration MCP tools and panel screens |
| Any person whose role the release allows to connect an upstream | connect or disconnect their own account | existing `/connect/<upstream>` (api-surfaces/033) |
| Everyone else | nothing; the tools and screens do not exist for them | — |
| The serving process | read the current release and unseal the secrets it names (it holds `DONAT_CREDENTIAL_KEY`, as it does today for connector credentials); write the draft and queue a release for an editor | `donat_serving` grants: no `UPDATE` of `release` beyond queueing, nothing on `current` |
| The applier, schema step | run the plan's DDL, move the current pointer | `donat_applier`: DDL on the application's schemas, the only writer of `donat_config.current` |
| The applier, data step | run a release's data changes | `donat_data_change`: DML and DDL on the application's schemas only — no grant on `donat_config` or the secret table, so an editor's SQL can touch neither the pointer nor a secret |

`configuration.yaml` in a release:

```yaml
editors: [owner]          # classic roles granted by a verified session
```

A release that names no editors cannot be edited from the panel: it is
changed by importing a directory, as today.

## The store (`donat_config`, engine migration)

| Table | Holds | Serving role | Applier role |
|---|---|---|---|
| `draft_document` | `path` (unique), `content text`, `updated_by`, `updated_at` | read, write through the configuration tools only | read |
| `release` | `number` (serial), `digest` (not unique: publishing an earlier release again repeats it), `state` (`queued`, `checking`, `refused`, `applied`) — which release is current is `current`'s alone, `check_output`, `plan jsonb`, `confirmed_steps`, `created_by`, `created_at`, `applied_at` | insert with `state = queued` (a column default and a CHECK the serving role cannot change); read | update `state`, output, plan |
| `release_document` | `release`, `path`, `content` — frozen copy | read | read |
| `current` | one row: `release` | read | **only writer** |
| `secret` | `name`, sealed value (AES-GCM, `DONAT_CREDENTIAL_KEY`), `set_by`, `set_at` | insert/replace through `set_secret`; read of the sealed value, unsealed only inside the snapshot build — no surface returns it | read |
| `journal` | every write, check and publish with actor | insert | insert |

No GraphQL, REST or MCP table tool exposes `donat_config`; tracking one of its
tables is refused when metadata loads (as `donat.approval_request` is).

## Declared schema

A table's file carries its shape. Today's `table:`, relationships and
permissions are unchanged; `columns`, `primary_key`, `unique`, `checks`,
`indexes` are new and optional. A table with no `columns` is *tracked*, not
*owned*: its shape is the database's, as now (an existing company database
found by `donat introspect`).

```yaml
table: { schema: public, name: products }
columns:
  - { name: id, type: bigint, generated: identity }
  - { name: title, type: text, required: true }
  - { name: price, type: numeric(10,2), required: true, check: "price > 0" }
  - { name: discount, type: numeric(5,2), default: 0, check: "discount BETWEEN 0 AND 50" }
  - { name: category_id, type: bigint, references: { table: categories, column: id, on_delete: restrict } }
  - { name: sku, type: text, renamed_from: code }
primary_key: [id]
unique: [[sku]]
indexes:
  - { columns: [category_id] }
select_permissions: [ … as today … ]
```

`check:` is a SQL boolean expression over the row's columns, rendered inside
`CHECK (…)` after the same parse the rules profile uses for column names; a
function call outside an allowlist (immutable built-ins) is refused at
`validate`.

### The plan

The applier reads the live catalog (`crates/catalog`) and the release's
declared tables, and writes an ordered plan:

| Step | Safe | Needs confirmation |
|---|---|---|
| create table, add nullable column, add column with default, add check `NOT VALID` then validate | ✓ (in the publication's transaction) | |
| add index | ✓ — built `CONCURRENTLY` *after* the transaction commits, one statement each; an index left `INVALID` by a failed build is dropped and the release says so (the schema is otherwise applied, and an index is never what a query's correctness needs) | |
| widen a type (`varchar(20)` → `text`, `int` → `bigint`) | ✓ | |
| make required, add unique, add foreign key over existing rows | ✓ when the check finds no violating row | ✗ otherwise — refused, with the count |
| rename a column (declared `renamed_from`) | expand and contract, never in place: this release adds the new column and copies the data (a generated data change); the old one stays until a later release no longer serves it | |
| drop column, drop table, narrow a type | only for what the **currently serving** release no longer reads — so the snapshot still serving never names a column that is gone | ✓ with the number of non-null values / rows it destroys |

The ordering rule behind the last two rows: every step a serving snapshot
could notice is one that snapshot does not use. A release that renames
`code` to `sku` adds `sku` and keeps `code`; the release after it, once
`sku` is what is served, drops `code`. A plan that would drop or narrow
something the serving release reads is refused with the release that must
come first.

A column or table present in the database and absent from an *owned* table's
declaration is a drop, shown as such — never applied silently. A table not
declared at all is left alone.

### Data changes

`data/<n>-<slug>.sql` in a release: SQL run once, in the publication's
transaction after the schema plan, recorded in `donat_config.journal` with
its digest so it never runs twice. It is for moving data and for what the
declaration cannot say (an extension, a view, a trigger). It runs as
`donat_data_change` — a role with rights on the application's schemas and
none on `donat_config` or the secret table — so an editor's SQL cannot move
the current pointer, grant itself a role, or read a secret: the refusals
hold whatever the SQL says (a conformance case runs exactly that SQL). The
check runs it against the scratch database first.

### Existing projects (phase 7)

A new deployment never needs a file: `donat config init` and then the
editors' tools. A project that already has files is loaded once:
`donat config import --metadata-dir <dir> [--migrations-dir <dir>]`: the
migrations run as they do today (refinery, history kept); the release is the
metadata directory; tables without `columns` stay tracked. `donat config
adopt --table <t>` writes a table's current shape into its file as
`columns:`, after which the table is owned. Petshop and Pethub keep loading
unchanged.

## Flows

### Edit

`config_write_document(path, content)` → validated as YAML and against the
document's schema (not against the database) → upserted into
`draft_document` → journal. `config_diff()` returns each changed document
against the current release.

### Check and publish

1. `config_check()` freezes the draft into a `release` (`queued`), and
   `config_publish(release, confirm: [step ids])` marks it for application.
   (One tool may do both; the panel shows Check, then Publish.)
2. The applier (`donat apply`, `LISTEN donat_config_queue`) claims it
   (`queued → checking`, conditional update).
3. Scratch: always a separate database (`CREATE DATABASE … TEMPLATE` of a
   schema-only copy of the live one) — never a schema beside live data, where
   schema-qualified SQL in a data change or a test would reach real rows.
   Apply the plan and data changes, `validate` the release against it, build
   the serving candidate from it, run the release's `*_test.yaml` (the
   `donat test` runner, in process).
4. Refused → `status = refused`, output verbatim, nothing else changes.
5. Admitted and every destructive step confirmed → in one transaction under
   `lock_timeout`: the plan's transactional steps, the data changes (as
   `donat_data_change`), `current` moved, `state = applied`; then the
   concurrent index builds; then `NOTIFY donat_config_current`.
6. Each `donat serve` hears it, builds a candidate from `release_document`
   and the named secrets, `publish_candidate`. The check built the same
   candidate against the same schema, so a failure here is the
   environment's, not the release's (a secret missing, a source down): the
   old snapshot keeps serving — the ordering rule above means it reads
   nothing the plan removed — and the release says `applied_but_not_served`
   with the error.

### Roll back

`config_publish_again(release)` copies an earlier release into a new one and
publishes it. A schema step it would reverse is planned like any other, so
the ordering rule holds: a column the serving release reads is not dropped by
the rollback; it goes in the release after, once nothing served reads it.

### Secrets

`config_set_secret(name, value)` seals and stores; `config_list_secrets()`
returns names, who and when. `value_from_secret: <name>` resolves at
snapshot build. A source's connection string is a secret; the source is
checked by connecting to it in the applier before publishing.

## What changes in the engine

| Crate | Change |
|---|---|
| `migrations/` | `donat_config` schema, grants for a serving role and an applier role |
| `crates/metadata` | `columns`/keys/indexes on tables; `configuration.yaml`; `value_from_secret`; loading a metadata set from documents in memory (today: a directory) |
| `crates/catalog` | the live shape of owned tables, for the plan |
| new `crates/schema-plan` | desired vs live → ordered steps, each safe/needs-confirmation, rendered DDL; insta snapshots |
| `crates/server` | boot from `current` when `DONAT_CONFIG_SOURCE=database`; `LISTEN` and swap; configuration MCP tools for editors; `donat apply`, `donat config import/export/adopt` |
| `apps/ui` | Configuration screens for editors: documents, diff, check output and plan, publish with confirmations, releases, secrets |
| `plugins/donat/skills` | the agent declares a table's shape in YAML; SQL only as a data change |

## Refusals (conformance first)

- A role not in `editors` lists no configuration tool and gets "tool not found".
- The serving database role cannot update `donat_config.current` or read a
  secret value (a SQL test as that role).
- No HTTP route returns a secret value; `config_list_secrets` has no value
  field.
- A destructive step without confirmation is refused, with the row count.
- A required column over null rows is refused with the count.
- A data change runs once, however many times the release is applied.
- A data change that updates `donat_config.current`, reads
  `donat_config.secret` or grants a role is refused by the database: it runs
  as `donat_data_change`.
- A plan that drops or narrows a column the serving release reads is refused
  and names the release that must come first.
- A release that adds an index is applied; the index is built after the
  transaction, and an index whose build failed is dropped and reported.
- A release that does not build leaves the old snapshot serving.
- Tracking a `donat_config` table is refused at load.
- `X-Donat-Role` naming an editor role the token did not grant is refused, as
  for every role.

## Phases

Writing straight into the deployment comes first; files come last, for the
projects that already have them.

1. **Store, first editor, boot.** *Built (branch `feature/config-store-phase-1`):* the current release is written into a private 0700 directory and handed to the existing loader, so no reader of the loader changed; `configuration.yaml` is read by the store only, and the metadata loader ignores it until phase 2 gives `editors` a meaning. Phase 1 has one database role for every command, as today; the roles above (`donat_serving`, `donat_applier`, `donat_data_change`) arrive with the applier in phase 3, because before it nothing writes `donat_config` except deploy-time commands. Originally: `donat_config`; `donat config init
   --editor <role>` writes release 1 (`version.yaml`, `configuration.yaml`
   naming the editor, the default source) and makes it current — the one
   deploy-time step, as `donat auth user` makes the first person; `serve`,
   `validate` and `migrate` run from the current release.
2. **Editors write the draft.** *Built (`specs/022-phase-2-plan.md`): `donat_config.draft_document`, seven MCP tools, the loader refuses tracking `donat_config`.* MCP tools for the roles in `editors`: read,
   write and delete a draft document, diff against the current release; the
   refusals (a non-editor sees no tool). Editing by meaning starts here with
   the first verbs: add a table, add a column, grant a role.
3. **Applier, publish, swap.** *Built (branch `feature/config-publish-and-apply`):*
   `config_publish` queues the draft (one release waits at a time; the draft
   is not written while it waits; a draft that does not load or names no
   editor is refused at once); `donat apply` checks the queued release in
   process with `validate`'s and `migrate --metadata-dir`'s code for each
   Postgres source, deploys its processes and event triggers, and makes it
   current (`NOTIFY donat_config_current`) or refuses it with the reason on
   the release; each serving process listens, builds a candidate and swaps it
   in, keeping the old snapshot and saying why on the release when it cannot;
   `config_republish` publishes an earlier release again. *Not yet:* the
   check runs against the live database, not a scratch copy (nothing in a
   release runs DDL until phase 4, so there is nothing to rehearse); the
   database roles `donat_serving`/`donat_applier` are not created by the
   engine — a deployment that wants the database to refuse the pointer to
   the serving process grants them itself; a release that changes what is built
   once at start-up — connector instances, `mcp.yaml`'s upstreams, storage,
   processes, cron triggers, event triggers — is served by the process
   starting again: it first builds what start-up builds from the release —
   the connector and storage registries, and the whole engine against them —
   so a restart is known to serve it; then it waits its turn — processes
   stop one at a time (an advisory lock), and one stops only while another
   process says it is ready (`donat_config.serving_process`, refreshed every
   five seconds) or when no other is there — and stops the way `SIGTERM`
   stops it, drained, with exit code 75, and its supervisor (the Docker
   cell's, Kubernetes', a compose `restart:` policy, `on-failure` included)
   starts it on the current release. A process run by hand with no
   supervisor stays stopped. What `serve` refuses about the metadata alone
   (an unset source address, an action with no handler, a transform that
   does not parse) the applier refuses at its check. A
   process that cannot build the release keeps the one before, retries, and
   says why on the release once; only Postgres sources
   are checked by the applier; the applier must run with the serving
   environment (`DONAT_GRAPHQL_UNAUTHORIZED_ROLE`, session settings), or a
   release it accepts may be one the serving processes refuse. One applier
   runs at a time (a session advisory lock); a release whose source cannot be
   reached is not decided but looked at again; a deployment that fails
   part-way puts back the current release's processes and event triggers and
   refuses the release. Originally: `donat apply`, queue, scratch check,
   `NOTIFY`, swap without restart; publish an earlier release again.
4. **Declared schema.** *Part 4a built (branch `feature/config-declared-schema`):*
   a table file's `columns` (name, type from an allowlist, `required`,
   `default` as a literal or `{function: now | gen_random_uuid |
   current_date}`, `generated: identity`) and `primary_key` make the table
   owned; the applier, before it checks a release, plans and runs the
   additive steps in one transaction under `lock_timeout` — create a schema
   and table, add a column (a required one only with a default), drop `NOT
   NULL` — and refuses every other difference (a type change, a column made
   required, a column in the database and not declared) with the reason;
   `config_create_table` and `config_add_column` write the declaration.
   *Part 4b built (branch `feature/config-schema-keys`):* a column's
   `unique` and `references: {table, column, on_delete: restrict | cascade |
   set_null}`, a table's `unique: [[columns]]` and `indexes: [{columns}]`;
   the applier adds the keys it lacks in the publication's transaction (named
   as Postgres names them, `<table>_<columns>_key` / `_fkey`; one over rows
   that break it is refused with what Postgres said) and builds the indexes
   `CONCURRENTLY` after it (one that fails to build is dropped and said; the
   release stays applied); `config_add_index`, and `unique` / `indexes` on
   `config_create_table`. Every unique key is added before any foreign key;
   each key the applier makes carries its declaration (`COMMENT ON
   CONSTRAINT`), and one declared differently later is refused rather than
   skipped; an index left invalid is dropped and built again, and one that
   fails to build is said on the applied release; two declared objects that
   would share a name, and keys or indexes on a tracked table, are refused.
   *Part 4c built (branch `feature/config-schema-checks-renames-drops`):* a
   column's `check` as data (`min`, `max`, `min_length`, `max_length`,
   `one_of` — rendered by the applier, never SQL from the declaration), added
   `NOT VALID` then validated, marked and refused when changed; `renamed_from`
   (expand: the new column added and filled from the old, the old kept);
   `drop_columns: [{name, confirm}]`, dropped last — after the release has
   checked — and only when the count of values matches the confirm, the
   release itself names the column nowhere, and the release being served
   names it nowhere either; while it still does, the drop waits and the
   applier makes it on its next look once the release is served (expand and
   contract); `config_rename_column`, `config_drop_column`. Checks are
   validated, and renamed values copied, after the publication's
   transaction, so the table stays served; a check rows break is taken off
   again and the release refused. Values written to the old column between
   the copy and the swap are not copied. *Table drops (built after 4c):*
   `drop_tables: [{schema, name, confirm}]` on a source in `databases.yaml`,
   written by `config_drop_table` (the table leaves the source's tables, its
   file deleted). The applier marks every table it creates (`COMMENT ON
   TABLE … 'donat: made by the configuration'`) and drops only a marked
   table — one made before the mark existed, or one migrations made and the
   configuration later declared columns for, is never dropped from here —
   only when its row count matches the confirm and the release names it
   nowhere, in any spelling (`notes`, `public.notes`, `[public, notes]`,
   `{schema, name}`); while the release being served still names it, the
   drop waits as a column's does. Every drop, of a column or a table, is one
   statement that locks the table, counts again and reads the mark again,
   and drops only if nothing changed since the count (otherwise SQLSTATE
   `DN001`: the release is refused, or a waiting drop kept and said). `DROP
   TABLE` without `CASCADE`: a foreign key from another table refuses it. *Widened types and required
   columns (built after table drops):* a column whose declared type holds
   every value its type in the database may hold is altered (`smallint` →
   `integer` → `bigint`, an integer → `numeric`, `varchar(n)` → a longer
   `varchar` or `text`, `numeric(p,s)` → more digits before the point or an
   unbounded `numeric`); any other type change — a narrowing — is refused
   with what to do instead (a new column `renamed_from` the old one). An integer widened in place
   rewrites the table under its lock, so above ~100,000 rows it is refused
   (a new column `renamed_from` it instead). A column declared required that
   may be empty in the database is counted at the check — after the
   release's data changes, so one release may fill it and require it — and
   refused with the count (SQLSTATE `DN002`) while a row has no value; it is
   made required (`SET NOT NULL`, counted again in the same statement) once
   the release is served, on the applier's next look, as drops are — the
   release before it may still insert rows without the column. A
   refusal now quotes the database's own message. *Data changes (built):*
   `data/<n>-<slug>.sql` documents run once each, in path order, after the
   schema's additive steps and the release's check, before its drops, over
   `DONAT_DATA_CHANGE_DATABASE_URL` — a login role the deployment creates
   with rights on the application's tables only. The applier refuses one
   that, or any role it is a member of (inherited or not, since `SET ROLE`
   reaches it), is a superuser, bypasses row security, belongs to
   `pg_read_server_files`, `pg_write_server_files` or
   `pg_execute_server_program`, may use the `donat_config` or `donat`
   schemas, or may create in any schema (a function a trigger would run as
   whoever writes the table next). Not `SET ROLE` inside the
   applier's session, which the SQL could `RESET`: the bound is the
   database's whatever the SQL says. Each is recorded in
   `donat_config.data_change`, `started` before and `done` after its
   transaction committed; a failed one is rolled back and forgotten
   — unless part of it committed (SQL that says `COMMIT`; asked of the
   database by transaction id), when it stays `started`; one left `started`
   refuses the release until `donat config data-change
   --forget <path>`, and one that ran and changed is refused (add a new
   one). A release with data changes and no such role is refused. *The scratch check:* not
   built, by decision — platform/011: every refusal is planned before
   anything changes, what runs before the check is additive, data changes
   roll back, destructive and contract steps run after it under their lock;
   a scratch copy would need `CREATEDB` and `pg_dump`, which hosted roles do
   not have, and would add only running the release's tests first. Formerly not yet: `checks`, renames,
   confirmed destructive steps, data changes, the scratch check. Because only
   additive steps run, a release refused after them leaves new tables or
   columns that the serving release does not read. Every check that does not
   need the new tables (the environment, the session settings, the plan of
   every source) runs before anything is changed; a column the database has
   and the declaration does not is left alone (nothing is dropped, so an
   earlier release still checks and is published again); a key column is
   required whatever it says; a lock not granted in time or a lost
   connection leaves the release queued; a column whose default would
   rewrite the table (`gen_random_uuid()`) is not added. Originally: `columns` and friends, the plan, confirmations, data
   changes.
5. **Panel.** Configuration screens from the Donat design system blocks.
6. **Secrets and sources.** *Secrets built (branch `feature/config-secrets`):
   `config_set_secret {variable, value}` keeps a value sealed under
   `DONAT_CREDENTIAL_KEY` (bound to the variable's name) in
   `donat_config.secret`; every process serving from the database opens
   the kept secrets on each look and holds them where credentials read at
   the moment of use look first (`secrets::current`), so a declaration reads
   one as it reads the environment (`value_from_env: APP_STRIPE_KEY`) — no
   `value_from_secret` key was needed. Never returned (`config_secrets`
   lists names), never a `DONAT_` variable, never one the environment sets,
   within `DONAT_METADATA_ENV_PREFIX` when that is set. What is read once at
   start-up (a database URL, an OAuth2 client identity, a connector's
   `base_url`) is read from the kept secrets too, and a release that adds a
   connector or a source is served by the restart above; rotating a kept
   secret that only start-up reads takes effect at the next start.
   What the environment sets stays the environment's on every process (a
   kept secret it also sets is not used, and said); a secret let go on one
   process is let go on every other at its next look. Rotating
   `DONAT_CREDENTIAL_KEY` strands the kept secrets (each is said and left
   out): they are written again under the new key. Sources built (branch `feature/config-sources`): `config_add_source
   {name, url_variable}` connects another Postgres database whose address is
   a variable — a kept secret — and `config_tables` lists every source's
   tables; serving and the applier resolve a source's address through
   `secrets::current`, and the applier deploys processes and event triggers
   only in a source that needs the engine's schema, so a database that is
   only read gets nothing installed. Not yet: connectors from the tools, and
   panel screens for tables, secrets and sources.* `value_from_secret`, adding a database and a
   connector from the panel.
7. **Files, for those who have them.** *Import and export built (branch
   `feature/config-import-export`): `donat config import --metadata-dir
   <dir> [--editor <role>]` makes a directory the first release, or the
   draft when one is current (journalled per document; refused while a
   release waits, for `extends.yaml`, for a directory that does not load or
   names no editor); `donat config export --out <dir>` writes the current
   release, never over a file. Migrations still run with `donat migrate`.
   Not yet: `adopt`.* `donat config import` for an existing
   metadata directory (petshop, pethub, a customer's repository), `export`
   for review and backup, `adopt` for a table whose shape the database holds.
8. **Hosted service.** The control plane stops holding drafts; the console
   is each organization's panel; the provisioner runs `serve` and `apply`.

Each phase is its own pull request with its conformance cases first.

## Open questions

- For a small self-hosted deployment, is one more process too much? The
  decision keeps the applier separate so the DDL credentials never sit in the
  request-serving address space; a single-binary `serve --with-applier` that
  still uses two database roles is the fallback to weigh once phase 2 runs.
- Whether the scratch check copies data samples (catching a required column
  over real nulls before the live attempt) or only the schema plus row
  counts queried from the live database.
