---
type: decision
status: accepted
date: 2026-11-28
features:
  - "[[api-surfaces]]"
---

# Engine-owned context tools are published through `mcp.yaml`, and by nothing else

## Context

An employee plugs donat into whatever LLM client they use, and the agent on the
other end has never seen the deployment. `tools/list` tells it the names and
input schemas of the tools its role was given. It does not tell it what a
`status` of `pending` means, that prices are in dollars, which tool answers
"what did we sell last week", or which tables a saved query reads. Today the
only way to give an agent that is to paste it into every client's system
prompt, where nothing checks it against the metadata and no role scopes it.

Two facts shaped the answer.

- **`mcp.yaml` is an allowlist** ([[007-explicit-mcp-publication-metadata]]).
  Every agent-visible tool is there because a deployment named it and named its
  roles. A tool that appears because the engine owns it would be the first one
  nobody published.
- **`resources.schema.enabled` is reserved and refused**
  ([[008-defer-mcp-schema-resources]]), and it names an MCP *resource*.
  ChatGPT and several other clients implement tools only, so a schema served as
  a resource reaches a fraction of the clients a tool reaches.

The behaviour was not designed from nothing. WrenAI
([Canner/WrenAI](https://github.com/Canner/WrenAI), Apache-2.0) solves the same
problem for agents that write SQL, and
[[platform/research-wrenai-deep-read]] reads it at one commit. Its knowledge
files, schema text and lexical search transfer; its single reader, its silent
skipping of malformed files and its embedding index do not.

## Decision

**A deployment declares what its agents should know in files beside its
metadata, and publishes the tools that serve it with one section of
`mcp.yaml`.** `knowledge/rules/<id>.md` holds one prose rule,
`knowledge/examples/<id>.md` pairs a question with the published tool call that
answers it, and each file names the roles that may read it. `context:` in
`mcp.yaml` names, in one `permissions` list, the roles that get the
engine-owned context tools, and may add a short public sentence to
`initialize.instructions`. There are five tools, all read-only:

| Tool | What it answers |
|---|---|
| `get_instructions()` | The business rules the caller's role may read, concatenated. |
| `recall_queries(question, limit)` | Worked examples similar to a question, each a question paired with a published tool call. |
| `get_context(question, limit, item_type, model_name)` | The schema fragments relevant to a question: the whole schema text while it is small, search results above a threshold. |
| `describe_schema()` | The whole schema text for the caller's role. |
| `list_stored_queries(source, limit)` | Every worked example the role may read, optionally by source. |

The engine runs no model, no embedding and no SQL for any of them: everything
is computed from the metadata loaded at boot and the catalog, per role.

The surface later gained a sixth tool, and its only write: `store_query`,
published by its own role list under `context.store_query`, which records a
question with the published tool call that answered it for the caller alone —
see
[[016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]].

What follows are the choices inside that, each of which could have gone the
other way.

**The context tools exist only under `context:`.** No `mcp.yaml`, or one
without the section, and none of the five is listed or callable, and
`initialize` says what it says today. `context.permissions` is the act of
publication, with the semantics of `permissions` on any other tool, and one
list publishes all five: they are one surface, and five lists would be five
things to keep in agreement for it.

**A knowledge file loads or the deployment does not.** A `knowledge/` directory
with no `context:` section refuses to load, because it is a declaration nothing
would ever serve
([[declarative-saas/decisions/034-a-declaration-the-runtime-ignores-is-a-defect]]).
For the same reason a file with `roles: []`, an unknown front-matter key, a
missing or unclosed fence, a field over its ceiling, a control, bidirectional
formatting or invisible character, or a stray file under `knowledge/` is a
load error that names the file, never a skip. An overlay composed with `extends:` adds
knowledge to its base and cannot replace a base file: the same id twice is
refused.

**The schema description is the published surface, never the role's schema.**
For a role it covers the tools `mcp.yaml` publishes to that role, the tables
those tools reach, and the columns of those tables the role can see through
them. A table the role may select but no published tool touches is absent. The
text therefore discloses nothing that `tools/list` and calling the published
tools would not, and publishing a tool stays the single decision.

**A tool puts a table in a role's view only if the role holds the permission
that tool needs there.** Not any permission: a query tool or a selection in a
saved query needs select, an insert tool insert, an update tool update, a
delete tool delete. A saved mutation is held by its root field — `insert_…`
needs insert, `update_…` update, `delete_…` delete — and what it reads back
under `returning` needs select as any selection does; a root the role may not
run puts nothing in the view, what it would have read back included. A tool
without its permission can only refuse, and what a refusal is about is not the
role's to hear of: an update tool published to a role that may only select
used to describe the table to it, and a query on a table a role may only
insert into used to hand it the table's comment. A column the role may write
and not read is in the view, and is marked as write only. The gate is per
touch and not per document: a saved query one of whose several selections a
role cannot make is refused whole when it is called, and still contributes
the selections the role can make. That is a cost named below.

**A name is told whole or not at all.** The schema text never names a column
outside the view, so three things follow from the view rather than from the
table. A relationship is listed only when the table it leads to is in the
view *and the role may select both ends*: a table can be in the view for
writing only, and the role's GraphQL schema has no field that leads from, or
to, a table it cannot select. Its join condition is printed only when the role
*reads* every column on both sides of it — a column that is in the view only
because the role may write it does not count, a join being a way of reading;
otherwise the relationship is named and what it joins on is not. A primary key is printed, and a column marked as part of one, only when
the role sees every column of the key: half a key would read as a shorter key
than the table has. A relationship is named `<table>_<field>`, because it is
declared on a table and two tables may each call theirs `owner`.

**A context tool's answer is in `content` as well as in `structuredContent`.**
A business tool keeps its result out of `content`, because rows are untrusted
and `content` is what a model reads. What the context tools return is not
rows: it is what the deployment declared at deploy time — catalog names and
types, comments, and knowledge files that passed the load-time
control-character check — and a client that ignores `structuredContent` has
only `content` to give its model. So `content` carries the result object as
compact JSON, the same object `structuredContent` holds, under the same 1 MiB
ceiling as every other tool result.

**The ceiling is held against what is sent, and a role whose answer cannot be
sent stops the boot.** A context tool's result ships twice — as an object, and
again as a string in which every quote, backslash and line break of the first
copy is escaped once more — so the 1,048,576 bytes are measured over both
copies together, not over the object alone as they were. Measured on the
answers of the conformance deployment and of `examples/petshop-mcp`: a text of
*n* bytes is sent as 2.04 *n* (the forty-table schema of the conformance
suite: 42,519 bytes of text, 86,581 sent) to 2.26 *n* (answers of a few
hundred bytes, where the 106-byte envelope still shows), and in the worst
case as 6 *n* — a line break is one byte of text, two in the object and three
in the string; a quote is one, two and four. So no limit on the size of a text is both safe and fair: one that
survives the worst case refuses an ordinary text at a third of what could be
sent. The engine therefore measures the thing itself. Three answers grow with
what a deployment declares and have no argument that could shorten them by
default — a role's rules, its schema text, and the list of its worked examples
— and when the engine compiles its state, and in `donat validate`, each is
encoded for each role exactly as its tool would send it and refused when it
is over, naming the role and the size:
`the schema role `<role>` is told is <n> bytes as describe_schema sends it; a
tool result is at most 1048576`, and the same sentence for
`list_stored_queries` and `get_instructions`. In practice that is about
513,000 bytes of schema text for one role, and about 60 worked examples of
the largest size a file may have. The 262,144-byte bound on a role's rules
stays as it was, in bytes of text; it is the first to refuse unless more than
half of the text is quotes and backslashes. `recall_queries` and the search
branch of `get_context` return at most twenty items and are checked when they
answer, as before.

**A comment is rendered as one line of visible text, and is not refused at
load.** Table, column and relationship comments reach `content` through the
schema text, and unlike a knowledge file they arrive in metadata the engine
must keep loading as it was exported: an existing project may carry a comment
of several lines, and refusing it would break the promise that v2 metadata
loads without conversion. So the comment is made safe where it is rendered
rather than where it is read. Every run of whitespace, line breaks included,
becomes one space and the ends are trimmed, because the text is one line per
model and per column and a line break in a comment would start a line the
format does not have. C0 and C1 control characters and the bidirectional
formatting characters a knowledge file is refused for are dropped, because
either could show the reviewer of a metadata diff something other than what
the model is given. A comment with nothing left is no description. The set of
bidirectional characters has one definition, in the metadata crate, used by
the knowledge loader, by the schema text and by the tool error messages.

**A character nobody can see is refused in a knowledge file and dropped from
the schema text.** Beside control and bidirectional characters, the set now
holds the usual carriers of a sentence a reviewer is not shown: the Unicode
tag characters U+E0000–U+E007F, which spell ASCII invisibly, the zero-width
space, non-joiner and joiner (U+200B–U+200D), the word joiner U+2060, the
soft hyphen U+00AD, and a byte-order mark U+FEFF anywhere but the first
character of a file. A knowledge file that holds one — in its text or behind
a YAML escape — is refused naming the file, the line or the field, and the
code point, because the analyst cannot find it by looking; the schema text
drops it from a comment, as it drops a direction override. The cost is real
and accepted: a zero-width joiner is also what holds an emoji sequence
together, and a zero-width non-joiner is ordinary orthography in Persian and
several Indic scripts, so a knowledge file in one of those cannot use it.
Tool error messages keep the narrower set; they carry no deploy-time text.

**Every name the schema text prints is one line of visible text, as a comment
is.** A table, column, type or relationship name comes from the catalog or
from metadata, and a quoted identifier may hold anything: a column named
`x` + line break + `### Model: secrets` used to start a model the schema does
not have. Every such string now goes through the cleaning a comment goes
through before it is printed — whitespace runs to one space, hidden
characters dropped — so the text has exactly the lines its format has.

**A column goes by its GraphQL field name.** `describe_schema`, the join
conditions and the search items print `column_config.<col>.custom_name` or
`custom_column_names` where a table declares one, because that is the name a
saved-query tool returns the column under and the name an agent will see in a
result. A rule's `applies_to.columns` is still written in catalog names, as
permissions are.

**What a knowledge file names is proven for every role it names, before the
engine serves.** The loader refuses a role nothing declares, a role
`context.permissions` does not admit, and a tool that is not published to each
named role. The engine, which has the catalog, refuses a rule that applies to a
table or a column outside the view of a role it names, and a worked example its
tool would refuse: a table tool's arguments go through the builder a live call
runs, once per named role, and a saved query's or an action's are held to the
variables it declares. It also refuses a role whose rules do not fit in one
`get_instructions` answer (262,144 bytes). Each of these stops the boot and is
reported by `donat validate`, so a file is withheld only from roles it does not
name, never silently from one it does.

**An example is served to a role only when it is proven for that role.** A
role list admits an inherited role through the roles under it, and the proof
used to run only for the roles a file names — so an inherited role with a
narrower permission of its own (a direct permission replaces what the parents
grant), or one whose parents' insert permissions disagree and resolve to
none, was shown a call its tool would refuse it, arguments and column names
included. Now the proof decides the view: a role the file names literally
still stops the boot when the call would be refused, as before, and a role
that is merely admitted has the example withheld, without a message — it was
never promised it. A rule already worked this way: it is served only where
everything it applies to is in the role's view.

**A rule has no `tags`, and an example's body is served.** Both were loaded
and read by nothing, which is the defect
[[declarative-saas/decisions/034-a-declaration-the-runtime-ignores-is-a-defect]]
names. A rule is returned whole by `get_instructions`, so there is nothing a
tag on one could select: `tags:` in a rule is now an unknown key, and refuses
the file. An example keeps its tags, which both example tools return. The
text under an example's front matter is notes for the agent, and is returned
as `notes` by `recall_queries` and `list_stored_queries` to every role the
file names — absent, not empty, for a file with no body. Notes are returned
and not searched: the ranking is the reference's, over the question and the
call.

**`donat validate` holds a source's tables to a database only when it knows
whose database it read.** It introspects one. With `--source`, or with one
Postgres source, that catalog is that source's; with several and no
`--source` it is given to none, and every table is held to what the metadata
says — a rule about a column cannot be disproven, and is not. Handing the one
catalog to every source, as it did, checked one source's `pet` against the
columns of another's. The boot, which reads every source, proves the rest.

**The walk over a saved query is linear in the document.** It decides which
tables a saved query reaches, at boot and in `validate`. A fragment is walked
once for each place it can mean something different — per root field, per
table and per kind of selection — however often it is spread, so
`fragment f on pet { ...f ...f id }`, which used to be 2^65 expansions, and a
chain of thirty fragments each spread twice, cost what one spread costs. The
GraphQL layer still refuses a fragment cycle when the tool is called.

**A nullable variable a call leaves out is null.** A saved-query tool whose
query declares `$limit: Int` used to fail when the argument was omitted —
`expecting a value for non-nullable variable: "limit"` — although `tools/list`
marks nothing required. The cause was not in the MCP adapter: the planner
resolved every variable from the request and the declared defaults, and had
no notion of a variable that may be absent. It now gives a declared, nullable
variable with no default the value null, on every surface that plans a
document — GraphQL, REST endpoints and MCP alike — and a null `limit`,
`offset`, `where`, `order_by` or `distinct_on` on a selection is one that was
not given. A variable declared with `!`, or not declared at all, is refused
as before, in the same words. Null and not "absent" on purpose: a comparison
against a null variable is still judged as a comparison against null, so a
filter is never silently dropped from a delete or an update because an
argument was left out.

**The five tool names are the engine's in every `mcp.yaml`.** A published tool
may not take one of them whether or not the file has a `context:` section: a
deployment that adds the section later must not find a tool of its own
shadowed, and the check needs no knowledge of what a base composes.

**Knowledge is deployment-wide, not per tenant.** It is deploy-time files, and
`tenancy.yaml` scopes rows, not metadata. Every tenant is served the same text
for a given role, and no context tool reads a tenant claim or a row, so there
is nothing of one tenant's to leak to another.

**Search is lexical and in-process, over documents built once.** It scores
the overlap between the words of a question and the words of each item. What
a question is matched against — each worked example's words and row, each
schema item's sentence and words, per role — is built when the engine compiles
its state, so a call tokenises the question and scores; it serialises no
example and renders no schema. There are no embeddings: an embedding
model is a second binary or a network call, its ranking changes with its
version, and a corpus of at most two thousand short files does not need it.
What the deployment searches is what it committed, and the same question
returns the same order for the life of the process.

**Every bound on what a deployment declares is in UTF-8 bytes.** A rule body is
at most 16,384 bytes, a description 256, all knowledge files together 4 MiB,
and a question put to a search 512. A character outside ASCII is two bytes or
more and costs a model more than an ASCII one, so counting bytes errs toward
the smaller answer, which is the safe direction. Two counts are not sizes of a
declaration and stay counts of characters: a tag is one to thirty-two letters,
and the threshold up to which `get_context` serves the whole schema text is
30,000 characters. That threshold is the reference's, kept as it is: it decides
which of two correct answers a caller gets, not whether a declaration is
accepted, and a schema with text outside ASCII is still searched sooner than
its token count strictly requires.

**Above the threshold, schema search is the same lexical search.** The
reference ranks schema fragments by embedding similarity. Here each model,
column and relationship of the caller's view is one sentence, scored by the
words it shares with the question exactly as a worked example is, with ties
broken by kind, then model, then name. A model that is not in the caller's view
is a name that matches nothing, which is the answer an unknown name gets.

**Where the behaviour came from is recorded in three places and nowhere else.**
The knowledge loader, the lexical search, the schema text and its search items,
and the switch between the whole text and search are Rust translations of
WrenAI functions at commit `7ec42c34e26ae883d7a8dbed8423a936463b592d`. The
functions, line ranges, file hashes and every deliberate difference
are in [[declarative-saas/reference-porting-register]] under `WRENAI-CONTEXT`,
and the notice is in the root `THIRD_PARTY_NOTICES.md`. No source file,
identifier, comment, error message, tool name or configuration key names the
upstream. A Rust file that holds translated code carries one neutral line
pointing at the notices, which is the per-file statement of change Apache-2.0
§4(b) asks for.

## Alternatives

| Option | Why Not |
|--------|---------|
| List the context tools in every mode, because the engine owns them | The first agent-visible surface a deployment did not publish, in a file whose whole point ([[007-explicit-mcp-publication-metadata]]) is that nothing is. It would also rewrite the legacy six-tool `tools/list` fixture for a mode documented as local exploration. |
| Switch them on with the reserved `resources.schema.enabled` | The flag names a resource, and [[008-defer-mcp-schema-resources]] ties accepting it to `resources/list` and `resources/read`. Reusing it for tools makes it mean two things, and the day a resources mirror exists there is no flag left for it. |
| Serve the text as MCP resources or prompts | Not implemented by ChatGPT and several other clients. A tool is the one primitive every client has. |
| One `permissions` list per tool | Five role lists to keep in agreement for one surface, and no deployment has asked to publish the rules without the examples. |
| Describe the role's whole GraphQL schema | Discloses tables a deployment tracked and permitted but did not publish to agents, so publishing a tool would stop being the single decision. |
| Skip a malformed knowledge file | The file disappears from recall with no message, and the analyst learns of it when an agent answers wrongly. A declaration that parses to nothing is the defect [[declarative-saas/decisions/034-a-declaration-the-runtime-ignores-is-a-defect]] names. |
| `roles: []` means "serve nobody" | The same defect, spelled deliberately. `mcp.yaml` already refuses an empty `permissions`. |
| An example is SQL or a GraphQL document | An agent here calls published tools, and `sqlgen` owns the statement. A tool call is the thing the agent will actually send, and `validate` can prove it is admissible for each role the example names. |
| Embedding search | A model to ship or call, a ranking that moves with its version, and nothing lexical search cannot find in a corpus this small. |
| Count characters for the bounds on declarations | Understates what a non-Latin text costs a model, in the unsafe direction. |
| Count bytes for the schema-text threshold | The one number here that is the reference's own, and the rule for this work is to translate it rather than re-derive it. Nothing is refused by it either way. |
| Keep the context tools' answers out of `content`, as business tools do | A client without `structuredContent` would hand its model the sentence "result data is available in structuredContent", and the tools would be useless in it. The reason business tools do it — untrusted rows — does not apply to deploy-time declarations. |
| Refuse a comment with a line break or a hidden character at load, as a knowledge file is refused | Metadata exported from an existing project loads without conversion, and multi-line comments are ordinary there. A refusal would turn a description nobody thought of as a declaration into a deployment that does not start. |
| Render a comment as it is written | A line break in one breaks the one-line-per-column shape of the text a model parses, and a bidirectional override in one shows a reviewer of the metadata a different sentence from the one the model reads. |
| Print every relationship's join condition | Names a column of the other table whether or not a published tool lets the role see it. |
| Per-tenant knowledge | Knowledge is files loaded at boot, and a tenant arrives at run time. Notes an agent keeps per tenant are rows under ordinary permissions, which is later work. |
| Credit the upstream in a comment beside each translated function | The owner's rule keeps the reference's name out of source, identifiers, messages and keys. Three documents hold the record; scattering it over files makes it a thing that drifts. |

## Consequences

An agent that connects to a deployment can read the business's rules, find a
worked example for a question and read the data it can reach in words, in any
client, under its role — and an analyst can read a rule file and see their
requirement in it. A file that would never be served, or that is malformed,
stops the deployment at load rather than at the first wrong answer.

What we pay:

- **Search finds words, not meanings.** A question phrased with none of the
  words a rule or an example uses does not find it; the description line of a
  rule and the question of an example are what an analyst writes to be found
  by.
- **Legacy mode gets nothing.** A deployment without `mcp.yaml` has no context
  tools and cannot declare `knowledge/` at all.
- **A typo beside `context:` is still silent.** The top level of `mcp.yaml`
  does not refuse unknown keys, so `contxt:` is ignored — until the deployment
  also has a `knowledge/` directory, at which point the missing section stops
  the load. `context:` itself refuses unknown keys.
- **`initialize.instructions` is public.** `initialize` is answered before a
  session is resolved, so whatever a deployment writes there is readable by an
  unauthenticated caller.
- **A comment is trusted as a knowledge file is, and cleaned rather than
  checked.** Table, column and relationship comments reach `content` through
  the schema text. They are deploy-time declarations, but unlike knowledge
  files they are not refused at load for a control or bidirectional
  formatting character: the schema text drops those and folds the comment to
  one line when it renders it. What is served can therefore differ from what
  is written — a comment laid out as a list reads as one sentence, and a
  hidden character disappears without a message. `donat validate` does not
  report either; the comment as GraphQL introspection shows it is unchanged.
- **A saved query is gated touch by touch, not as a document.** GraphQL
  refuses a document whole; the view admits each selection the role can make.
  A saved query that selects from two tables, published to a role that may
  select one of them, can only refuse that role — and still puts the one
  table, with the columns the query names, in its view. Nothing is disclosed
  that the role could not select; what is wrong is that the text describes a
  table through a tool that will not run. Holding a saved query to all of its
  touches would be exact, and is not done here.
- **A deployment can now be refused for its size per role.** A role told more
  than about half a megabyte of schema text, or given more worked examples
  than one answer can carry, stops the boot, where it used to start with a
  `describe_schema` or a `list_stored_queries` that could only fail. The
  remedy is to publish less to the role, or to split it.
- **An omitted nullable variable is null on every surface.** A GraphQL or REST
  client that relied on the refusal — and none of the conformance fixtures
  does — now gets the result a null gives.
- **Strictness costs a deployment its boot.** One stray `notes.txt` under
  `knowledge/` refuses the whole metadata directory. That is the intended
  trade: the alternative is a file somebody believes is served.
- **Provenance is now a maintained record.** Register entries carry line
  ranges and hashes against one upstream commit. A change to a translated
  function that departs further from the source has to update its entry's
  "Adaptation" line, or the register stops being true.

The work lands in slices behind this decision — knowledge files that load or
refuse first, then their cross-references to roles and published tools, then
the tools themselves — and the register says which translated function has
landed with green evidence and which is only planned.

## Later, 2026-11-29: cubes are part of what an agent is told

A deployment may now declare metrics
([[017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]]).
Where it publishes both `context:` and `metrics:` and the caller is admitted to
both, the context tools describe the caller's cubes: `describe_schema` renders
one block per cube in the caller's view after the relationships, `get_context`
gains the four record kinds `cube`, `measure`, `cube_dimension` and
`time_dimension`, the `initialize` text gains a step that points at the metric
tools, and a worked example may name `query_cube`, its arguments proven for
every role it names without being executed. Nothing in this decision moved:
the context tools still run no SQL, no GraphQL and read no row — the cube
blocks are deploy-time declarations and catalog types, cut to the role — and
the three metric tools are published by their own section because one of them
does read rows. This lands with the tools; the register says when.

Two details of how it landed. `get_context` accepts the seven kinds for
`item_type` in every deployment and names all seven when it refuses one, and
its definition in `tools/list` lists the four cube kinds only where the
deployment has a `metrics:` section: a deployment without one is listed the
tool it was always listed, byte for byte. And the `initialize` text is no
longer under 2,000 bytes in every deployment. The step about metrics is 125
bytes, so `context:` and `metrics:` together with the longest
`context.instructions` the loader allows come to 2,098; the bound on
`context.instructions` was not lowered for deployments that publish both, and
a client that cuts instructions at 2,000 bytes cuts the end of the
deployment's own text there.

## Amendment, 2026-12-01: a deployment may describe no table

`context.data: false` keeps the rules, worked examples and skills, and makes
`describe_schema` and `get_context` describe no table, column or relationship
(an empty schema, served whole). It is for a deployment whose published tools
are the whole contract and whose tables are its own workings, not its
callers' data: the hosted cloud's console, where listing `organization`,
`org_secret` or `provision_job` told a customer's agent how the control plane
is built and helped it do nothing. What the role's tools reach is still worked
out, so examples and rules are proven against it exactly as before; the tools
stay listed, so a client that follows the `initialize` workflow is told there
is nothing to describe rather than refused. The panel shows no Data view for
such a deployment. Default `true`: every existing `mcp.yaml` is unchanged.
