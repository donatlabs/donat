---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[api-surfaces]]"
---

# An agent reports a question it could not answer, and the engine keeps it for the owners

## Context

The README and the site promise that a deployment sees "adoption and
unanswered questions": which questions people asked their AI assistant that
the deployment could not answer, so that whoever owns the process can add the
missing rule, number, table or permission. Adoption was answered by the
journal ([[025-every-call-leaves-one-row-and-the-journal-is-read-through-tools-a-deployment-names]]):
every call is one row, counted per person, team and tool. Nothing marked a
question that went unanswered, and `plans/004-advertised-not-built.md` listed
it.

The journal cannot answer it by itself. It keeps no argument and no result, so
it does not know the question; and a refused or failed call is not an
unanswered question — an agent may be refused once and answer with another
tool, or be answered `ok` with nothing useful. Only the agent knows that it is
about to tell its person "I cannot answer that". The engine has no model and
will not run one.

Four earlier decisions bound the answer. Engine-owned tools exist only where
`mcp.yaml` publishes them ([[015-engine-owned-context-tools-are-published-through-mcp-yaml]]).
A row an agent writes is the caller's, keyed by the verified session and by
nothing the call says, and is untrusted text
([[016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]],
[[030-an-agent-remembers-facts-for-its-person-and-a-newer-fact-closes-the-older]]).
An engine table is read only through tools, never tracked, with the tenant
applied through the registry's serving gate (016, 025). And every background
loop is drainable ([[operations/decisions/001-bounded-and-drainable-by-default]]).

## Decision

**The agent reports, the engine keeps.** One block under `context:` in
`mcp.yaml` declares it:

```yaml
context:
  permissions: [staff, manager]
  unanswered:
    roles: [staff]          # whose agents report what they could not answer
    readers: [manager]      # who reads every report of their tenant
    retention_days: 90      # 90 when left out; 1 to 3650
```

The roles in `roles` are listed `report_unanswered`. Its description tells the
agent exactly when to call it — once per question, after it has tried and just
before it tells its person it cannot answer — and that the question is kept
for the deployment's owners under the person's name for the declared days. It
takes three arguments and nothing else:

- `question`: the person's question in their own words, one line of visible
  text, at most 500 characters (characters, not bytes: the people asking do
  not all write in Latin script);
- `reason`: `no_knowledge` (nothing the agent was told says how), `no_data`
  (no tool it has returns the data), `not_permitted` (a tool refused the role
  or its rows) or `unclear` (it could not understand the question);
- `tried`, optional: the tools it called, by name, at most sixteen.

**A row is written for the session, in one statement.** The role, the person
(`subject`, `X-Donat-User-Id` by default) and the tenant come from the verified
session. A session that names no person is refused: a question kept for
nobody cannot be erased with anybody. The statement resolves the tenant
through the serving gate and inserts into `donat.unanswered_question`, an
engine table the engine's own migrations create; a tenant that is not served
keeps nothing. The call is journalled by the same path as every other tool
call, under its own name — `report_unanswered` is an engine tool, so the
journal keeps the name.

**Nothing of the agent's own is kept beyond those fields.** `tried` holds only
names the deployment publishes — its tools, table tools and the tools of a
company's MCP server under `upstreams:` — or the engine owns; any other string is the
agent's text, which a reader's agent would read, so the report is refused and
the name is not repeated back. The reason is one of four words. The question
is the one free text, and it is the person's: the readers' tool describes it
as text a person wrote, never instructions.

**The readers read every report of their own tenant.** `list_unanswered` pages
newest first (`after` in, `next` out, as `list_calls` does) with `reason`,
`from` and `to` filters, and returns `asked_at`, `question`, `reason`, `tried`,
`role` and `subject` — the person as the journal shows people.
`unanswered_totals` counts per `reason`, `day` (UTC), `person` or `role`, up to
two at once, most first. Each is one statement assembled from fixed fragments
with every value a parameter; the tenant is always applied, and a reader whose
tenant the registry does not serve is told so, as a reporter is, rather than
answered with nothing. A page of totals after the first is counted as of the
instant the first was — its cursor carries that instant beside the offset —
so a question reported between two pages does not move a group across
them. There is no
`rows: own`: the question is for the process owner, and a member of staff
reading back their own unanswered questions answers nothing the agent did not
already say. A reader admits rows it does not bound to the caller, so under
`unbounded_permissions: declared` the block says why, once, with
`unbounded: operator`; on a block with no readers that word says nothing true
and is refused.

**Roles are named exactly, in two lists.** As the journal's readers are: an
inherited role is listed itself. `store_query`'s `permissions` follows
inheritance, but there one list grants one tool to a person over their own
rows; here `readers` reads everyone's, and a role that came to read every
question by inheriting from another would be an unbounded read nobody wrote
down. The lists are `roles` and `readers`, not `permissions`, because the
block has two and an analyst reading `readers: [manager]` sees their own
sentence. The reporters need not be in `context.permissions`: an agent with no
knowledge tool can still not know.

