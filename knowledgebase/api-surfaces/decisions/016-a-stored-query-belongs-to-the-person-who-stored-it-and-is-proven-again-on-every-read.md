---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A stored query belongs to the person who stored it, and is proven again on every read

## Context

[[015-engine-owned-context-tools-are-published-through-mcp-yaml]] gave an agent
what a deployment *declared* for it to know: rules, worked examples and a
description of the data, all deploy-time files, all read-only. What it did not
give is memory. An agent that answered "which pets have we sold?" with a
published tool call has to find that call again the next time the question is
asked, and the only examples it can recall are the ones an analyst wrote
before the deployment started.

WrenAI ([Canner/WrenAI](https://github.com/Canner/WrenAI), Apache-2.0), the
reference the context tools were translated from, has the missing half: a
write tool, `store_query`, that records a confirmed question with the query
that answered it, and `recall_queries` / `list_stored_queries` reading the
recorded pairs beside the hand-written ones. It has one user, writes each pair
as a file into the project directory, and shows every stored pair to every
later reader.

None of those three properties survives here. donat has roles, subjects and
tenants; its metadata directory is deploy-time input the serving binary never
writes; and a stored pair is **untrusted input written by an agent that a
later agent reads**. The published research the owner was briefed on is
consistent about what that means: a caller with nothing but query access
poisons a shared agent memory with very high success; a pooled same-team
memory leaks without any exploit, and only hard ownership gating closes it;
content classifiers that try to sanitise a memory fail in both directions; and
the agentic-security guidance asks for provenance on every memory, separation
of human-authored from agent-derived content, no promotion to shared knowledge
without human review, expiry of unverified memory, and supersede rather than
overwrite.

Two earlier decisions bound the answer. The engine already writes rows on a
request into its own catalog without that being an admin API
([[declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]]:
"the rule is about authority over the deployment reached through the request
path, not about which rows the engine writes"). And an engine journal that is
not a tracked table carries the tenant itself, because the planner's choke
point does not reach it
([[declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered]],
"The journals needed saying separately").

## Decision

**A deployment lets a role's agent remember with one block of `mcp.yaml`:**

```yaml
context:
  permissions: [customer, staff]
  store_query:
    permissions: [staff]
```

A role that block admits is listed a sixth context tool, `store_query`, after
the five read tools and before the published ones. It takes the user's
question (`nl_query`), the published `tool` that answered it, the `arguments`
it was called with, and optional `tags`. The engine proves the call is one the
caller's role could make now, records it against the caller, and serves it
back to the same caller and nobody else through `recall_queries` and
`list_stored_queries`, labelled as agent-written, until it expires. A pair is
a question and a **published tool call**, never SQL. The engine still runs no
model and no embedding.

What follows are the choices inside that, each of which could have gone the
other way.

**The pairs live in an engine-owned table, not an application table.**
`donat.stored_query` ships as an engine migration, like `donat.file_uploads`
and the command and process journals. It is not tracked, and no GraphQL, REST
or MCP surface reads it as a resource: the only caller-reachable write path is
`store_query`, and its statement takes the role, the subject and the tenant
from the verified session. That is what makes provenance unforgeable by
construction, what keeps an unproven pair from arriving through an ordinary
insert root, and what lets one statement count, evict and keep history — none
of which the planner's insert can express. It is also what makes the feature
declarable from a plain sentence: one block, where an application table would
need a migration, a tracking file, three permissions with presets that must be
exactly right, a cron trigger and a command.

A stored pair is not configuration. It changes no schema, no metadata and no
permission, and it grants nothing: it is proven against the reader's published
tools every time it is read. That is the line ADR 041 draws, so the
deploy-time rule is kept. The reference writes its pairs as files into the
project directory; donat cannot, because the metadata directory is deploy-time
input — this is the forced departure.

**The scope of a pair is `(role, subject, tenant)`, and there is no shared
tier at run time.** Every read and every write is keyed by those three, and
the engine takes all three from the session: the role after `X-Donat-Role`
picked among the roles the token granted, the subject from the session
variable `context.store_query.subject` names (`X-Donat-User-Id` by default),
and the tenant from the variable `tenancy.yaml` declares — read through the
one helper storage already uses, refused in the planner's own sentence when
it is absent, and `''` in a deployment without tenancy. No tool argument names
a scope. Ownership gating is therefore hard, and cross-user poisoning has no
path: the only reader of a pair is its writer. What remains is an injected
document making an agent store a bad pair for its own user, and the proof, the
expiry and the label bound that.

The role is part of the key although the person is the same, because a role is
a desk: what an agent stored at the `staff` desk is not brought to the same
person at the `customer` desk, even where the proof would pass. A request
without a subject stores nothing, and the role an unauthenticated request runs
as may not be given the tool at all — a stored query belongs to a person.

**The tenant is carried by the engine's statement, for this one table.**
`tenancy.yaml` stays the only place a tenant is declared. The statement
compares the claim to the registry's key, cast to the key's catalog type, and
admits the write only while the registry row has a serving status — the gate
every tenanted read and write already passes — so a suspended tenant stores
nothing. What the table does not get is the planner's choke point, because it
is not tracked: the same position as the command replay journal and the
process instance table. The store source must be the tenanted source, so that
erasing a tenant can erase what it stored on one connection.

**A pair is proven when it is stored and again every time it is read; nothing
sweeps for stale ones.** The proof is the one a hand-written example passes at
deploy time: a table tool's arguments go through the builder a live call runs,
as the caller's role, and a saved query's or an action's are held to the
variables it declares. A call the role could not make is refused with the
reasons, and nothing is written. On a read, a pair is served only if its tool
is still published to the reader's role and the proof still passes; one that
fails is skipped without a message, because the reader is not to be told a
pair exists that its role may no longer use. Checking at read time means a
redeploy that unpublishes a tool or narrows a permission hides the pairs that
depend on it at once, and a redeploy back restores them. A sweep would delete
what a rollback needed, would need a per-role proof loop in the background,
and would still leave a window between deploy and sweep.

**Only structural rules are applied to what an agent writes.** The question is
one line of at most 512 bytes; the encoded arguments are at most 4,096 bytes;
there are at most sixteen tags of one to thirty-two letters, digits, `-` or
`_`; and none of it — the tool's name included, before any refusal repeats
it — may hold a control, bidirectional formatting or invisible character: the
set a knowledge file is refused for, applied by the loader's own functions. A
question, being one line, may not hold a tab either. Nothing reads the prose
for intent: a classifier that guesses whether a sentence is an injection is
wrong in both directions, and a refusal the agent cannot predict is worse than
a rule it can.

**`store_query` does not say whether a tool exists.** A tool the caller's role
was not published and a tool nobody published are refused in the same words,
naming the role. The older tools answer differently for the two; this one is
not an existence oracle.

**The label `agent` is reserved, and a hand-written example wins a tie.**
Every served row carries `source` and `path`. A hand-written example has the
source its file names, or `user`, and the path of its file; a stored pair has
the source `agent` and the path `stored_queries/<id>`. A knowledge file may
not claim the source `agent`, so the two kinds cannot be confused by a file.
There is no `source` column: every row of the table has one writer. A stored
pair is scored exactly as a hand-written one and may outrank it — a question
the user already asked, in their own words, earns the whole-question bonus a
generic example does not, and that is the value of memory. On an equal score
the hand-written example comes first.

**The same question addresses the same row.** The id of a live pair is derived
from the role, the subject, the tenant and the trimmed question — SHA-256 over
the four, each framed by its length so that adjacent fields cannot slide into
each other, shaped as a version 8 UUID. Storing a question again therefore
updates the pair in place and returns the same path; two concurrent first
stores meet on the primary key, and one inserts while the other updates. This
is the reference's "same question, same file, updated in place" without a
file, and it is what lets an exact fixture pin a successful store.

**The call a store replaces is kept, one version back, and never served.**
When a question is stored with a different call, the previous one becomes a
superseded row with a random id; an earlier superseded row of that question is
removed. Storing an identical call keeps no copy and only renews the expiry.
An operator can read the superseded row; no tool returns it.

**At the ceiling the oldest pair is evicted, not the store refused.** A caller
holds at most 200 live pairs. The 201st question displaces the pair stored
longest ago; a superseded copy that pair had stays, unserved, until it
expires. A refusal would leave an employee with
a memory nobody but an operator can empty, and pairs that no longer prove
would count against it invisibly; eviction keeps the store self-maintaining.
The ceiling, the 90 days and the one kept version are constants of the engine,
not keys of `mcp.yaml`.

**A pair expires 90 days after it was last stored.** Reads filter on the
expiry, so correctness never waits on anything; a drainable sweep removes
expired rows so that personal data does not outlive its use. The sweep runs
as the engine starts and then hourly, only in a deployment that lets a role
store, in batches that skip rows another transaction holds. It removes what
no read serves and nothing will serve again: a row that expired; a superseded
call whose pair is gone, evicted or forgotten; and a superseded call that is
not the latest of its question. It never removes a pair for failing its proof
— that is the read's to leave out and a redeploy's to bring back.

**When to store is said in the tool's description, not in `initialize`.** The
reference adds a last workflow step only where writing is enabled. donat
answers `initialize` before a session is resolved, so it cannot know whether
the caller may store, and telling every role to call a tool most of them do
not have would be wrong for most. The description is shown only to a role that
has the tool, and carries the guidance: store by default once a call answered
a clear question, not when it failed, was wrong, was exploratory or the user
declined, and in the user's own words. `initialize` is unchanged byte for
byte.

**The write is one statement; the read is one statement and a ranking in
Rust.** A store is one parameterised statement that locks the existing row,
checks the serving gate, keeps the superseded copy, prunes, evicts and
upserts. The parts of such a statement run in no promised order, and a row
that one part has already changed is invisible to a later part that tries to
lock it — so the upsert reads the part that copies the old call, which reads
the part that locks it, and the order is the data's and not the executor's. A
recall or a list is one statement that returns at most 200 rows of
one caller; the proof and the ranking then run in Rust over those rows. They
cannot run in SQL: the proof is the call path's own validators, and the
ranking merges the rows with hand-written examples that live in process
memory. This is not the case the one-statement invariant targets — a response
assembled row by row, or one query per row — and it is recorded here as a
carve-out. The engine lock is not held across either statement.

**A stored pair is in `content` as well as in `structuredContent`.** ADR 015
puts the context tools' answers in `content` because they are deploy-time
declarations, not rows. A stored pair is not a declaration: an agent wrote it
at run time. It is still included, because the only person it is ever served
to is the one whose agent wrote it — it is that user's own earlier words, not
another person's row — and a client that ignores `structuredContent` would
otherwise have a memory it cannot read.

**A pair reaches anyone but its writer only through a human.** There is no
run-time flag that shares a pair with a role or a tenant. `donat memory dump`
writes pairs as knowledge example files; a person reviews them, commits them,
and the deployment is redeployed — at which point each is a hand-written
example, validated per role like every other. Promotion is carried by code
review, not by a tool. For the same reason there is no tool through which an
agent forgets a pair, and no platform-UI surface in this work: the operator's
lifecycle is deploy-time commands in the family of `donat connector
credentials` and `donat tenancy`.

A dumped file names the role and nothing about the person or the tenant, and
carries `source: stored query` — never `agent`, which a file may not claim.
One question is one file: where several people or roles stored the same call
for it, the file names every such role; where they stored different calls,
the one stored last is written and the command says how many there were,
because that is a reviewer's decision and not the tool's. A file that already
asks the question is rewritten where it is and keeps the notes a person added;
a file that asks another question is never taken over. There is no command
that writes a file back into an agent's memory: that is the reverse of the
only direction a pair may travel.

**An operator reads and removes pairs at deploy time.** `donat memory list`
prints whose each pair is, what it asks and what it calls — not what it was
called with, unless asked, because arguments may hold a person's data.
`donat memory forget --id` removes a pair and the call it replaced; `--subject`
with `--confirm` repeating it removes everything one person stored, in every
role and tenant. `donat tenancy erase` removes a tenant's pairs in the
transaction that removes its rows, and `donat tenancy export` writes them out.
None of these changes a permission, and none is reachable over HTTP.

**Where the behaviour came from is recorded in three places and nowhere
else.** The tool's name, its `nl_query` and `tags` arguments and its `path`
result follow the reference's MCP server; the dedupe rules and the file
writer of the dump are translations; the when-to-store guidance is its prose
re-expressed. The functions, line ranges, file hashes and every deliberate
difference are in [[declarative-saas/reference-porting-register]] under
`WRENAI-STORE-QUERY`, `WRENAI-STORE-SOURCE` and `PORT-2026-010` …
`PORT-2026-013`, and the notice is in the root `THIRD_PARTY_NOTICES.md`. No
source file, identifier, comment, error message, table, column or
configuration key names the upstream.

## Alternatives

| Option | Why Not |
|--------|---------|
| An application table the deployment declares, under ordinary permissions | Four files and presets that must be exactly right, where the measure is one plain sentence declared right the first time. The role's insert permission is also a GraphQL and REST insert root, so an unproven pair can arrive and the write-time proof becomes advisory; and the planner's insert cannot count, evict or keep a superseded copy in one statement. |
| Write pairs as files into the metadata directory, as the reference does | The metadata directory is deploy-time input. A serving binary that writes into it is a deployment that reconfigures itself over the request path. |
| A pair shared by a role or a tenant at run time | The pooled tier is the one the research shows leaking without an exploit and being poisoned by a caller with query access only. Sharing goes through a dump and a pull request. |
| Key by subject and tenant only, so a person's pairs follow them across roles | A role is a desk. A pair stored while acting as `staff` would be offered to the same person acting as `customer`, wherever the proof happens to pass. |
| Take the subject or the tenant from a tool argument | Then the scope is whatever the agent says it is. A role, a subject and a tenant are read from the verified session and from nothing else, for the reason a role is never read from a header. |
| Prove at write only | A redeploy that narrows a permission would leave the agent holding calls its role can no longer make, served as if they were good. |
| Sweep unprovable pairs in the background instead of proving on read | Deletes what a rollback would have restored, needs a per-role proof loop, and leaves a window between the deploy and the sweep in which a stale pair is still served. |
| A content classifier over what the agent stores | Fails in both directions, and gives the agent a refusal it cannot predict. Structural bounds and the proof are checkable by the caller. |
| Overwrite the previous call | An operator investigating a bad answer could not see what the pair said before. One superseded version is kept; more would be a history nobody reads. |
| Refuse a store at the ceiling | An employee's memory would fill and stay full until an operator emptied it. |
| Make the ceiling, the expiry and the kept versions keys of `mcp.yaml` | Three numbers no deployment has asked to change, each a way to declare a memory that never expires. Constants until one does. |
| Add the store step to `initialize.instructions` | `initialize` is answered before authentication, so every role would be told to call a tool most do not have. |
| A random id per store | The same question would accumulate rows, an update could not be one upsert, and a successful store could not be pinned by an exact fixture. |
| Keep stored pairs out of `content` | A client that ignores `structuredContent` would have a memory it cannot read, and the reason business tools keep rows out — another party's data — does not apply to the caller's own words. |
| A `forget_query` tool, or stored pairs in the platform UI | The reference's MCP server has no forget tool, and the UI path needs the `donat` schema to be trackable and a tenant column of the registry's type, neither of which exists today. Both are later work. |

## Consequences

An agent that answered a question can find its own answer again, in any
client, without the analyst writing an example for it — and the analyst reads
one block of `mcp.yaml` to know which roles remember. What an agent remembers
is bounded by what its role may call today, visible only to the person it was
stored for, labelled as agent-written, and gone after 90 days without use.

What we pay:

- **The engine's statement, not the planner, carries the tenant for this
  table.** It reads the declared variable and applies the registry's serving
  gate itself. A change to how tenancy scopes a row has one more place to be
  made, beside the command journal and the process instance table.
- **The engine's migrations are required.** A deployment that declares
  `store_query` on a database without `donat.stored_query` does not start, and
  `donat validate` says which command creates it.
- **Stored pairs are invisible to an analyst in the platform UI.** They are
  read through `donat memory list` at deploy time and through no role.
- **Memory is per desk.** A person who works as two roles has two memories.
- **A read costs a proof per stored pair.** At most 200 per call, each the
  GraphQL-text build of one table-tool call or one variable-list check, all in
  memory.
- **Eviction is silent.** The 201st question removes the oldest pair without
  telling the agent which.
- **Two concurrent new questions at the ceiling may leave a caller one or two
  pairs over it** until the next store, and two concurrent stores of one
  question with different calls may leave two superseded copies until the
  next store of that question or the next sweep, whichever comes first: each
  statement sees the table as it was when it began. Both are bounded by the
  caller's own concurrency and accepted.
- **A superseded copy can outlive its pair, until the next sweep.** An
  evicted pair's superseded copy is unserved from the moment its pair is
  gone, and removed by the sweep — within the hour where an engine is
  running.
- **The engine sweeps as it starts.** A deployment that lets a role store
  deletes expired rows on every start, from a table no declaration names.
  Nothing else in the engine removes application-visible state on boot; this
  removes only what no read would serve.
- **A full memory of the largest pairs cannot be listed whole.** Two hundred
  pairs at the ceilings are more than a tool result may be, and
  `list_stored_queries` then refuses in the words every oversized result is
  refused in. `limit`, or `source: agent` with a `limit`, lists the most
  recently stored; `recall_queries` returns at most twenty and always fits.
- **A tenant claim that cannot be the registry's key fails the statement.**
  The claim is compared cast to the key's type, so a claim that is not of
  that type — text where the key is a number — is a database error, not "not
  served": the store is refused as a store that failed and the read as a read
  that failed, in the engine's words, and nothing is written. Such a token
  fails every tenanted request in the deployment the same way; it is a
  misconfigured claim mapping, and the log says so.
- **A subject is whatever the deployment's tokens put in the session
  variable.** A shared or kiosk login is one subject, and everyone behind it
  shares one memory; the review skill names that as a finding.
- **Provenance is a maintained record**, as for the read tools: a change to a
  translated function has to update its register entry.

The work lands in slices behind this decision: the declaration that loads or
refuses, the migration and the checks only the engine can make, and the write
tool first; then the read side over both sources, the lifecycle (expiry sweep,
`donat memory`, tenant erasure and export), the example application and the
skills. The register says which translated function has landed with green
evidence and which is only planned.
