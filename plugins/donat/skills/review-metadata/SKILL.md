---
name: review-metadata
description: Use when the user runs /donat:review-metadata, or asks to review, audit or check a donat metadata directory — finds permission holes, constraints in the wrong layer, unbounded steps and unreachable process branches.
allowed-tools: Read Glob Grep Bash
metadata:
  argument-hint: "[path to metadata dir, or a file]"
---

Review the donat metadata in $ARGUMENTS (default: `metadata/`).

Use the `donat-metadata-reviewer` agent if it is available; otherwise do the
review inline. Load `donat-tables-and-permissions`, `donat-validators`,
`donat-commands`, `donat-processes`, `donat-connectors` and
`donat-api-surfaces` as needed.

Report findings ranked by severity, each with a `file:line`, what goes wrong,
and the concrete input or sequence that triggers it. **Do not report style.**
If nothing is wrong, say so plainly rather than manufacturing findings.

Look for, in this order:

**Access**
- A `filter: {}` or `columns: "*"` that grants more than the role's purpose —
  especially `"*"` on a table whose columns will grow.
- An unbounded permission with no `unbounded:` reason. If the directory sets
  `unbounded_permissions: declared` the loader catches it; if it does not, list
  them anyway — that list is the review. Say which look deliberate and which
  look forgotten, and remember that a non-empty static filter like
  `{status: {_eq: 'paid'}}` is just as unbounded as `{}`.
- An `unbounded:` reason that is *wrong* rather than missing — `operator` on a
  role that is a person's own data, or `worker` on a role people log into.
  The engine checks that a reason is present and not stale; whether it is the
  right reason is what a reviewer is for.
- An insert `check` that does not bind the row to the caller's session, where a
  preset plus `columns: []` would make forgery inexpressible.
- An update with a `check` that merely repeats its `filter`, so a row can be
  edited into a state the role could not have created.
- Any role named `admin`, or any comment describing a permission as a bypass.
  There is no admin role; this is a blocking finding.
- A published MCP tool or REST endpoint whose role has no matching table
  permission.

**What an agent is told**, where `mcp.yaml` has `context:` or `knowledge/`
exists. The engine already refuses a file whose `applies_to` or whose example
call a named role cannot reach; what it cannot judge is below.
- Prose that tells a role about data its tools do not reach: a rule body, or a
  `comment` on a published table or column, naming a column or a table no tool
  published to that role returns. `applies_to` is checked, prose is not — read
  each rule as each role in its `roles:`.
- `roles:` wider than the audience: a pricing or staff-procedure rule that
  also names `customer`, usually because it has no `applies_to` for the engine
  to hold it to.
- An example that is true for only one of the roles it names — the same tool
  returns different rows to each, so "which are for sale?" answered by a
  catalogue search is wrong for a role that sees every row.
- `context.instructions` carrying anything that is not public: it is served
  before authentication. Likewise the unauthenticated role in
  `context.permissions`, which makes every file naming it public — deliberate,
  or forgotten?
- No case in `knowledge/knowledge_test.yaml` where a role a rule or example
  does not name asks and is not told it, or no such file at all.
- `context.store_query` naming a role people share a login for — a kiosk, a
  service account, one token for a team. A stored pair belongs to a subject,
  so everyone behind that subject shares one memory, and what one of them
  asked is recalled for the others. Check what the block's `subject` variable
  (default `X-Donat-User-Id`) really holds for that role: the loader refuses
  a role variable and the tenant variable there, and can see no further — a
  department, a device or a team id loads, and is the same finding.
- A knowledge example whose `source` passes for agent-written — `Agent`,
  `agent-stored`, `assistant` — or one dumped from memory and reviewed in name
  only: its `source` changed and nothing else — `roles:` wider than who stored
  it, a person's name or id left in `question` or `arguments`, a `source` that
  is the dump's marker respelled (`Stored Query`, `stored-query`). The loader
  refuses the exact label `agent` and an untouched `source: stored query`; it
  cannot tell whether the file was read.
- `context.store_query` with no case in `mcp_test.yaml` where another person
  in the same role asks and is not shown the pair, or no such file.
- Notes under an example's front matter that say more than the example's
  roles should be told. They are served, as `notes`, to every role the file
  names. And guidance that matters beyond that one call left there instead of
  in a rule: an agent reads it only if it finds the example.
- A published tool name with a dot or any character outside letters, digits
  and `_`: some MCP clients refuse it and some drop the tool without a word.

