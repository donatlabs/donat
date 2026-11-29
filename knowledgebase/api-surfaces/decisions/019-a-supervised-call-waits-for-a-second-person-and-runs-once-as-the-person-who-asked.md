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
([[declarative-saas/decisions/019-command-only-table-permissions]]), served
over MCP alone — and the skills say so. A column the command's guard compares
with is part of the write: the petshop's staff could once re-price Bella from
420.00 to 399.00, sell her at 399.00 and re-price her back, and the guard
passed. Staff's ordinary update now reaches only pets listed under 400 and may
not raise one to 400 or more — the smaller change than taking `price` out of
staff's update, which would have taken the shop's own re-pricing rule and its
tests with it. `donat validate` warns, and passes, when a role a supervised tool
is published to can make the same write another way: the same command, or an
insert into, delete from, or update of a column of the same table, through
another published tool without `approval:`, through GraphQL, or through a
RESTified endpoint — the last two only where `DONAT_GRAPHQL_ENABLED_APIS`
serves them (spec 014 §19 Q9). A warning, because serving GraphQL to a
deployment's own screens may be meant; it does not see an edit of a column a
guard compares with, nor another command whose steps write the same column,
which stay the reviewer's.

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

**The condition judges the value the call writes.** The rule sees the
argument exactly; the database rounds it to the column. `price >= 400.00` over
a `numeric(10,2)` would judge `399.995` under the threshold and store `400.00`,
and a `Float` written into an integer column likewise. So for every `decimal`
parameter the engine follows the argument at deploy time to every column it is
written to, looked up by or compared with — through a table root's `object`,
`objects`, `_set`, `_inc`, `pk_columns` or `where`, and through a command's
`select_one`, `select_many`, `insert`, `update` and `delete` steps; a guard, an
assertion and a result read it as written — and keeps the fewest decimal
places any of them holds (`numeric(p,s)` holds `s`, an integer column none, an
unconstrained `numeric` or a text column any). A call, and its preview, whose
argument has more places than that is refused before the condition is judged:
``argument `price` has more decimal places than the call keeps (at most 2).
Nothing was done.`` Where the argument reaches anything the engine does not
follow — a float column, a row set, a projection, a decision table, a process a
command starts — the deployment does not start, rather than guess.

**"Could make the call" is a plan under the approver's session; the
requester's permissions are the ceiling.** At approval the call is planned
twice: under the approver's own live session, so an approver who could not make
the call may not approve it, and under the session the request was kept with.
It then runs only as the requester. An approval lends the requester nothing
they did not hold, and is given only by someone whose compiled role holds the
operation. What planning proves is the approver's role: its permissions, the
columns, the command's `permissions:`. An in-tenant grant
([[declarative-saas/decisions/098-a-compiled-role-is-the-shape-and-a-grant-is-the-scope]])
is enforced only when a statement of the approver's runs, and none does — the
call runs as the requester — so an approver's grants are not consulted, and a
governed manager with no grant in the tenant still approves. The call is held to
the requester's grants, which do run. Making it exact means either running the
call a second time as the approver (rejected below) or lifting the grant
predicate out of the approver's plan and evaluating it on its own in the
approval's transaction — a planner interface the engine does not have; it is the
later fix if a deployment governs its approvers.

