Review a donat metadata directory. Arguments: $ARGUMENTS (default `metadata/`)

Read first, as needed:
- `~/.codex/donat/skills/donat-tables-and-permissions/SKILL.md`
- `~/.codex/donat/skills/donat-validators/SKILL.md`
- `~/.codex/donat/skills/donat-commands/SKILL.md`
- `~/.codex/donat/skills/donat-processes/SKILL.md`
- `~/.codex/donat/skills/donat-connectors/SKILL.md`
- `~/.codex/donat/skills/donat-multitenancy/SKILL.md` (if `tenancy.yaml` exists)
- `~/.codex/donat/skills/donat-api-surfaces/SKILL.md` (if `mcp.yaml` has
  `context:` or `knowledge/` exists)

Build a role × table matrix of what each role may read and write **before**
judging anything — most real findings are only visible there. Then cross-check
`metadata/` against `migrations/`.

Report findings ranked by severity, each with `file:line`, one sentence on the
defect, and the concrete role/input/sequence that triggers it. No style
findings. If nothing is wrong, say so rather than manufacturing findings.

**Blocking**: an admin-like role or any permission written as a bypass; a row
filter letting one caller reach another's rows; a credential as a literal
instead of `value_from_env`; a published REST/MCP surface whose role has no
matching permission.

**High**: an `unbounded:` reason that is present but wrong — `operator` on a
role holding a person's own data, `worker` on a role people log into, or
`command` where a generic root reaches the same permission; under
`tenancy.yaml`, a permission bounded only by tenant on rows that belong to
someone inside it (isolation is not ownership), a `shared: read_only` table
some role can write, or a cross-tenant foreign key that is not composite; an
insert `check` not binding the row to the caller's session where a
preset would; an update `check` identical to its `filter`; a read-then-assert
race where a per-row `check:` belongs; a command guard relying on a unique
constraint no migration creates; a validator on a nullable column with no
`not_null:`/`when_present:`; a state-changing command with no idempotency key;
a mutating connector operation with no `provider_idempotent` evidence, or a
retry window exceeding declared key retention; a `wait` with no deadline; a
`request` error class with no route; a provider mutation with no read-only
lookup.

**Medium**: `columns: "*"` on a growing table or `filter: {}` broader than the
role's purpose; an unbounded permission declaring no reason — where
`unbounded_permissions: declared` is set the loader refuses it, and where it is
not, enumerate them and say which look deliberate; an unbounded batch or `for_each`; a universal rule expressed as
a per-role validator, or a role-specific rule as a database CHECK;
`retry_on` including `validation`/`authentication`; a credential header missing
from `redaction`; `maximum_redirects` above 0; a decision table with no test
case for its fallback row.

**What an agent is told** (`context:` in `mcp.yaml`, files under `knowledge/`).
The engine refuses a file whose `applies_to` or example call a named role
cannot reach; it does not read prose. High: a rule body, or a `comment` on a
published table or column, that tells a role about data no tool published to
it returns; `roles:` wider than a rule's audience; anything non-public in
`context.instructions`, which is served before authentication. Medium: no
`knowledge/knowledge_test.yaml` case where a role a file does not name asks and
is not told it; an example true for only one of the roles it names; notes under
an example's front matter — served to every role the file names — that tell a
role more than it should hear, or that belong in a rule; a tool name outside
letters, digits and `_`, which some MCP clients refuse or drop.

**What an agent remembers** (`context.store_query` in `mcp.yaml`). A stored
pair is kept per role, person and tenant, and the engine refuses the
unauthenticated role; it cannot see that one subject is several people. High:
the block naming a role whose login is shared — a kiosk, a service account, a
team token — so that what one person asked is recalled for the others (the
loader refuses a `subject:` that is a role or the tenant, and can see no
further); an example dumped from memory and reviewed in name only — its
`source: stored query` replaced so that it loads, and a person's name or id
still in it, or `roles:` wider than the role that stored it. Medium: no
`mcp_test.yaml` case where another person in the same role asks and is not
shown a stored pair; a knowledge example whose `source` passes for
agent-written, or is the dump's marker respelled — the loader refuses only
the exact labels `agent` and `stored query`.

**What waits for a person** (`approval:` on a tool in `mcp.yaml`). The engine
refuses a `by` that admits only the asking role, an approver who could not
plan the call, `when` on a table tool, approval of an action and the
unauthenticated role. `donat validate` warns — and passes — about a second
route to the same command or column through another published tool, GraphQL
or REST; it does not see an edit of a column a guard compares with (re-price,
sell, re-price back). High: a
supervised tool whose table and column another unsupervised route can also
write — a table tool or another saved mutation for the same roles, or mounted
GraphQL/REST over the same permission — so the agent takes that route; a
`when` argument no command guard binds to the row ("at 1 dollar" passes under
the threshold). Medium: no `mcp_test.yaml` case where the person who asked
calls `approve_call` in the approver's role and is refused.

Finish by running `donat validate --metadata-dir <dir>` if a migrated database
is reachable, and paste its output verbatim — its `warning:` lines too: a
deployment with a warning still exits 0.
