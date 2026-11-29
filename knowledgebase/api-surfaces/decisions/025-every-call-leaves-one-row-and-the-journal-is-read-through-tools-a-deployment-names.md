---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# Every call leaves one row, and the journal is read through tools a deployment names

## Context

The first thing a platform team asks of an AI gateway is "who called what,
when, and how did it end", and then "how many, per person, per team, per
tool". donat had no answer a business reader could query. The engine's log is
the operator's
([[operations/decisions/005-the-deploy-gate-and-the-log-are-for-the-operator]]):
structured, per replica, and gone with the container. Item 4 of
[[platform/research-roadmap-after-agent-features]] asks for one row per call
in an engine table, read like `donat.approval_request` through tools
published per role.

Four earlier decisions bound the answer. An engine table is read only through
role-scoped tools, never tracked
([[016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]],
[[019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]]).
Engine-owned tools exist only where `mcp.yaml` publishes them
([[015-engine-owned-context-tools-are-published-through-mcp-yaml]]). A tenant
is applied at one choke point, and an engine table that is not tracked
carries it itself through the registry's serving gate (016). And every
background loop is drainable
([[operations/decisions/001-bounded-and-drainable-by-default]]).

The behaviour was not designed from nothing. LiteLLM
([BerriAI/litellm](https://github.com/BerriAI/litellm), MIT outside
`litellm/enterprise/`, which was not opened), read at
`6d8c2e009e512c0932b6577f0fa4dcbaff4528be`, keeps `LiteLLM_SpendLogs` (one
row per request: who, which key and team, which model or MCP tool, status,
duration), queues rows in memory and flushes them on a timer, bounds the queue
and each flush statement by rows and bytes and drops the oldest over budget,
and rolls spend up per day. What was translated, and what was only read, is
recorded under `LITELLM-SPEND-LOGS` and PORT-2026-030, 031 in
[[declarative-saas/reference-porting-register]].

## Decision

**One section of `mcp.yaml`, `journal:`, both switches the journal on and
says who reads it.**

```yaml
journal:
  permissions:
    - { role: staff, rows: own }        # a member of staff reads back their own calls
    - { role: manager, rows: shared }   # a manager reads every call of the tenant
  record: [X-Donat-Team-Id]             # session values kept beside each call
  retention_days: 90                    # 30 when left out
```

Where it is declared, every call into the engine leaves one row in
`donat.call_log`, a table the engine's own migrations create: an MCP
`tools/call`, a GraphQL operation (over HTTP, the relay endpoint, or a
websocket — a subscription is one call, journalled with how its first answer ended), and a call
of a RESTified endpoint. The section also publishes three read-only engine
tools to the roles it names: `list_calls`, `call_totals` and
`describe_journal`. `permissions` may be empty: the journal then records and
nobody reads it over MCP. The section lives in `mcp.yaml` although it
records GraphQL and REST too, because the read side is three MCP tools and
`mcp.yaml` is where every engine-owned tool is published; a separate file
would be a second place that names the same roles.

**What a row says about who called comes from the verified session and
nothing else.** The role; the person, the value of `journal.subject`
(`X-Donat-User-Id` by default); the tenant claim, kept as the registry spells
it; the values of the session variables `record` names — donat has no teams,
and this is how a deployment says what a team is. Then what was called (the
tool, the endpoint's name, or a GraphQL operation's kind and root fields,
`query product, category`, with the request's own `operationName` beside it),
when, for how long, the caller's own `X-Request-Id`, and how it ended:
`ok`; `refused` — the engine, a permission or the data's own rules declined
it (`validation-failed`, `permission-error`, `constraint-violation`, a
command's business rejection, an MCP tool that refused its arguments or does
not exist for the role); `error` — the engine or the database could not
finish it (`unexpected`, `data-exception`, `unavailable`, or no code at all).
An MCP tool reports a refusal in its own words, so the first GraphQL error
code any execution inside the call answered is carried out of the call and
journalled with it, and an engine tool whose own statement failed marks the
call an error. **Nothing a caller made up is kept as a name**: a tool is
journalled under its name only when `mcp.yaml` publishes it or the engine owns
it, and a GraphQL request's `operationName` only when the document holds an
operation of that name; otherwise the name is null. A reader's agent reads
these rows, and a name chosen by another caller would be text planted for it. **No argument and no result is kept**: the journal says
that alice searched the catalogue at 10:02 and was answered, not what she
searched for or what she saw.

**A request no session was resolved for is not journalled.** A refused
token, an authentication hook that said no, a rate ceiling: there is nobody
to journal it under, no tenant to scope it by, and recording it would let an
anonymous flood push the calls of real people out of the queue. Those are the
operator's log's business. A request that runs as
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` is a call and is journalled, with no person.
A trigger's `invoke` and the file routes are not calls of a person and are
not journalled either.

**Writing never blocks or fails the call it records.** The roadmap sketched
the row "written in the same transaction as the call where it writes". That
was rejected: a read has no transaction to share, a refused call never opened
one, an MCP call may run several statements or none, and a journal insert
inside the call's statement would break one statement per operation and turn
a journal failure into a failed call. Instead a call is encoded and pushed
onto a bounded in-memory queue under a lock nothing awaits inside, and a
drainable loop writes it every second (`DONAT_CALL_LOG_FLUSH_MILLISECONDS`)
with one multi-row `INSERT` per batch of at most 500 rows and 1 MiB. The
queue holds at most 100,000 calls and 32 MiB
(`DONAT_CALL_LOG_QUEUE_MAX_ROWS`, `DONAT_CALL_LOG_QUEUE_MAX_BYTES`); over
either budget the oldest calls go first, the newest is kept whatever it
costs, and the next flush logs how many were dropped. A batch the database
refuses goes back to the front of the queue, with every batch after it, and
is re-trimmed to the budget. Each row's id is chosen before it is queued, so
a flush retried after an answer that never came writes it once. When the
deployment stops, the loop writes what it holds, and once the listener has
answered every request in flight the engine writes what those last requests
queued, within the drain grace.

**The tenant is kept as the registry spells it, and read through the serving
gate.** A batch carries many claims, and one the key's type cannot read must
not fail the others, so the insert maps each claim to the registry's text for
its key only where `pg_input_is_valid` says it can be cast (Postgres 16), and
otherwise keeps the claim as written — under a text no served tenant reads
by. It asks nothing of the tenant's status: a call a suspended tenant made is
still a call it made. Every read goes through `ServingGate::served_key`, as
016 and 019 do, so a reader reads its own tenant's calls only, and only while
the registry serves it.

**`rows: own` and `rows: shared` are declared, and the declaration is the
cut.** As for cubes
([[017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]]),
each reader says whose calls it reads. Here there is no select permission to
check the word against — the table is the engine's — so the word is what the
tools apply: `own` adds the caller's person to every statement and refuses a
session that names none; `shared` reads every call of the caller's tenant.
Roles are named exactly; an inherited role is listed itself. A `shared`
reader admits rows it does not bound to the caller, so under
`unbounded_permissions: declared`
([[declarative-saas/decisions/099-an-unbounded-permission-says-so]]) it must
name a reason (`unbounded: operator`), and a reason on an `own` reader is
refused as a declaration that says something false. The role an
unauthenticated request runs as may not read the journal at all: `own` would
be nobody's calls and `shared` everybody's, so the engine refuses to start.
Tracking `donat.call_log` stops the load.

**Totals are one statement over the raw rows; there are no daily rollups.**
`call_totals` groups by up to three of person, role, tool, surface, status,
day (UTC, so a day is the same day on every server) or a recorded variable,
and counts `calls`, `ok`, `refused`, `error` and `average_ms`, most calls
first. Measured on Postgres 16 with 2,000,000 rows across 20 tenants: one
tenant's 30 days by person (33,000 rows) took 0.22-0.33 s warm and 3.6 s
cold; its whole 90 days by team and day (100,000 rows) 0.34-0.48 s warm and
2.2 s cold; one person's calls by tool 46 ms; a page of `list_calls` 0.2 ms.
That is well inside the 30-second statement ceiling, so the rollup tables are
not ported; they are the later fix if a deployment's journal outgrows it. The
roadmap's "totals are a cube" was not taken either: a cube is planned over a
tracked table's select permission, and this table is deliberately not one.

**The panel reads the journal like any agent.** `list_calls` pages newest
first with `after` in and `next` out, as `list_pending_calls` does, and every
field a screen needs is in `structuredContent` under a stable name;
`call_totals` pages its groups the same way; `describe_journal` answers what
the deployment declared — retention, the person variable, the recorded
variables, every reader and whose calls it reads, and whose the caller reads.
No new surface: the screens call the tools with the person's own session.

**Statements: the carve-outs from one statement per operation.** A flush is
one `INSERT ... SELECT ... FROM jsonb_to_recordset($1)` per bounded batch, on
the journal source's pool, outside any request. Each journal tool is one
statement, assembled from fixed fragments — which filters a call gave, which
groupings it asked for — with every value a parameter, a recorded variable's
name included. The sweep is batched deletes of 5,000 rows, oldest first,
`for update skip locked`, at start and then hourly
(`DONAT_CALL_LOG_SWEEP_SECONDS`), waiting with `shutdown::idle`.

**Where the rows live.** In `journal.source` when the section names one, else
the tenanted source, else `default`; with tenancy it must be the tenanted
source, so that `donat tenancy export` and `erase` carry a tenant's journal
with its other rows — they now include `donat.call_log`. `donat validate` and
the boot both refuse a journal whose source lacks the table, naming the
migration.

## After the independent review

One independent review of the whole range, on 2026-11-29 (CLAUDE.md, "Quality
Review at Feature Completion"), found these, each now pinned by a case in
`mcp_journal`:

- A NUL in a tool name or a GraphQL operation name is valid JSON that `jsonb`
  refuses, and one such row failed every flush after it. Every text a row
  carries now has its control characters replaced, and a batch the database
  refuses for its data (SQLSTATE class 22 or 23) is written row by row, a row
  refused alone dropped and counted in the log — only an unreachable or busy
  database puts rows back.
- A tool name nobody published, and an `operationName` the document does not
  hold, were the caller's own text in a row another person's agent reads.
  Neither is kept now.
- A subscription was journalled `ok` before it was answered; it is journalled
  with its first answer.
- An engine tool that failed on its own statement was journalled `refused`; it
  is an error.
- The person and the tenant were cut to 256 bytes when written and compared
  whole when read; neither is cut now.
- The last flush ran only after every worker had drained, so one slow worker
  could cost the last calls; it runs beside the wait.

Left as they are, and said here: a claim that names no registered tenant is
kept as written, so a tenant registered later under exactly that key reads
those calls; a row a running replica still holds is written after a
`donat tenancy erase`; and the first GraphQL code an MCP call saw is the one
kept, even when the tool went on to fail for another reason.

## Alternatives

| Option | Why Not |
|--------|---------|
| Write the row in the call's own transaction | A read has none to share, a refused call opened none, an MCP call may run several; a journal failure would fail the call and the insert would break one statement per operation |
| Journal requests no session was resolved for | Nobody to file them under and no tenant to scope them; an anonymous flood would push real people's calls out of the queue |
| Keep arguments and results, as spend logs can | They are the business's data, read under permissions the journal does not apply; the question is who called what, not what they saw |
| A tracked `call_log` with select permissions | A select permission would read every person's calls past the tenant and `own`; an insert permission would write calls nobody made |
| A table under ordinary permissions, as the sign-in journal `donat.auth_event` is ([[024-named-clients-and-a-journal-of-sign-ins]]) | Sign-ins are few, untenanted and read by an operator's screen; calls are every request of every tenant, the `own`/`shared` cut is the point, and the totals need a grouping the v2 surface does not have, so the cut lives in the three tools and the table is never tracked |
| Prove `own` against a filter, as cubes do | There is no permission to read the word against; the word is the cut the tools apply |
| Totals as a cube | Cubes are planned over a tracked table's select permission; this table is not one by design |
| Daily rollup tables now | Measured unnecessary at 2M rows; two writers and a reconciliation for a speed nobody has asked for yet |
| A `journal.yaml` of its own | The read side is MCP tools, published where every engine tool is; a second file would name the same roles twice |
| Store the claim as written and compare it raw | One tenant spelled two ways would read half its journal; ADR 016's review made the registry's spelling the rule |
| Block the call while the queue is full | The journal would become the reason a call failed; the budget is a guardrail on memory, not an admission filter |

## Consequences

An analyst's "a manager sees who called what, and how many per person" is one
block of `mcp.yaml`; the platform team's first question has an answer in the
same engine and the same tenant as everything else, and the panel can draw it
with no new surface. Every way a read could slip — another tenant's calls, a
colleague's calls under `own`, a role not named, a suspended tenant, a
spelling of the tenant claim — is pinned by a case in `mcp_journal`, and the
petshop's journal by two cases in `examples/petshop-mcp/metadata/mcp_test.yaml`.

What we pay:

- The journal is not an audit log with a guarantee. A replica that crashes
  loses up to one flush interval of calls; a queue over budget drops its
  oldest, says so, and keeps going. Each replica keeps its own queue.
- One more row per call in the journal's database, and a sweep to keep it to
  the declared days.
- No erasure of one person's calls short of retention or a tenant's erasure.
  `donat approvals forget` has no journal counterpart yet; the declared days
  bound what is kept.
- Three more engine tool names are reserved in every `mcp.yaml`.
- A tenanted journal needs Postgres 16 (`pg_input_is_valid`), the version the
  engine is built and tested against.
