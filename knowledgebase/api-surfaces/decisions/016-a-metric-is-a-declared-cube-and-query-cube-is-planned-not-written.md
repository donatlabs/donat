---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A metric is a declared cube, and `query_cube` is planned, not written

## Context

An agent connected to a deployment can read rows through the tools `mcp.yaml`
publishes, and since
[[015-engine-owned-context-tools-are-published-through-mcp-yaml]] it can read
what the business knows. What it cannot get is a number. "Revenue by month, per
status" is today a page of rows the model adds up itself, or a saved GraphQL
aggregate somebody wrote per question, and the v2 surface has no grouping at
all: `<table>_aggregate` computes over one whole row set
(`FieldValue::Aggregate`), with no `GROUP BY`, no date truncation and no order
by an aggregate.

Four facts shaped the answer.

- **donat formats no user text into SQL**, and everything above `sqlgen` is
  SQL-free (`crates/ir`). A measure written as a SQL expression breaks both.
- **Every read passes one choke point.** `Planner::permission_predicate` is the
  role's row filters, AND the tenant predicate
  ([[declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered]]),
  AND the in-tenant grants
  ([[declarative-saas/decisions/098-a-compiled-role-is-the-shape-and-a-grant-is-the-scope]]).
  A number computed anywhere else is a number computed over rows nobody
  bounded.
- **The engine never sets the session time zone.** `date_trunc` over a
  `timestamptz` therefore answers in whatever zone the database server
  defaults to, and a month would be a different month on another server.
- **MCP execution goes through GraphQL**
  ([[007-explicit-mcp-publication-metadata]],
  [[005-allowlist-and-jsonrpc-notification-semantics]]), and a metric's result
  keys are computed per request (`ordered_at__month`), which no static GraphQL
  output type can express.