The approver's role must differ from the requester's (a role is a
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

**A requester the engine has locked out since is not run for.** Since
[[014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]]
the engine may hold the person's row itself, and every live request of a session it issued is checked against that
row: still there, not blocked, the same role and tenant, sessions not ended
after the session's issue time. A request kept from such a session remembers
the row, the issue time and the tenant claim (`engine_user_id`,
`engine_issued_at`, `engine_tenant`), and approval reads the row again — not
from the few seconds' cache a live request may use — and holds it to the same
test. If it no longer stands, the approval is refused, nothing is written, and
the request still waits: ``call `<id>` cannot run: the session it was asked
under has ended since — the account of the person who asked was blocked, given
another role or tenant, or signed out everywhere, or the connection or access
key it was asked through was ended``. The connection (`engine_grant_id`) or
access key (`engine_key_id`) a call was asked under is kept and re-checked at
approval the same way, from the database: a call asked under a connection
since ended, or a key since revoked, expired or issued for a role no longer
declared, does not run. A merged repeat of the same call carries the newer
session's row, issue time, connection and key.

What stays true for any other session: a session from an outside issuer or an
authentication hook names no row the engine holds, so the engine cannot know
that the requester's account was disabled at the provider after they asked.
That is bounded by the seven-day expiry, as a process's captured caller is
bounded by its lifetime. And the processes' own `run_as: caller` has the gap
this closes for supervision: a process start request keeps `caller_role` and
`caller_session_json` and nothing about the row, so a person the engine's login
has locked out still has their later `run_as: caller` states run. Closing it
means carrying the row and issue time through the command statement's
`process_start_requests` write into the instance and checking it in each
`run_as: caller` transition — a change to the processes' own schema and
compiler, recorded here as a known gap, not made.

Binding a request to the token's `exp` was rejected: an access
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
is kept, at most 65,536 bytes, for at most 7 + 30 days. Said plainly, because
it is easy to miss: that includes anything an authentication hook put in a
session variable, a credential it passes along included, and `donat tenancy
export` writes it out with the tenant's other rows (its help says so). The
engine has no convention that marks a variable as a credential, so there is
nothing principled to leave out; a deployment whose hook forwards a token should
not, or should accept that the token is kept with the requests. The same
person asking the same call again under a session that differs — a refreshed
token, a changed claim — keeps the one request and gives it the newer session:
the call runs as the person's latest verified word, not under claims their
token no longer carries.

**What waits is bounded, and readable by the person who decides.** One person
has at most 100 calls waiting in a tenant, as `store_query` holds one person to
a number of pairs; the 101st is refused (`this call needs approval, and you
already have 100 calls waiting for a decision; wait until one is decided.
Nothing was done.`), while the same call again still answers with the request
that waits. The ceiling is counted by the insert itself, so two first requests
at the same instant can each pass it once. A call's arguments are kept only up
to 16,384 bytes encoded and only with nothing in a key or a string a reader
cannot see — the control, bidirectional and invisible characters a knowledge
file and a stored pair are refused for, by the same functions: they are shown
to the approver's agent, and `list_pending_calls` tells that agent to read
them as data.

**Exactly once by claim-and-write in one transaction.** Approval claims the
row `FOR UPDATE` under the cut every approver tool uses (tenant, the pairs the
approver's role may decide, not the approver's own call, still waiting and not
expired), runs the call's statements behind a savepoint through the same path a
live call takes, and marks the request `executed` with what the call returned
— or, when the database refused the call and the savepoint undid it, `failed`
with `{code, message}` — before one commit. Concurrent approvals and rejections
serialize on the row lock; the waiter's re-check finds the request decided. A
crash before commit leaves the request waiting and nothing made. A call the
database refused once is decided and not retried by a second approver — unless
what the database said is "not now" rather than "not this call": a
serialization failure, a deadlock, a lock not granted in time or a statement
cancelled by its timeout (SQLSTATE 40001, 40P01, 55P03, 57014) leaves the
transaction uncommitted, the request waiting and nothing written, and the
approver is told ``call `<id>` could not run just now: the database was busy
(<code>). Nothing was written and it still waits; approve it again in a
moment``. The
approver is told only the id and status: the result was read under the
requester's select permission.

**A preview is the call, rolled back, and it is a section of its own.**
`preview_call` runs a previewable tool's write — a saved mutation of one
Postgres source, commands included, or a table insert, update or delete — as
the caller, in a transaction that is always rolled back, and answers with the
result, the rows changed per table the caller may read, and whether the call
would wait. A call that would wait is not run: its preview is planned, as the
request would plan it, and answers with who decides and why, `result: null` and
no `changes`. What the call would return, read back under the caller's select
permission after the write, may be a row the caller could not see until a
person agreed — the very thing the approval holds.

It is `preview:`, not part of `context:`, because ADR 015 promises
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
  call's lapsed request; insert — unless the person is at the ceiling and this
  call is not one of theirs that waits — `on conflict ... do update` the
  session only where it differs; and, only when the insert returned nothing,
  read the request that already waits and how many the person has waiting. Three,
  because under `READ COMMITTED` an `ON CONFLICT DO NOTHING` whose winner
  commits during the statement is invisible to the same statement's snapshot.
  The call itself is only planned, never run.
- *Approval is one transaction*: the claim, the call's own statements (one per
  root, exactly as a live call) behind a savepoint, then the mark. For a
  session the engine issued, one more read — the requester's `donat.auth_user`
  row, on the default source's pool, the statement a live request's check runs.
