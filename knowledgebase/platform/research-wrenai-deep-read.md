---
type: research
status: draft
date: 2026-11-28
---

# WrenAI, read for what an agent needs to understand a business

A reading of [Canner/WrenAI](https://github.com/Canner/WrenAI) at commit
`7ec42c34e26ae883d7a8dbed8423a936463b592d` (2026-11-25), taken to decide what
donat ports for the "business handed to agents" direction. Companion to
[[research-what-a-platform-needs]].

**Licence.** The root `LICENSE` is a path table: `core/**`, `sdk/**`,
`skills/**`, `examples/**` are Apache-2.0, `docs/**` is CC BY 4.0. Source files
carry no copyright header and the checkout has no `NOTICE` file; the Apache
appendix reads "Copyright 2024 Canner, Inc.". Under
[[declarative-saas/decisions/001-declarative-saas-runtime-and-porting-policy]]
a source-level port is admissible, and each ported file needs its row in
[[declarative-saas/reference-porting-register]] (path, SHA-256, destination,
red test) and its notice in `THIRD_PARTY_NOTICES.md` in the same pull request.
What is ported, and what is planned for a later slice, is in the register
under `WRENAI-CONTEXT` and "Source-level ports", decided in
[[api-surfaces/decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]].
The register's line ranges supersede the ones in this note's port map, several
of which were wrong; this note itself records no bytes copied.

**How it was read, and how far to trust it.** `mcp_server.py`,
`memory/markdown.py` and `memory/index_backend.py` were read directly. The rest
was read by delegated passes, one per area, each reporting `path:line`
references; only one pass spot-checked its references. Behaviour was never
observed — nothing from the checkout was run. A function is re-read at its
source before it is ported; the line ranges below are where to look, not
evidence.

## What WrenAI is at this commit

Three products in one repository, of very different relevance.

1. **A semantic project** — YAML models, relationships, views and cubes
   compiled to `target/mdl.json`, plus a Rust SQL planner (`core/wren-core`)
   that rewrites SQL written against model names. Agents write SQL.
2. **Memory** — a text rendering of the schema, a chunked index of it, and
   question→SQL pairs stored one markdown file each, recalled by embedding
   search (LanceDB) or by a dependency-free token-overlap fallback.
3. **A governed agent service** (`wren serve agent`) — a long-running MCP
   server that fronts a private worker model, publishes a capability catalogue,
   budgets attempts, bounds results, and returns host-built evidence instead of
   model prose.

donat has no use for the first as code: an agent here calls published tools and
`sqlgen` owns the statement. The second is where the portable logic is. The
third is where the portable *ideas* are, and it is the part closest to what
"AI staff" means.

## What is smaller than its documentation

Worth knowing before copying a shape that turns out to be a placeholder.

- **Only two knowledge kinds are live.** `knowledge/rules/*.md` and
  `knowledge/sql/*.md` are read. `glossary/`, `metrics/` and `caveats/` are
  directories created with a `.gitkeep`; no parser for them exists. In
  practice synonyms go into rules, metrics into cubes, caveats into bracketed
  tags in column descriptions.
- **Rules have no structure and no limit.** Files are read in sorted order,
  stripped, and joined with a blank line — no headers, no size cap, no
  per-reader scoping.
- **A malformed example is skipped silently.** Bad front matter returns an
  empty mapping and the file disappears from recall with no validation message.
- **Nothing checks an example against a changed schema.** Staleness detection
  covers "the index is behind the markdown", not "this query no longer runs".
- **Storing an example is gated by a sentence, not by code** — the workflow
  prompt says "once the answer is confirmed correct". The agent skill says the
  opposite ("store the query by default").
- **Cube hierarchies and `refresh_time` do nothing.** Hierarchies are
  name-checked at load and never read at query time; nothing is materialised.
- **Cube filter values are strings.** `amount:gt:100` renders `> '100'`;
  `LIKE` wildcards are not escaped; quote handling doubles `'` only.
- **Evaluation is one human-graded A/B** over twenty questions with no
  expected answers in the repository.

## The ideas, ranked by what they would change here

1. **Files are the source of truth; every index is derived and disposable.**
   Knowledge is committed markdown and YAML. The search index is rebuilt from
   it and can be dropped. This is already donat's shape for metadata, and it
   settles where knowledge lives: beside the metadata, loaded at boot.
2. **An enforceable rule is declared beside the prose that explains it, and is
   never inferred from the prose.** WrenAI puts a typed, closed `defaults:`
   block in the front matter of a rule file; an invalid declaration fails
   validation "so a typo cannot silently turn enforcement off". For donat the
   enforcement half already exists (permissions, validators, command guards);
   the idea to take is the *pairing* — the sentence an agent reads and the
   declaration the engine enforces live in one file and are checked against
   each other.
3. **A capability catalogue with honest limits, discovered before planning.**
   Each capability has `id`, `description`, `inputs`, `outputs`, `limits`, and
   a tool is registered only if policy permits it. `mcp.yaml` is most of this
   already; what it lacks is limits and outputs stated for the reader.
4. **Context is disclosed under a byte budget and paged, never truncated.** A
   one-line-per-item index (512–8192 bytes), then `list` → `select` → `read`.
   The whole schema text is returned while it is under 30,000 characters and
   searched above that.
5. **An error says whether anything ran, then how to rewrite.** The shape is
   `{error, code, hint}`, the hint opens with "This … was NOT executed", gives
   a positive recipe, and the host — not the model — counts retries (two
   rewrites, one engine retry). Coarse failure reasons map to retry / reformulate
   / report.
6. **Clarification is a status, not a guess.** `needs_clarification` returns
   the question; the calling agent must relay it and may not answer for the
   user.
7. **Evidence is built by the host from what ran**, including an explicit list
   of what it did not verify. Model prose never crosses the boundary.
8. **A preset can only narrow.** Its policy is evaluated in addition to the
   deployment policy, never in its place. This is the rule a per-agent toolset
   must obey.
9. **A definition climbs a ladder.** A prose rule while it is still debated; a
   declared object once agreed; examples that point at the object rather than
   restating it.
10. **Curation is append-only with a fixed routing table.** Fixed sinks, fixed
    headings, greppable tags (`[enum] [unit] [null] [pii]`); a contradiction is
    listed for a human, never resolved by the agent.
11. **An unknown id and a forbidden id are refused identically**, so discovery
    cannot be used to probe what exists.
12. **Skills ship inside the binary and CI checks that every command a skill
    names exists.** donat's change gate already asks for a measurement on a
    skill edit; a mechanical "the named thing exists" check is the cheaper rung.

## Port map

*Translate* means a line-by-line port with a register row. *Re-implement*
means donat-owned code against donat's own types, with WrenAI recorded as a
behaviour reference. Paths are under `core/wren/src/wren/` unless they start
with `core/`.

| Source | What | Mode | Destination in donat |
|---|---|---|---|
| `memory/markdown.py:32-93` | Example-file format: front matter `nl`, payload, `source`, `tags`; slug rule; loader | Translate | `crates/metadata` knowledge loader. The payload becomes a tool call, and a malformed file becomes a load error |
| `declared_defaults.py:185-198`, `core/wren-context-loader/src/project.rs:1863-1930` | Front-matter splitting (BOM, delimiter at column 0) | Translate (the Rust one) | same loader |
| `memory/index_backend.py:26-107` | Token-overlap search with a whole-query substring bonus and a deterministic tie-break | Translate | in-process knowledge search behind `search_knowledge` |
| `memory/schema_indexer.py:94-306`, `611-653` | Schema → prompt text: block order, column suffix order | Translate | `crates/server/src/mcp.rs`, fed the role's already-filtered schema; dbt fields dropped, tools listed where views were |
| `memory/schema_indexer.py:309-608` | One sentence per table, column, relationship: search documents; 20-column and 200-character caps | Translate | same search index |
| `memory/schema_indexer.py:70`, `memory/store.py:313-344` | Full-versus-search switch at 30,000 characters | Translate | the per-role schema tool |
| `context_adapter.py:974-1083`, `623-630` | Byte-budgeted index lines and pagination; UTF-8-safe clip | Translate | MCP context index |
| `context_adapter.py:1107-1180` | Id resolution; identical refusal for unknown and forbidden | Translate | same |
| `mcp_server.py:41-71` | Ask for one row more than the cap, report `truncated` | Translate | MCP query tools |
| `agent_service.py:411-424`, `1225-1255` | Hint catalogue and `{error, code, hint}` assembly | Re-implement | MCP tool errors; the wording pattern is what transfers |
| `agent_service.py:374-408` | Attempt budgets counted by the host | Re-implement | later slice |
| `agent_service.py:481-498`, `service_presets.py:23-67` | Capability schema; narrow-only presets | Re-implement | `mcp.yaml` |
| `core/wren-core/core/src/mdl/cube.rs:25-153`, `196-263`, `587-639` | Metric request types, request validation and messages, filter-value rules | Translate | `crates/schema/src/metrics.rs`; register `PORT-2026-014` ([[declarative-saas/reference-porting-register]]) |
| `core/wren-core/core/src/mdl/cube.rs:641-1585` | Cube tests as behaviour fixtures | Translate selectively | `crates/sqlgen` and `crates/schema` tests, `crates/conformance/fixtures/mcp/metrics`; register `PORT-2026-020` |
| `core/wren-core/core/src/mdl/cube.rs:410-585` | SQL generation for a cube | **Do not port** | `crates/ir` + `crates/sqlgen`; keep only the contract (select order, `name__grain`, half-open range); register `WRENAI-METRICS-SQL`, behaviour only |
| `core/wren-context-loader/src/digest.rs:118-217` | Content digest over path, length, bytes | Skip for now | donat loads once at boot |
| `context.py:997-1668` | Project validation | Skip | donat's `validate` already owns this |

Roughly 1,500 lines of deterministic logic are worth translating before the
metrics slice, and about 250 more with it.

## What does not transfer

Everything that exists because the agent writes SQL: `run_sql`, `dry_run`,
`dry_plan`; `policy.py`, `read_only.py`, `agent_sql.py` (the sqlglot gate,
view expansion, literal-disclosure checks); the declared-default *checker*
(about 1,800 lines proving a filter is present in agent SQL — donat injects it
at the choke point instead); seed question→SQL pairs generated from the
schema; hiding a column by omitting it from the model; the project-wide column
denylist (per-role select permissions are the stronger form); Cedar; the
private-worker architecture and its IPC; LanceDB and the embedding backends;
`store_query` writing into the project at run time.

## What it leaves for donat to decide

- **Role scoping of knowledge.** WrenAI has one reader. Here a rule, an example
  and a schema description are per role, and a rule naming a column the role
  cannot select must not be served to it.
- **What an example is.** A question paired with a published tool and its
  arguments, validated at `donat validate` against the tool's input schema for
  each role that may see it. WrenAI validates nothing here.
- **Whether a metric changes meaning under a row filter.** A measure summed
  over rows a role may see is a different number per role. It has to be
  declared, the same way an unbounded permission is.
- **Typed measures or free SQL.** WrenAI's measure is a SQL expression string;
  donat's would have to be an aggregate over a column to pass the IR.
- **Where an agent's own notes go.** WrenAI writes confirmed pairs back into
  the repository. donat's configuration is deploy-time, so run-time memory is
  ordinary rows under ordinary permissions, and promotion into knowledge is a
  pull request.

## Not read

`dbt.py`, `ossie.py`, `openmetadata.py`, `engine.py`, the connectors, `genbi/`,
`cloud*.py`, the `warble` dependency, `core/wren-core` outside the cube module,
`core/wren-core-wasm`, most test bodies, `docs/core/sdk`, and the per-agent
quickstart pages.
