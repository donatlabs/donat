---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A supervised call waits for a second person, and runs once as the person who asked

## Context

An agent connected over `/mcp` could already act: a published tool may be a
saved mutation, a command, or a table insert, update or delete. What a business
asks for before it lets an agent act is two controls, and the engine had
neither:

- "Show me what it would do first." Nothing ran a write without keeping it.
- "A refund over 5,000 needs a manager." Nothing held a call for a person.

A process can already wait on a human (`wait` with a `signal` and a deadline)
and later run a command `run_as: caller`. It is the right tool for an approval
that is part of the business flow, and the wrong one for supervising an agent's
call: one sentence would become five declarations per tool (a start command,
the process, a signal, a decision command, a timeout route); a process can only
run commands, while a published tool is a saved query or a table operation;
"what waits for me" would need an application table, its permissions and a
published tool per process, with the four-eyes, desk and tenant rules
re-declared each time; and the agent needs a synchronous "not made, waiting as
id X", where a started process says only that it started.

Three earlier decisions bound the answer. A role is established by a verified
token or an authentication hook and by nothing else
([[013-a-role-is-established-by-a-verified-token-or-a-hook-and-by-nothing-else]]).
The engine writes rows into its own tables on a request without that being an
admin API
([[declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]]).
And an engine table that is not tracked carries the tenant itself
([[016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]]).

## Decision

**Two entries of `mcp.yaml`, and nothing else to declare.** The petshop's
"marking a pet sold at 400 dollars or more needs a manager" and "staff's
assistant may show what a change would do before making it" are:

```yaml
tools:
  - name: mark_pet_sold
    source: { saved_query: { collection: agent, query: MarkPetSold } }
    permissions: [staff]
    approval:
      by: [manager]
      when:
        rule: sale_needs_a_manager          # rules.yaml: price >= 400.00
        with:
          price: { arg: price }

preview:
  permissions: [staff]
```

`approval:` publishes the engine's own tools: `list_my_calls` to every role a
supervised tool is published to, and `list_pending_calls`, `approve_call` and
`reject_call` to every role an `approval.by` admits. `preview:` publishes
`preview_call`. Spec 014 holds every message and statement; what follows are
the choices that could have gone the other way.

**Approval supervises one published tool; it is not a permission.** The same
person reaching the same write through another tool, GraphQL or REST is not
supervised by it. A rule that must hold whoever acts is a command guard or a
process wait. So the declaration is honest only where the supervised tool is
the one way to make its write — in the petshop, a command whose
`command_update_permissions` are the only grant of `pet.status`
([[declarative-saas/decisions/019-command-only-table-permissions]]) — and the
skills say so.

**`when` is a named rule over typed arguments, and nothing else.** It names a
`bool!` rule of `rules.yaml`, every parameter bound once to `{ arg: <variable> }`
of the saved query, type-checked against the variable's GraphQL type at deploy
time. No literal (a threshold lives in the rule, beside the analyst's other
definitions), no session variable, no row. A condition over an argument is
therefore only as good as the argument's binding to the row, which the
command's own guard has to hold (the petshop's `can_sell_pet` refuses a sale
that names any price but the listed one). `when` is refused on a table tool,
whose arguments are a filter and a set; `approval` without `when` is accepted
there. An error evaluating the rule refuses the call; it is never read as
"needs no approval".

**"Could make the call" is a plan under the approver's session; the
requester's permissions are the ceiling.** At approval the call is planned
twice: under the approver's own live session, so an approver who could not make
the call may not approve it, and under the session the request was kept with.
It then runs only as the requester. An approval lends the requester nothing
they did not hold, and is given only by someone who holds the operation
themselves. The approver's role must differ from the requester's (a role is a
desk) and the approver's subject from the requester's (a second role is not a
second person), in SQL and again in table constraints.

**It runs as the requester, from the session the engine kept, and this keeps
ADR 013.** Running as the approver would change the call — presets, ownership
filters and the tenant become the approver's, and an approval becomes a way to
borrow rows. An approver's role with the requester's variables is a session no
token ever held, the one thing ADR 013 forbids. So the call runs under the
requester's role and variables, and the argument that this does not break "a
role is established by a verified JWT or an authentication hook, and by nothing
else" is:

- Nothing at approval names the requester's role. `approve_call` takes an id
  and nothing else. The role and variables come from a row the engine wrote
  from the session `resolve_session` verified when the person asked
  (`requester_role` is that session's role after `X-Donat-Role` picked among
  the roles the token granted). No tool, header or argument writes or alters
  that row: the table is not tracked, and tracking it is refused when metadata
  loads.
