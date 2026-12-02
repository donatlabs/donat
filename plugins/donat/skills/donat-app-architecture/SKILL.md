---
name: donat-app-architecture
description: Use when starting work on a donat application, deciding whether a rule belongs in a SQL migration or in YAML metadata, or reading an unfamiliar metadata directory. Start here before the other donat skills.
---

# Building an application on donat

donat is one Rust binary plus Postgres. You do not write a backend; you declare
one. A request arrives, resolves against a per-role permission, and is answered
by SQL the engine generated. There is no place to put application code inside
the request path, and that is the point.

## The one decision that orders everything else

Every requirement lands in exactly one of two layers:

| Layer | Owns | Changed by |
|---|---|---|
| **SQL migrations** | Tables, columns, types, foreign keys, unique constraints, `CHECK`, indexes — anything that binds *every* writer | `donat migrate`, versioned files, reviewed like code |
| **YAML metadata** | Which tables are visible, to which roles, under which row filters, with which validators, plus rules, commands, processes, connectors and the REST/MCP surfaces | Edited in the metadata directory, loaded at boot |

The test for which layer a rule belongs to: **does it bind every writer, or one
role?** `quantity > 0` is true for a shopper, a wholesale command and a data
fix, so it is a database `CHECK`. `quantity <= 20` is a shopper's basket limit
and must not bind the wholesale command, so it is a per-role `validate` entry.

Getting this wrong is the most common mistake in a donat application. A
constraint in the wrong layer either leaks (a role-specific rule in the
database blocks a legitimate writer) or fails to hold (a universal rule in
metadata is bypassed by any other role).

## When the deployment keeps its configuration in its database

A deployment may serve from releases kept in its own database instead of a
metadata directory (`--config-source database`). Then there are no files to
edit: if your MCP connection lists `config_list_documents`, the release names
your role as one of its editors, and you change the deployment through those
tools.

- Change a table by meaning too: `check` on a column (`{min, max}`,
  `{min_length, max_length}`, `{one_of}` — never SQL), `config_rename_column`
  (the values are copied; the old column stays until dropped),
  `config_drop_column` with `confirm`, the number of values it destroys — the
  applier says the real number when yours differs; say it to the person and
  drop only once they agree. The release that drops a column must name it
  nowhere else; if the release being served still does, the drop waits and
  is made once the new release is served — nothing to do but say so.
- A type is changed by writing the new type in the table's document: a
  widening (`integer` → `bigint`, `varchar(20)` → `text`, more digits in a
  `numeric`) is applied; a narrowing is refused — add a column of the new
  type `renamed_from` the old one instead. `required: true` on a column that
  has empty rows is refused with their count: fill them first, then publish
  again.
- Moving data the declaration cannot say (filling a new column, splitting
  one into two) is a data change: `config_write_document` of
  `data/<NNN>-<what-it-does>.sql`. It runs once, as a role that can change
  the application's tables only, after the release's new columns exist.
  Never edit one that ran — add the next number. The deployment must have
  `DONAT_DATA_CHANGE_DATABASE_URL`; if publishing says it is missing, tell
  the person, it is theirs to set.
- `config_drop_table` drops a table the configuration created, the same
  way: `confirm` is its row count, and every relationship or grant naming
  it goes first. A table the database already had (tracked with
  `config_add_table`) is never dropped from the configuration — say so, and
  untrack it instead if that is what the person means.
- A connector (an outside API) is declared as in a metadata directory —
  `config_write_document` for its declaration — with its credentials kept as
  secrets (`config_set_secret APP_…`) and named by `value_from_env` —
  address and token both. Keep the secrets before publishing: a release whose
  connector names a variable nothing sets is refused, naming it. Publishing
  it restarts the serving process (connectors are built at start-up); that
  is expected, not a failure.
- Change by meaning first: `config_create_table` creates a new table and
  `config_add_column` adds a column to it — no SQL migration, the applier
  creates them on publish; `config_add_table` tracks a table the database
  already has; `config_grant_select` lets a role read columns. A required
  column added to a table with rows needs a default. Use
  `config_write_document` only for what no verb says yet — the document is the
  same YAML a metadata directory holds, at the same path.
- Everything you write lands in a **draft**. Nothing is served until the draft
  is published and applied, so a write that "did nothing" to the API is
  expected until then.
- Before you publish, show the person `config_diff`: every document added,
  changed or deleted, with the text before and after — and publish
  (`config_publish`) only once they agree.
- Publishing queues a release for the applier, which checks it against the
  database. The change is done only when `config_releases` says the release
  is `applied` and `current`; when it says `refused`, read its `outcome` to
  the person, fix the draft and publish again.
- To undo a change, publish the release before it again
  (`config_republish`).
- A grant without a `filter` admits every row. Pass one, or say to the person
  why every row is meant.

If the tools are not listed, either the deployment serves a directory (edit
its files) or your role is not an editor — say so; there is no other way in.

## Metadata directory layout

This is the shape `--metadata-dir` expects. Files compose through the
`!include` tag, which is why the tree can be split by domain without the engine
knowing about the split.

