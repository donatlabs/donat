---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[declarative-saas]]"
---

# An existing database is found by a deploy-time command, and granted by a person

## Context

A tracking file per table is the declaration the engine plans from: the table,
its relationships, its permissions. For a schema the analyst's agent creates
through migrations, writing it is part of the same act. Most companies arrive
with a database instead, sometimes hundreds of tables in it, and the first
thing they expect is that its tables are found, not retyped.

An agent can retype them, from `\d` output or a dump. It gets the mechanical
part wrong in the ways mechanical work goes wrong: a composite key written as
two relationships, a name that collides with a column, a partition tracked
beside its parent, a view forgotten. None of that needs judgment. The part
that does need judgment is who may see what, and no tool can decide it.

## Decision

`donat introspect --metadata-dir <dir> --source <name>` is a deploy-time
command, like `migrate`, `validate` and `mcp pin`. It reads a declared
Postgres source's catalog with the reader the planner uses and writes, for
every relation the source does not yet track:

- one `<schema>_<table>.yaml` with the table and its relationships. Object
  relationships come from its foreign keys and array relationships from the
  keys that point at it, among the tables tracked once the run is done.
  Names are deterministic: the column without `_id`, the referencing table's
  plural, and `<name>_by_<columns>` on a clash;
- the `!include` line in the source's `tables.yaml`.

Each file also carries what the database already says and what a GraphQL
schema needs:
- the table's and the columns' comments (`configuration.comment`,
  `column_config`);
- a `custom_name` or `custom_column_names` entry for a name a GraphQL schema
  cannot carry, or for one two tables would share;
- a `manual_configuration` that names the target table, where one column
  set points at two tables.

File names are lower-case letters, digits and `_`, unique on disk. The
command skips the engine's own tables (`refinery_schema_history`),
partitions, which belong to their parent, and relations an extension owns. A
tenanted source is told which new tables lack the tenant key before anything
is written. Everything is decided before the first file is written, and a
failure takes back what was written.

It writes **no permission**. A tracked table nobody was granted is refused to
every role, so the command can never make a row visible. Granting is the
analyst's decision, written by their agent with the test beside it.

It never rewrites an existing file. A second run writes only what is new, and
a relationship an existing file would need is left to whoever owns that file.
It reads the shape and nothing else: names, types, keys, comments, and the
planner's row estimate (`--summary`, for the agent to describe the database
in words). `--check` writes nothing and exits non-zero on drift, for CI.

The source must be declared first, with its URL from the environment and a
tables file (`tables: "!include <name>/tables/tables.yaml"`). The command
refuses an inline list or a missing one, with the line to write. It runs no
migration and suggests none: a company's database is changed by the company.

## Alternatives

| Option | Why Not |
|--------|---------|
| The agent writes tracking files from a schema dump | Mechanical work done by judgment is wrong in mechanical ways; a deterministic command is right the first time, and the agent's turns go to the permissions |
| Track every table automatically at boot | A runtime configuration surface by another name, and a table would appear without anybody having read it |
| Write a default permission (`select` for some role) | It would make rows visible that nobody decided to show; refusal is the only safe default |
| An HTTP route or an MCP tool that introspects | A route into a database's catalog is a management API; this is a deploy-time step, as `migrate` is |
| Rewrite existing files to add missing relationships | A person's edits would be lost, and the second run would no longer be a no-op |

## Consequences

- Adopting donat over an existing Postgres database is: declare the source,
  run `introspect`, then grant. The skill `donat-tables-and-permissions` says
  so.
- The hosted service runs the same command in an organization's namespace
  for a database the person connects.
- Postgres only. MySQL, SQLite and ClickHouse have catalog readers, and each
  joins when someone needs it.
- The catalog reader now ignores the copies of a foreign key that Postgres
  keeps on each partition (`conparentid <> 0`). Before this change a key to
  a partitioned table could resolve to one of its partitions. Every planner
  that reads foreign keys gains the same fix.
- Composite foreign keys list their columns in name order, since the catalog
  keys them by name. The engine matches a key by its column set, so the order
  carries no meaning.
