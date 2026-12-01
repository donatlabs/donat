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
| The serving process | read the current release and the secrets it names | database grants, no code path that writes |
| The applier | make a release current, run the schema plan and data changes | its own database role and the credential key |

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
| `release` | `number` (serial), `digest`, `status` (`queued`, `checking`, `refused`, `current`, `superseded`), `check_output`, `plan jsonb`, `confirmed_steps`, `created_by`, `created_at`, `applied_at` | insert (`queued`) through publish; read | update status, output, plan |
| `release_document` | `release`, `path`, `content` — frozen copy | read | read |
| `current` | one row: `release` | read | **only writer** |
| `secret` | `name`, sealed value (AES-GCM, `DONAT_CREDENTIAL_KEY`), `set_by`, `set_at` | insert/replace through `set_secret`; no read of the value | read |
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
| create table, add nullable column, add column with default, add index (`CONCURRENTLY`), add check `NOT VALID` then validate | ✓ | |
| widen a type (`varchar(20)` → `text`, `int` → `bigint`) | ✓ | |
| rename (declared `renamed_from`) | ✓ | |
| make required, add unique, add foreign key over existing rows | ✓ when the check finds no violating row | ✗ otherwise — refused, with the count |
| drop column, drop table, narrow a type | | ✓ with the number of non-null values / rows it destroys |

A column or table present in the database and absent from an *owned* table's
declaration is a drop, shown as such — never applied silently. A table not
declared at all is left alone.

### Data changes

`data/<n>-<slug>.sql` in a release: SQL run once, in the publication's
transaction after the schema plan, recorded in `donat_config.journal` with
its digest so it never runs twice. It is for moving data and for what the
declaration cannot say (an extension, a view, a trigger). The check runs it
against the scratch copy first.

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
3. Scratch: clone the schema (`CREATE DATABASE … TEMPLATE` of a schema-only
   copy, or a schema in the same database for a small one), apply the plan
   and data changes, `validate` the release against it, run the release's
   `*_test.yaml` (the `donat test` runner, in process).
4. Refused → `status = refused`, output verbatim, nothing else changes.
5. Admitted and every destructive step confirmed → apply the plan and data
   changes to the live database under `lock_timeout`, set `current`,
   `status = current`, previous → `superseded`, `NOTIFY donat_config_current`.
6. Each `donat serve` hears it, builds a candidate from `release_document`
   and the named secrets, `publish_candidate`. A failure to build keeps the
   old snapshot and writes the error to the release
   (`applied_but_not_served`) — the database already has the new shape, which
   is always additive or confirmed, so the old snapshot still serves.

### Roll back

`config_publish_again(release)` copies an earlier release into a new one and
publishes it. A schema step it would reverse is planned like any other (a
column added since is a confirmed drop).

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
- A release that does not build leaves the old snapshot serving.
- Tracking a `donat_config` table is refused at load.
- `X-Donat-Role` naming an editor role the token did not grant is refused, as
  for every role.

## Phases

Writing straight into the deployment comes first; files come last, for the
projects that already have them.

1. **Store, first editor, boot.** *Built (branch `feature/config-store-phase-1`):* the current release is written into a private 0700 directory and handed to the existing loader, so no reader of the loader changed; `configuration.yaml` is read by the store only, and the metadata loader ignores it until phase 2 gives `editors` a meaning. Originally: `donat_config`; `donat config init
   --editor <role>` writes release 1 (`version.yaml`, `configuration.yaml`
   naming the editor, the default source) and makes it current — the one
   deploy-time step, as `donat auth user` makes the first person; `serve`,
   `validate` and `migrate` run from the current release.
2. **Editors write the draft.** MCP tools for the roles in `editors`: read,
   write and delete a draft document, diff against the current release; the
   refusals (a non-editor sees no tool). Editing by meaning starts here with
   the first verbs: add a table, add a column, grant a role.
3. **Applier, publish, swap.** `donat apply`, queue, scratch check,
   `NOTIFY`, swap without restart; publish an earlier release again.
4. **Declared schema.** `columns` and friends, the plan, confirmations, data
   changes.
5. **Panel.** Configuration screens from the Donat design system blocks.
6. **Secrets and sources.** `value_from_secret`, adding a database and a
   connector from the panel.
7. **Files, for those who have them.** `donat config import` for an existing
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