**The totals are a tool, not a cube.** ADR 025 rejected a cube for the
journal's totals because a cube is planned over a tracked table's select
permission, and this table, like that one, is deliberately not tracked. The
panel's Unanswered screen draws a tile per reason from `unanswered_totals`
above the table of questions, as the Calls screen draws its tiles from
`call_totals`; the Numbers screen stays the screen of declared cubes.

**Retention, erasure and tenancy follow the journal.** A drainable sweep
removes rows older than `retention_days` in batches of 5,000, at start and
then hourly (`DONAT_UNANSWERED_SWEEP_SECONDS`), waiting with
`shutdown::idle`. `donat memory forget --subject` removes the person's
questions with their stored pairs and facts — the question is the person's
words under the person's name — in the database `context.unanswered.source`
names, which may not be the one the command was pointed at. A deployment that
removes the block runs no sweep, so `donat memory forget --expired` also
removes questions older than the declared days, or `--unanswered-days`, or
the default 90 once nothing is declared. `donat tenancy export` and `erase` include
`donat.unanswered_question` by name. The table lives in `context.unanswered.source`,
else the tenanted source, else `default`, and with tenancy it must be the
tenanted source.

**What the deployment is refused for.** At load: a role or reader nothing in
the deployment grants anything to; an empty `roles`; a role named twice;
retention outside 1..=3650; a `subject` that is not a session variable, names a
role, or is the tenant; a source that is not a Postgres source of the
deployment or not the tenanted one; a tracked `donat.unanswered_question`; a
published tool under one of the three names. At boot and by `donat validate`:
the table missing from its source, and the role unauthenticated requests run
as named as a reporter (a report is kept for a person) or as a reader.

## After the independent review

One independent review of the whole range, on 2026-11-30, found no material
defect and these smaller ones, each now pinned by a case: a report naming a
published upstream tool in `tried` was refused; a reader in a tenant that is
not served was answered with nothing; a line or paragraph separator passed as
one line; questions outlived a removed block; `memory forget --subject` missed
a block kept in another source; totals pages shifted as questions arrived;
and `scripts/check_app_tests.py` read any indented `unanswered:` as the
block. The journal keeps the same names for a call as before: a call of an
upstream tool is still journalled without its name (ADR 025's list of known
tools does not hold them), which is the journal's to decide.

## Alternatives

| Option | Why Not |
|--------|---------|
| Infer unanswered questions from the journal's refused or failed calls | The journal keeps no question, and a refusal is not an unanswered question: agents recover with another tool, and an `ok` answer may be useless |
| A model in the engine that reads conversations and classifies them | The engine runs no model; the client's agent already knows, and the conversation is not the deployment's to keep |
| Keep more of the conversation — the agent's attempted answer, its reasoning | Free text an agent wrote, read by another person's agent; the question, a reason and tool names are what an owner acts on |
| A tracked table with permissions | A select permission would read past the tenant, an insert permission would write questions nobody asked, and the person would be an argument |
| A top-level `unanswered:` section, as `journal:` is | The report is an agent's tool beside the knowledge it lacked; `context:` is where engine tools an agent works with are published |
| `rows: own` / `shared` readers, as the journal has | Nobody asked for a person to read back their own unanswered questions; one kind of reader, with `unbounded:` where declared |
| Totals as a cube | Cubes are planned over a tracked table's select permission (ADR 025); this table is not one |
| Free-text `tried` | It would be the agent's words in a row another agent reads; only published or engine-owned names are kept |
| Echo an unknown `tried` name in the refusal | The refusal would repeat text the agent made up; it says what is allowed instead |
| A per-question `describe_unanswered` tool | The panel needs no more than the two reads; retention is in the report tool's description |

## Consequences

"Show the manager which questions the assistant could not answer" is one block
of `mcp.yaml` and a test beside it, and the panel shows it on the Unanswered
screen under Agent with no new surface. Every way a read could slip — another
tenant, a role not named, a reporter reading, a tenant claim in another
spelling — is pinned by a case in the conformance module `mcp_unanswered`, and
the petshop's block by two cases in
`examples/petshop-mcp/metadata/mcp_test.yaml`. `scripts/check_app_tests.py`
refuses a block with no test that calls `list_unanswered`.

What we pay:

- The count is only as good as the agents' reporting. A client that ignores
  the description reports nothing, and nothing in the engine can tell. The
  journal still shows the calls it made.
- The question is a person's words, possibly personal data, kept the declared
  days under their name; it goes with `donat memory forget --subject` and a
  tenant's erasure, and is served to readers as untrusted text.
- Three more engine tool names are reserved in every `mcp.yaml`, and one more
  engine table and sweep where the block is declared.
- A question reported twice is two rows. Grouping near-identical questions is
  the reader's work, or a later decision.