- The engine defers a verified request; it does not construct a session. That
  is the shape it already accepted for processes: a start request stores
  `caller_role` and `caller_session_json`, and a later state `run_as: caller`
  runs a command under it with no token. A supervised call is tighter on both
  counts: it runs once, only on a second verified person's decision, and it is
  re-proven against the metadata served at that moment — still published to
  the role that asked, arguments still accepted, condition still judgeable,
  both plans still pass — and refused, the request left waiting, otherwise.
- It is unlike `invoke`
  ([[embedded-sdk/decisions/010-a-trigger-invokes-a-declared-target-under-a-declared-session]]),
  where the role is declared in YAML and the variables are bound from a row: no
  person was verified there, and the only extra privilege is reading the bound
  row. Here the role and variables were verified from a person's token.
- No permission is bypassed: the call goes through the same planner, row
  filters, column permissions, presets, tenant predicate and grants a live call
  of the requester gets.

What stays true: the engine stores no users, so it cannot know that a
requester's account was disabled at the provider after they asked. That is
bounded by the seven-day expiry, as a process's captured caller is bounded by
its lifetime. Binding a request to the token's `exp` was rejected: an access
token lives minutes to hours, an approval routinely takes longer, and `exp`
describes the bearer credential, not the person's authority. Re-submission
after approval (the requester's agent repeats the identical call under a live
session and the engine consumes the approval) remains the fallback should this
ever be read more strictly than processes already are.

**The whole session is kept, minus the role selectors.** Nothing in the engine
computes which session variables a saved document depends on — permissions of
every table it reaches, presets, computed fields, in-tenant grants, a command's
session references — and a subset that misses one changes the call or refuses
it for a reason nobody sees. So every variable but the six that select a role
is kept, at most 65,536 bytes, for at most 7 + 30 days.

**Exactly once by claim-and-write in one transaction.** Approval claims the
row `FOR UPDATE` under the cut every approver tool uses (tenant, the pairs the
approver's role may decide, not the approver's own call, still waiting and not
expired), runs the call's statements behind a savepoint through the same path a
live call takes, and marks the request `executed` with what the call returned
— or, when the database refused the call and the savepoint undid it, `failed`
with `{code, message}` — before one commit. Concurrent approvals and rejections
serialize on the row lock; the waiter's re-check finds the request decided. A
crash before commit leaves the request waiting and nothing made. A call the
database refused once is decided and not retried by a second approver. The
approver is told only the id and status: the result was read under the
requester's select permission.

**A preview is the call, rolled back, and it is a section of its own.**
`preview_call` runs a previewable tool's write — a saved mutation of one
Postgres source, commands included, or a table insert, update or delete — as
the caller, in a transaction that is always rolled back, and answers with the
result, the rows changed per table the caller may read, and whether the call
would wait. It is `preview:`, not part of `context:`, because ADR 015 promises
that no context tool runs a write. What a preview cannot undo, and says: a
sequence is advanced; row locks are held for the statement; and a deployment's
own non-transactional database code (`dblink`, an untrusted-language function)
runs. A file-upload request (a signed link that works outside the database), an
action and a remote schema are refused. An idempotency claim, a command's
`start_process` request, an event-log row and a `NOTIFY` are all written in the
transaction and so are undone; workers and pollers only see committed rows.

**Statements: the carve-outs from one statement per operation.** The invariant
is about assembling a GraphQL response in one statement; these are engine-table
writes and reads around it, each recorded here as ADR 016 recorded its read:

- *The request path is three statements in one transaction*: expire this very
  call's lapsed request; insert, `on conflict ... do nothing`; and, only when
  the insert returned nothing, read the request that already waits. Three,
  because under `READ COMMITTED` an `ON CONFLICT DO NOTHING` whose winner
  commits during the statement is invisible to the same statement's snapshot.
  The call itself is only planned, never run.
- *Approval is one transaction*: the claim, the call's own statements (one per
  root, exactly as a live call) behind a savepoint, then the mark.
- *A preview* is the call's statements, one fixed `pg_stat_xact_user_tables`
  read, and a rollback.
- *`list_pending_calls` is one statement plus a Rust re-proof filter*: a row
  whose arguments no longer prove for the role that asked is left out without a
  word and listed again after a redeploy back. `list_my_calls` and
  `reject_call` are one statement each.