- *A preview* is the call's statements, one fixed `pg_stat_xact_user_tables`
  read, and a rollback; a preview of a call that would wait is planned and runs
  no statement.
- *`list_pending_calls` is one statement plus a Rust re-proof filter*: a row
  whose arguments no longer prove for the role that asked is left out without a
  word and listed again after a redeploy back. The page is a keyset over
  `(created_at, id)` taken before the re-proof, and the answer's `next` is the
  last row the statement read, listed or not: a stale row can make a page
  shorter, or empty, but cannot hide the rows after it. An agent pages with
  `after: next` until `next` is null. `list_my_calls` and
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
--confirm <s>` erases one person in every role and tenant — or one tenant, with
`--tenant <t>` — removing what they asked and clearing their name from what they
decided (`decider_subject` may then be null; who decided is still recorded by
role), in one transaction. A request's arguments, a rejection's reason and a
call's result are what somebody wrote or the call returned; whether they name
the person the engine cannot tell, so they go with the request they belong to.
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
| Check nothing about the requester's row at approval | Since ADR 014 the engine holds the row for its own sessions; a live request is refused for a blocked person, so a deferred one must be too |
| Run the call once as the approver, rolled back, to enforce the approver's in-tenant grants | A second execution; it fails for reasons other than grants (a guard, a check, data that changed) and would turn those into "you may not approve" |
| Record a deadlock or a lock timeout as `failed` | Says the call was refused when the database only said "not now", and closes the request for good |
| Merge the same call whatever session it is asked under | The call would run under claims the person's token no longer carries |
| Let the condition judge the argument as sent, whatever the column keeps | `4999.995` passes `>= 5000.00` and is stored as `5000.00` |
| `validate` refuses a second route | Serving GraphQL to a deployment's own screens is a legitimate choice; the engine cannot tell it from a mistake |
| Preview as part of `context:` | ADR 015 promises no context tool runs a write |

## Consequences

An analyst's sentence about supervision is one block of `mcp.yaml` and a rule;
"a manager sees what waits and decides" needs nothing more. An agent can only
ask for a supervised call, and every way a call could slip — a second desk of
the same person, another tenant's manager, a retry, two replicas, a redeploy
that narrowed the tool — is refused, and each is pinned by a conformance case
in `mcp_supervision` and, for the petshop, by `examples/petshop-mcp/metadata/mcp_test.yaml`.
`scripts/check_app_tests.py` refuses an `approval:` with no test beside it that
calls `approve_call`. The runner refuses a capture that could stand on an
outcome — a captured boolean, or a placeholder on `isError` or `status`
([[engineering/decisions/002-an-applications-tests-are-declared-beside-the-thing-they-test]])
— and compares only `isError` of a refusal, so each refusal step of the
petshop's `mcp_test.yaml` is followed by a read of what it left behind, and
`mcp_supervision` pins each refusal's sentence.

What we pay:

- An engine-owned table holding whole verified sessions — credentials an auth
  hook forwards included — and arguments for up to 37 days, with a sweep,
  tenancy export/erase and a CLI to look after it.
- A deferred session: a requester disabled at an outside provider after asking
  can still have their call made, within the seven days. A requester of the
  engine's own login cannot. A process's `run_as: caller` still can (a known
  gap, above).
- Supervision is per tool. A deployment that publishes a second tool able to
  make the same write has supervised nothing; `donat validate` warns about a
  second published tool, GraphQL and REST, and the skills and
  `review-metadata` carry what it cannot see — an edit of a column a guard
  compares with, another command writing the same column.
- An approver's in-tenant grants are not consulted.
- A `decimal` condition whose argument reaches a column or step the engine
  does not follow stops the deployment.
- Supervised tools write one Postgres source, and a tenanted deployment keeps
  requests in the tenanted source.
- A malformed scalar argument costs an approver's attention before it fails.
- Five more engine tool names are reserved in every `mcp.yaml`, and tool
  entries now deny unknown fields — a misspelled `aproval:` stops the load
  instead of publishing an unsupervised write.

No code here was translated from another project: there is no reference for
this feature, so neither the porting register nor the notices file changes.
