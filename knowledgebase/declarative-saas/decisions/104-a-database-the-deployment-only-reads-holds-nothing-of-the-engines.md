---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[declarative-saas]]"
---

# A database the deployment only reads holds nothing of the engine's

## Context

Every Postgres source had to carry the engine's runtime schema (`donat.*`).
At boot, `serve` verifies two things in each source, and refuses to start
when either is missing:
- `donat.check_violation`, which a permission check calls when it refuses a
  write;
- the Process tables.

The conformance harness migrated every source for the same reason.

For a database the application owns, that is right. For a company's own
database, connected so that its tables can be read (ADR 103,
`donat introspect`; the hosted service's connections), it is wrong. Meeting
the requirement means installing a schema, functions and tables into a
database the company runs, through a role that should only read, before
anybody has asked for a single write. The rule the analyst and their
assistant are given says the opposite: never change a database the company
already runs.

What actually needs the schema is narrower. In the SQL the engine
generates, `donat.*` appears only where something is written: a refused
write permission, a validator, a command's guard, a file upload's budget.
A query does not use it. Processes, commands and event triggers keep their
state in it, and so do attachments and tracked functions, which may write.

## Decision

A Postgres source needs the engine's runtime schema when:
- the engine keeps its own rows there: the source named `default`, else the
  first source (`engine_rows_source`, the one rule `serve` also uses for its
  sessions and journals);
- one of its tables has a write permission, direct or for a command;
- one of its tables has an event trigger or an attachment;
- it tracks a function;
- a command or a process runs on it.

Every other source is one the deployment only reads. `serve` verifies
nothing of the engine's in it, and loads no Process catalog from it.

A source that does need the schema and lacks it is refused as before, now
naming the source and why it needs the schema. The refusal also says what
to do: migrate it, or, unless it is the engine's own source, grant only
reads there.

`source_needs_engine_schema` decides this, and the boot uses it. The
conformance harness can leave a source unmigrated, and two cases prove the
rule:
- a read-only source with nothing of the engine's in it is served, its rows
  are answered, and serving installs nothing there;
- the same source with an insert permission is refused, in the words above,
  and nothing is installed there either.

## Alternatives

| Option | Why Not |
|--------|---------|
| Install the schema into every source, as before | A company's database gains objects nobody asked for, written with a role that should only read. Connecting a database would mean changing it. |
| A new declaration, `read_only: true` on a source | It repeats what the permissions already say, and could disagree with them. The permissions are the declaration. |
| Check lazily, at the first write | The boot would admit a deployment whose first write fails at request time. Refusing at boot keeps the failure a deploy-time one. |

## Consequences

- A company's database can be connected and read with a role that may only
  `SELECT`, and nothing is installed in it. This is what `donat introspect`
  and the hosted service's connections assume.
- Granting a write on such a source is a decision with a visible
  consequence: the next boot asks for the engine's schema there, by name.
- The harness's `Suite::without_engine_schema` exists for this rule's tests.
  Every other suite keeps migrating every source.