- *The sweep is two batched statements* (1,000 rows, `for update skip locked`):
  mark waiting requests past their seven days expired — which every statement
  already treats them as — and remove requests decided or expired more than
  thirty days ago.

**Retention and erasure are fixed, and the operator's tools are deploy-time.**
Seven days to decide, thirty days of history, constants as ADR 016's were. The
sweep runs at start and then hourly, only where some tool declares
`approval:`; `DONAT_APPROVAL_SWEEP_SECONDS` overrides the interval, and it
waits with `shutdown::idle`. `donat tenancy export` and `erase` carry the
table in the tenant's transaction. `donat approvals list` prints what is kept
(arguments only with `--arguments`); `donat approvals forget --subject <s>
--confirm <s>` removes one person's requests in every role and tenant, and
`--expired` runs the sweep once for a database no engine sweeps. None of it is
served over HTTP.

**A value the variable's type would refuse is caught at approval, not at the
request — accepted, for now.** The planner passes a variable's value to the
statement and lets Postgres cast it, so a call such as `{"id": "two"}` for an
`Int!` plans, is kept, waits, and is recorded `failed`, with the database's
refusal of the cast, when a manager approves it. Nothing is written and the person
who asked is told why. A request-time check of the five built-in scalars would
still let through the custom scalars this engine mostly uses (`numeric`,
`uuid`, `date`, `timestamptz`), and the complete check is the database's cast,
which only running the statement performs; running it at request time is a
preview on every supervised call (row locks, spent sequences). The cost is a
manager's attention on a call that could never run; the condition's own rule
already refuses an argument it cannot read (`price` as the string `"420.00"`).
A request-time cast of each declared variable to its Postgres type, without
running the write, is the later fix if it shows up in practice.

## Alternatives

| Option | Why Not |
|--------|---------|
| Build approval on processes | Five declarations per tool for one sentence; a process runs only commands; the queue, four-eyes, desk and tenant rules re-declared per process; no synchronous "waiting as id X" |
| Run the approved call as the approver | Presets, ownership filters and tenant become the approver's; an approval becomes a way to borrow the approver's rows |
| The approver's role with the requester's variables | A session no token ever held — what ADR 013 forbids |
| Requester re-submits after approval | Fully live session, but approval is asynchronous and the conversation that asked is usually gone; kept as the fallback |
| Approval as a table permission (every route supervised) | Out of scope of the MCP surface; a rule that must hold whoever acts is a command guard or a process wait |
| `when` with literals or session variables | A threshold belongs in `rules.yaml`; a condition over the caller's session is not what the analyst said |
| A row-level check that the approver may touch each row | Needs a second execution, and a command's result is not comparable; the requester's permissions are the ceiling |
| Keep a computed subset of the session | Nothing computes a saved document's session dependencies; a missed one changes the call silently |
| Bind a request to the token's `exp` | Tokens outlive minutes, approvals take days; `exp` is about the credential, not the person |
| Preview as part of `context:` | ADR 015 promises no context tool runs a write |

## Consequences

An analyst's sentence about supervision is one block of `mcp.yaml` and a rule;
"a manager sees what waits and decides" needs nothing more. An agent can only
ask for a supervised call, and every way a call could slip — a second desk of
the same person, another tenant's manager, a retry, two replicas, a redeploy
that narrowed the tool — is refused, and each is pinned by a conformance case
in `mcp_supervision` and, for the petshop, by `examples/petshop-mcp/metadata/mcp_test.yaml`.
`scripts/check_app_tests.py` refuses an `approval:` with no test beside it that
calls `approve_call`.

What we pay:

- An engine-owned table holding whole verified sessions and arguments for up
  to 37 days, with a sweep, tenancy export/erase and a CLI to look after it.
- A deferred session: a requester disabled at the provider after asking can
  still have their call made, within the seven days.
- Supervision is per tool. A deployment that publishes a second tool able to
  make the same write has supervised nothing; the engine does not warn yet (the
  `validate` advisory §19 Q9 of spec 014 settled on is not built), so the
  skills and `review-metadata` carry the check.
- Supervised tools write one Postgres source, and a tenanted deployment keeps
  requests in the tenanted source.
- A malformed scalar argument costs an approver's attention before it fails.
- Five more engine tool names are reserved in every `mcp.yaml`, and tool
  entries now deny unknown fields — a misspelled `aproval:` stops the load
  instead of publishing an unsupervised write.

No code here was translated from another project: there is no reference for
this feature, so neither the porting register nor the notices file changes.
