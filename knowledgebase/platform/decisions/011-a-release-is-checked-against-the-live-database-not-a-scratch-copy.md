---
type: decision
status: accepted
date: 2026-12-02
features:
  - "[[configuration-as-a-product]]"
---

# A release is checked against the live database, not a scratch copy

## Context

Spec 022 planned a *scratch check*. Before a release touched the live
database, the applier would copy the live schema into a separate database
(`CREATE DATABASE … TEMPLATE` of a schema-only copy). There it would apply
the plan and the data changes, validate the release, build the serving
candidate and run the release's `*_test.yaml`. Only then would it repeat the
same steps on the live database. The spec left one question open: copy data
samples, or only the schema?

By the time everything else in the plan table was built, the live attempt
had become safe to refuse on its own:

- Every step is planned, and every refusal the plan can give is given,
  before anything changes.
- The steps that run before the check are additive: tables, columns,
  widened types, keys, checks added `NOT VALID`. A release refused after
  them leaves what the serving release does not read.
- Data changes run in a transaction, as a role bounded by the database. A
  failure rolls back; a part-way commit is detected and never rerun.
- Destructive and contract steps run only after the check: column and table
  drops, and columns made required. Each is one statement that locks the
  table and counts again. Each waits until the release that needs it is
  served.

A scratch copy also costs something concrete. It needs `CREATEDB`, which
the organization roles of the hosted Docker cell do not have, and which
managed Postgres services often withhold. It needs `pg_dump` in the engine
image, or an introspect-and-recreate path that would be a second schema
writer to keep in step with the first. A schema-only template still cannot
be taken from a database other sessions are connected to.

## Decision

The applier checks a release against the live database, as described above,
and does not build a scratch copy. The spec's *Not yet: the scratch check*
becomes *not built, by this decision*.

What a scratch copy would still add is **running the release's own tests
before it is applied**. That remains a gap. Until a deployment wants it
enough to grant `CREATEDB`, the owner runs `donat test` against the draft
on their own stand.

## Alternatives

| Option | Why Not |
|--------|---------|
| Scratch database from a schema-only `pg_dump` | Needs `CREATEDB` and `pg_dump`. Hosted cells have neither, so the check would be a feature only some deployments could use, and the refusals it adds over the live plan are the release's tests only |
| A scratch *schema* beside live data | The spec already rejected it: a data change or a test with schema-qualified SQL reaches real rows |
| Run the release's tests against the live database | Tests write rows; the live database is the customer's |

## Consequences

- A release is never rehearsed: its tests run only where the owner runs
  them.
- Nothing about a deployment's privileges has to change for configuration
  to work. That matters most for the hosted service, where one organization
  is one database role.
- If tests before apply become wanted, the place for them is an optional
  `DONAT_SCRATCH_DATABASE_URL` (a server the applier may `CREATE DATABASE`
  on). That would be an addition, not a change to this check.