```
metadata/
  version.yaml               # version: 3
  databases/
    databases.yaml           # sources, connection env vars, tables: "!include ..."
    default/tables/
      tables.yaml            # a list of "!include public_<table>.yaml"
      public_<table>.yaml    # tracking + relationships + per-role permissions
  rules.yaml                 # types (enums/objects), rules, decision tables
  commands.yaml              # a list of "!include commands/<domain>/<name>.yaml"
  commands/<domain>/*.yaml
  flows.yaml                 # a list of "!include flows/<name>.yaml"
  flows/*.yaml               # durable processes
  connectors.yaml            # a list of "!include connectors/<name>.yaml"
  connectors/*.yaml
  query_collections.yaml     # saved GraphQL operations
  rest_endpoints.yaml        # URLs bound to saved operations
  mcp.yaml                   # which tables/queries are agent-visible; `context:`, `metrics:`
  knowledge/                 # what an agent is told, published by `context:`
    rules/<id>.md            # one rule per file: front matter, then prose
    examples/<id>.md         # one question and the tool call that answers it
  cubes.yaml                 # a list of "!include cubes/<name>.yaml", published by `metrics:`
  cubes/<name>.yaml          # one cube: measures, dimensions, the roles that may ask
  cubes_test.yaml            # who gets which number, and who gets none
  storage.yaml               # object store, signing, GC, upload limits
```

`knowledge/` is the one place the files are Markdown rather than YAML, and the
one place a stray file stops the deployment: every file there is either a rule,
an example or a `*_test.yaml`. See `donat-api-surfaces`.

`!include` values are written as quoted strings — `"!include tables.yaml"` —
not as bare YAML tags. Copy the spelling from an existing file.

## The declarative surfaces, in the order you build them

Build bottom-up. Each layer is useful on its own, and a layer that is not
needed is simply absent.

1. **Migrations** — the tables exist. See `donat-schema-and-migrations`.
2. **Tables and permissions** — the tables are visible to named roles under row
   filters. At this point GraphQL, REST and MCP already work. See
   `donat-tables-and-permissions` and `donat-validators`.
3. **Rules** — typed enums and expressions, so guards are named and reusable.
   See `donat-rules`.
4. **Commands** — a domain operation as ordered steps in one transaction, with
   guards and an idempotency key. See `donat-commands`.
5. **Processes** — a long-running flow with waits, timers, signals and
   compensation, durable across restarts. See `donat-processes`.
6. **Connectors** — an external HTTP provider as a declared contract with
   bounds, retries and idempotency evidence. See `donat-connectors`.

Files and API surfaces sit beside all of this: `donat-file-attachments` and
`donat-api-surfaces`.

## The deploy pipeline

```sh
donat migrate  --migrations-dir migrations    # DDL, and Process revisions
donat validate --metadata-dir metadata        # metadata vs the real schema
donat serve                                   # reads both, runs neither
```

`validate` exits non-zero on any inconsistency — a permission naming a column
that does not exist, a validator whose expression cannot type-check, a command
step writing an untracked table. **A metadata error is a deploy failure, not a
request failure.** That is deliberate: the engine refuses to serve rather than
discovering the problem on a customer's request.

Run `validate` in CI against the migrated schema. It is the closest thing this
architecture has to a compiler.

## Rules that are never negotiable

**There is no admin role.** Not disabled, not gated behind a flag — the
permission-bypass role does not exist. Every data access, including the ones a
Process makes on your behalf, resolves through an explicit per-role permission.
If a design needs "something that can see everything", the answer is an
ordinary role with an explicit permission on the tables it needs, and a review
of why it needs them.

A role is established by a verified JWT or an authentication hook, and by
nothing else. `X-Donat-Role` only picks between roles the token already
granted; a request that carries no token at all runs as
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` when one is configured, and is refused when
none is.

**There is no runtime configuration API.** No `run_sql`, no metadata mutation
over HTTP. If a change is not in a migration or in the metadata directory, it
does not happen. Anything proposing otherwise is a design error.

**Nothing that a permission decides may be re-decided in a client.** A row
filter that a UI also enforces is fine; a row filter that *only* a UI enforces
is a hole. The API is the security boundary because there is no other one.

## Reference implementation

[`examples/petshop`](https://github.com/donatlabs/donat/tree/main/examples/petshop) is the worked application: 11 durable processes, 73
commands, 60 rules and 10 decision tables over 41 declared types, 5 connectors,
file attachments, REST endpoints and MCP tools. It runs under
`docker compose up` and is exercised end to end over HTTP in
[`crates/conformance`](https://github.com/donatlabs/donat/tree/main/crates/conformance).

When a pattern here is ambiguous, read the petshop file it points at. The
example is the specification; this skill is the map.

> One stale note: [`examples/petshop/README.md`](https://github.com/donatlabs/donat/tree/main/examples/petshop/README.md) still says its declarative YAML
> "is not currently runnable". That caveat predates the runtime — `commands`,
> `rules`, `processes` and `connectors` each have conformance suites, and
> the tests beside each flow ([`examples/petshop/metadata/flows/*_test.yaml`](https://github.com/donatlabs/donat/tree/main/examples/petshop/metadata/flows))
> drive the petshop end to end. Trust the tests.