The behaviour was not designed from nothing. WrenAI
([Canner/WrenAI](https://github.com/Canner/WrenAI), Apache-2.0), read at one
commit in [[platform/research-wrenai-deep-read]], declares *cubes* — measures
over a base object, grouped by dimensions and time grains — and serves them
through three tools, `list_cubes`, `describe_cube` and `query_cube`. Its
request vocabulary, its validation and messages, and its tool shapes transfer.
Its SQL builder does not: it interpolates the declared expressions and the
request's values as text.

## Decision

**A deployment declares its numbers in `cubes.yaml`, and publishes the three
tools that serve them with a `metrics:` section of `mcp.yaml`.** A cube names a
tracked table, its measures, its dimensions, its time dimensions and the roles
that may ask. The engine proves at deploy time that every listed role may
aggregate the table and select every column the cube reaches, and plans each
request into one Postgres statement through the IR, under the caller's row
filter, tenant and grants, with the response assembled in Postgres.

The choices inside that, each of which could have gone the other way:

**A cube is one optional list file, read like every other section.**
`cubes.yaml` loads with the section loader, takes `!include cubes/<name>.yaml`
for a file per cube, and composes under `extends:` by appending; the same cube
name twice, in one directory or across two, is refused. A malformed cube
refuses the load — the reference skips the file — because a declaration that
parses to nothing is the defect
[[declarative-saas/decisions/034-a-declaration-the-runtime-ignores-is-a-defect]]
names. For the same reason cubes without `metrics:` are refused, and `metrics:`
without a cube.

**`metrics:` is a section of its own, not `context:`.** ADR 015 promises that
no context tool runs SQL, reads a row or reads a tenant claim; `query_cube`
does all three. One list meaning both "may read deploy-time text" and "may read
numbers computed from rows" would break a property a reviewer relies on. The
cost is a second list to keep in agreement. The tool names `list_cubes`,
`describe_cube` and `query_cube` are reserved whether or not the section
exists.

**A measure is typed; there is no SQL in a cube.** A measure is one of six
aggregate functions — `count`, `count_distinct`, `sum`, `avg`, `min`, `max` —
over a column, optionally narrowed by a `filter` in the permission-filter
language, or a `ratio` of two such measures. A dimension is a column, reached
directly or through at most three **object** relationships; an array
relationship is refused, because a dimension through one multiplies rows and
silently inflates every sum. A quantity derived from several columns is
declared where the analyst's other definitions live — a `GENERATED ALWAYS AS …
STORED` column in a migration, or a tracked view — and the measure sums it. The
types an agent is shown are computed from the catalog, never declared: a
declared type the engine cannot trust is a second source of truth.

A measure's `filter` compares the table's own columns only: no relationship,
no `_exists`, no session variable. A session variable would make a measure's
meaning depend on the caller, which is the select permission's job; a
relationship would read a related table outside the role's row filter for it.
A `ratio` casts both sides to `numeric` and divides by `NULLIF(…, 0)`, so two
integer counts do not divide as integers and a zero denominator is a null
rather than a failed statement. A ratio may not name a ratio, so the cycle the
reference checks for cannot be declared.

**`allow_aggregations: true` is the gate.** The flag already means "this role
may aggregate this table" and gates the GraphQL `_aggregate` roots; a cube is
one more way to aggregate, and the analyst reads the decision in one place. The
coupling is real and accepted: setting the flag for a cube also publishes
`<table>_aggregate` to the role over GraphQL.

**A column a role cannot select is refused, never allowed aggregate-only.**
`count` grouped by a hidden column enumerates its values; `sum` over a hidden
column grouped down to one row returns the value; a filter on one counts the
rows above a threshold. There is no aggregate-only form of a hidden column that
does not leak it. So for every role a cube lists, every column the cube reaches
— each measure's column and filter columns, each dimension's column, and the
table at every relationship hop — must be selectable by that role, and a cube
that would need otherwise does not deploy. A request filter may only name a
declared dimension, so a request cannot probe a column the cube does not name
either.

**A cube lists its roles by exact name.** A role is in a cube's view when
`metrics.permissions` admits it, with the semantics of `permissions` on any
published tool, and the cube's own `permissions` names it. The second match is
exact, not the inherited expansion: every listed role is proven against its
own permissions, and an inherited role sees the union of its parents' rows,
which a proof for one parent does not cover. An inherited role that should
query a cube is listed itself.

**A number that means something different per role says so.** `sum(revenue)`
is the shop's revenue for staff and one customer's spend for a customer. Every
`permissions` entry therefore carries `rows: own` or `rows: shared`, and the
engine checks the word rather than believing it, with the analysis
[[declarative-saas/decisions/099-an-unbounded-permission-says-so]] introduced:
`own` when the role's select filter on the cube's table binds the caller, and
for an inherited role when every parent's does; `shared` otherwise. A mismatch
refuses the load and names the fix. The declaration is required on every
entry, not only under `unbounded_permissions: declared`: a cube is new
metadata, so no exported v2 project can be broken by it. A role served through
in-tenant grants must declare `own`: a grant narrows its rows per caller at
run time, whatever its filter says.

**Rows are bounded before anything is aggregated, at the one choke point.**
`Planner::plan_metric` builds its predicates with the functions every other
read uses and nothing else: the base table's `permission_predicate`; at each
relationship hop the remote table's own `permission_predicate`, exactly as an
object-relationship field gets, so a related row the role cannot see yields a
null dimension value, never a hidden one; and an inherited role's per-column
guard on every column a member reads. Nothing in a cube mentions the tenant.
The select permission's `limit` does not cap a cube, for the reason it does not
cap `<table>_aggregate`: it bounds rows a client sees, not computations over
them.

**`query_cube` is planned into the IR, not written as GraphQL.** It is the
first engine-owned tool that executes a statement, and it does so through a new
IR root, `RootField::Metric`, rendered by `sqlgen` into one statement — the
same planner choke point and the same executor as GraphQL, without a GraphQL
document. What ADR 007 actually protects stays true: `mcp.yaml` grants no data
permission (`allow_aggregations` and column selectability are the table's), and
there is no bypass. Because it executes no GraphQL document, `query_cube`
refuses every call while the query allowlist is on, with the existing `query is
not allowed`: ADR 005 says the allowlist is never bypassed, and failing closed
is the only reading of that for a tool with no document to allowlist.
`list_cubes` and `describe_cube` read no rows and are unaffected.

**The statement is one statement, and Rust never touches a row.** The innermost
select projects one row per visible base row, with the permission predicate as
its `WHERE` and each related value a correlated scalar subquery carrying its
table's own predicate. The next filters, groups, orders and limits to the cap
plus one. The outermost numbers the groups, aggregates those under the cap into
`rows` and computes `truncated`. Member names appear only as JSON keys;
identifiers and literals go through the `sqlgen` helpers; a zone is a validated
IANA name and a grain an enum.

**A day is a day somewhere, and the cube says where.** A time dimension over a
`timestamptz` column must declare `time_zone`; over a `date` or `timestamp`
column it must not, because nothing would read it. Buckets and range bounds
are computed on the wall-clock value in that zone, so an order placed at 23:30
on 31 January in New York is in January for a cube that says New York and in
February for one that says UTC, on every server. A plain dimension over a
`timestamptz` column is refused for the same reason: it has no zone to read a
filter value in, and the declaration that has one is a time dimension. A week
starts on Monday and a quarter is a calendar quarter.

**Filter values are typed, and `LIKE` is literal.** The reference renders every
filter value as a string literal and `contains` as an unescaped `LIKE`. Here a
value is parsed against the dimension's type before anything is planned,
`contains` and `starts_with` are refused on a column that is not text, and `\`,
`%` and `_` are escaped before the wildcard is added, so `contains: %` matches
a literal percent sign.

**A page is a page.** With no order asked for, rows are ordered by the first
time dimension, as the reference does; with one, by the outputs named; and in
both cases then by every remaining grouped output, ascending. The reference
leaves ties to the database, which makes `truncated` and `offset`
non-deterministic. Null ordering is written out — `ASC NULLS LAST`, `DESC NULLS
FIRST` — so a snapshot pins it. The reference's row numbers stay: 1,000 by
default, 10,000 at most, and no ceiling on `offset`.

**No generated SQL is returned.** The reference's `sql_only` is not accepted.
A generated statement carries the caller's row filter, tenant id and session
values, and donat has no SQL surface.

**Postgres only.** A cube over a SQLite, MySQL or ClickHouse source is refused
at load.

**Unknown and forbidden are one answer.** A cube that does not exist and a cube
outside the caller's view both get `Cube '<name>' not found.`, without the
reference's list of known cubes, which would enumerate what the role may not
use.

**Where the upstream is named.** The same rule as ADR 015: this decision, the
porting register (`WRENAI-METRICS`, `WRENAI-METRICS-SQL` and `PORT-2026-010` …
`PORT-2026-016` in
[[declarative-saas/reference-porting-register]]) and `THIRD_PARTY_NOTICES.md`,
and nowhere else. A Rust file holding translated code carries the one neutral
line pointing at the notices. The register is the port table: which function
was translated from which lines, at which hash, with which adaptation — and
that the SQL builder was read for its contract only (select order,
`<name>__<grain>`, grouping by every non-measure output, the default order, the
half-open range, limit and offset) and re-implemented against donat's IR.

## Alternatives

| Option | Why Not |
|--------|---------|
| Publish the three tools under `context:` | The context tools promise to run no SQL and read no row ([[015-engine-owned-context-tools-are-published-through-mcp-yaml]]); `query_cube` does both. One list would mean two different grants. |
| A measure is a SQL expression, as in the reference | User text formatted into a statement, and an expression the engine cannot prove a role may read the columns of. A generated column in a migration says the same thing where the rest of the schema is said. |
| A GraphQL root per cube | The result keys depend on the request's grain, so there is no static output type; and grouping would be a new GraphQL surface, which is a separate decision. |
| Run `query_cube` as a generated GraphQL document, as every other MCP tool does | The v2 surface has no `GROUP BY`. The document would be many `_aggregate` calls stitched in Rust — row-by-row assembly outside Postgres, and several statements. |
| Let a role aggregate a column it cannot select | Grouping, a one-row group, or a threshold filter each return the hidden value. |
| The cube's own `permissions` as the only grant, without `allow_aggregations` | Two places that say who may aggregate a table, and a cube could hand out an aggregate the table's permission never allowed. |
| Infer `rows` instead of declaring it | The analysis would still run, and the reader of the cube — and of `describe_cube` — would not be told whose rows a number counts. The word is for them. |
| Expand a listed role through inheritance, as `permissions` on a tool does | The deploy-time proof is per role; an inherited role's rows are a union no single parent's proof covers. |
| Default a `timestamptz` time dimension to UTC | A month boundary nobody chose. The analyst is the one who knows which month the business means. |
| Refuse `metrics:` at boot when the allowlist is on | The allowlist is a flag of the environment, the section a declaration in metadata; a metadata directory would load on one server and not on another. Refusing each call is what MCP data tools already do. |
| Lower the row maximum so a result can never exceed the 1 MiB ceiling | The reference's numbers are the interface an agent written against it expects; a result over the ceiling is an error that says so. |
| Return the generated SQL on request | It carries the caller's filter, tenant and session values, and the change gate exists to keep donat without a SQL surface. |
| Credit the upstream beside each translated function | The owner's rule keeps the reference's name out of source, identifiers, messages and keys; three documents hold the record. |

## Consequences

An analyst says "revenue by month, per status, for staff; a customer sees their
own", and the agent writes one cube and one line of `mcp.yaml`. The analyst can
read the result and see the requirement in it: the measure, the grain's zone,
the roles, and for each role whose rows the number counts.

What it costs:

- **A cube couples to `allow_aggregations`.** Admitting a role to a cube means
  that role can also run `<table>_aggregate` over GraphQL. A deployment that
  wants the metric without the root has no way to say so yet.
- **A derived measure is a migration.** "Revenue is quantity times price" is a
  generated column before it is a measure. That is the product rule, and it is
  one more file than the reference needs.
- **A zoned range does not use an index on the raw column.** Filters and
  buckets sit on the projected wall-clock value. An expression index declared
  in a migration serves it; pushing a range down onto the raw column is a later
  optimisation.
- **A related dimension is a correlated subquery per row**, and a path of three
  hops is three nested ones. It is one statement and it is correct under each
  hop's permissions; it is not the cheapest join.
- **`query_cube` is unavailable under the query allowlist.** A deployment that
  turns the allowlist on turns the metric tool off, as it turns MCP data tools
  off.
- **A second place to keep roles in agreement.** `metrics.permissions` and each
  cube's `permissions` are checked against each other at load, so the
  disagreement is a refusal and not a silence, but it is still two lists.
- **MCP has an execution path that is not GraphQL.** ADR 007's sentence
  "execution still goes through GraphQL" now has one named exception, and any
  later engine-owned tool that executes a statement has to argue for itself the
  same way.
- **Provenance grows.** Seven more port records and a behaviour reference to
  keep true against one upstream commit.

The work lands in slices: the declaration and its load-time rules, the proof
against the catalog at boot and in `donat validate`, the IR root and its
statement, planning under the role, the tenant and the grants — and then the
three tools, the cubes in the context tools, and the example application. The
register says which translated function has landed with green evidence and
which is only planned.