**Calls that wait for a person**, where a tool in `mcp.yaml` declares
`approval:`. The engine refuses a `by` that admits only the asking role, an
approver who could not plan the call, `when` on a table tool and approval of
an action; what it cannot judge is below.
- A supervised tool whose write another tool can also make: a table tool, a
  second saved mutation or a command published to the same roles that writes
  the same table and column without `approval:` — or GraphQL or REST mounted
  over the same permission. Approval supervises one tool, so the agent takes
  the other route. The fix is a command and a command-only permission for the
  column (`command_update_permissions`), with the column taken out of the
  ordinary permission — or, for GraphQL and REST, a deployment that does not
  serve them (`DONAT_GRAPHQL_ENABLED_APIS=mcp`). `donat validate` prints a
  `warning: $.mcp.approval: tool ... can make the same write without it
  through ...` line for each route it sees and still passes: read every
  warning line, not only the exit code. A re-pricing or any other edit of a
  column the command's guard compares with is a route too (re-price, sell,
  re-price back).
- A `when` argument nothing binds to the row: the rule reads `price` or
  `amount` as the agent sent it, and no guard of the command asserts it equals
  the row's value — so "at 1 dollar" passes under the threshold.
- An argument whose session holds a credential: a kept call stores the
  requester's whole session for up to 37 days, and `donat tenancy export`
  writes it out. An authentication hook that puts a token in a session
  variable has put it there too.
- An approver role whose holders also ask — a manager who sells — is fine, the
  engine refuses their own calls; one person holding both roles through one
  shared login is not, because a subject is a person.
- No case in `mcp_test.yaml` where the person who asked tries `approve_call`
  in the approver's role and is refused, or none showing the other route to
  the write is shut.

**Numbers**, where `cubes.yaml` exists. The engine already refuses a cube
that reaches a column a listed role cannot select, and a `rows:` that
disagrees with the role's filter; what it cannot judge is below.
- A select permission whose `columns` or `allow_aggregations` was widened so
  that a cube would deploy. The cube did not grant anything — the permission
  did, to every other door as well. Was the role meant to read that column
  row by row, and to run `<table>_aggregate` over GraphQL?
- A cube listing roles with different column sets, where the narrower role
  is admitted only because the cube was cut down to what it can read — or
  the wider role lost a member it needed. Two cubes may be the honest answer.
- `rows: shared` on a role whose filter admits *some* rows to everyone
  (`{status: {_eq: paid}}`): correct for the engine, and misleading unless
  the cube's `description` says what the number leaves out.
- A `description` on a cube or a measure that claims more than the
  declaration computes — "net revenue" over a column that includes tax —
  or none at all on a measure an agent will have to choose between.
- A `time_zone` nobody chose: `UTC` on a business that closes its day
  somewhere else moves every late order into the next day and month.
- A role in `metrics.permissions` that no cube lists, or the unauthenticated
  role in it — deliberate, or forgotten?
- No case in `cubes_test.yaml` where a role outside `metrics.permissions`
  asks and gets nothing, or where a `rows: own` role is shown to get only its
  own rows from the request a `shared` role gets everything from.

**Tenancy**, where `tenancy.yaml` exists
- A permission bounded only by tenant on a table whose rows belong to someone
  *inside* the tenant — a seller's orders, a member's documents. The tenant
  predicate is satisfied and the rows are still not theirs.
- A `shared: read_only` exemption on a table some role can write, or a table in
  `exempt:` that should have been in `keys:` — putting the registry there
  publishes every tenant to every tenant.
- A command writing before the step its `tenant:` comes from, and any
  `tenant: unscoped` step: each is a deliberate hole and should read like one.
- A cross-tenant foreign key that is not composite, so the database allows a
  reference the predicate would refuse.

**Layers**
- A role-shaped rule in a database CHECK, which binds writers it should not.
- A universal rule in a `validate` list, which any other role bypasses.
- A validator reading a nullable column without `not_null:` or `when_present:`
  (a deploy failure), or a `when_present:` assumed to carry to the next entry
  (it does not).

**Commands**
- A read-then-assert pair where a per-row `check:` would close the race.
- A guard whose correctness needs a unique constraint that no migration
  creates.
- A batch step with no `maximum_rows` / `maximum_items`.
- A state-changing command with no `idempotency` key.
- More than one command declaring `start_process` for the same process.

**Processes**
- A `wait` with no `deadline`/`on_timeout`.
- A `request` error class with no route, or a `fallback` pointing at a happy
  path.
- A `when` whose `default` is a success state rather than a `fail`.
- A provider mutation with no read-only `lookup_*` counterpart, so a timeout
  has nowhere to go.
- `for_each` without `max_items` or `max_concurrency`.

**Connectors**
- A credential written as a literal instead of `value_from_env`.
- A mutating operation with no `provider_idempotent` evidence.
- `retry_on` including `validation` or `authentication`.
- `maximum_redirects` above 0, or a response field with no size bound.
- A credential header missing from `redaction`.

Finish by running `donat validate --metadata-dir <dir>` if a migrated database
is reachable, and report its output verbatim — several of the above are things
it catches for free.
