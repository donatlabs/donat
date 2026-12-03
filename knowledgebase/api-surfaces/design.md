---
type: design
status: accepted
date: 2026-06-13
features:
  - "[[api-surfaces]]"
---

# REST & MCP API Surfaces — Design

## Goal & scope

Serve the engine's per-role data plane over two transports in addition to
GraphQL:

1. **REST** — Donat v2 **RESTified endpoints**: metadata (`rest_endpoints`)
   maps an HTTP method + URL template to a *saved* GraphQL operation stored
   in `query_collections`. This is the authentic v2 surface (not generic
   auto-CRUD), so exported v2 metadata that declares REST endpoints loads
   without conversion.
2. **MCP** — a Model Context Protocol server over **streamable HTTP** at
   `/mcp`, exposing a small set of **generic CRUD tools** (`query`,
   `insert`, `update`, `delete`) plus discovery (`list_tables`,
   `describe_table`), for LLM clients.

Both run inside the existing axum server process and share its state, pools,
auth, and the engine metadata/catalog.

## Key decision: translate to GraphQL, reuse the pipeline

Neither surface re-implements permissions, filtering, type checking, or SQL
generation. Each request is turned into a **GraphQL operation** and executed
through the existing `gql::execute_full(state, session, body, ...)`:

- **REST**: the endpoint's saved query is the operation; URL path params,
  query string, and JSON body supply the GraphQL **variables**.
- **MCP**: each tool call is rendered into an equivalent GraphQL query or
  mutation (e.g. `insert` → `insert_<table>(objects: ...) { returning {...} }`)
  and executed.

Consequence: one execution path, one set of error shapes, the M4
single-statement invariant, remote joins, allowlist, and per-role
permissions all apply automatically — and conformance parity with GraphQL is
structural, not re-tested behaviour. Rationale and the rejected
"build IR directly" alternative:
[[decisions/001-translate-to-graphql-over-direct-ir]].

## REST surface

**Metadata.** A top-level `rest_endpoints` list (v2 shape):

```yaml
- name: get_pet_by_id
  url: pet/:id                 # ':id' is a path variable
  methods: [GET]
  definition:
    query:
      collection_name: pet_queries
      query_name: PetById      # resolves to a CollectionQuery in query_collections
  comment: optional
```

**Routing.** Served under `/api/rest/<url>`. At boot we resolve each
endpoint's saved query text from `query_collections` and validate it parses;
a route table maps (method, url-template) → resolved operation. URL templates
support `:param` path segments.

**Variable binding.** GraphQL variables are filled by name with precedence
**path > query string > JSON body** (Donat v2 behaviour). A declared GraphQL
variable with no supplied value falls back to its default; a required
variable left unbound is an error.

**Response.** The GraphQL `data` object is returned directly as the JSON body
(not wrapped in `{ "data": ... }`). GraphQL errors map to the Donat v2 REST
status/shape. Method mismatch → 405; unknown endpoint → 404.

**Auth.** `resolve_session` exactly as GraphQL: role required.

## MCP surface

**Transport.** Streamable HTTP at `/mcp` (JSON-RPC 2.0 over POST, with the
optional SSE response stream), in-process, sharing the axum server and its
auth. Chosen over stdio because the engine is a server, not a desktop
sidecar — same process, same `X-Donat-Role`/JWT auth. See
[[decisions/002-mcp-generic-crud-tools-streamable-http]].

**Tools (generic, table-parameterized):**

| Tool | Maps to GraphQL |
|---|---|
| `list_tables` | metadata/catalog enumeration for the caller's role |
| `describe_table` | columns/relationships the role may see |
| `query` | `<table>(where, order_by, limit, offset) { columns }` |
| `insert` | `insert_<table>(objects) { returning }` |
| `update` | `update_<table>(where, _set) { returning }` |
| `delete` | `delete_<table>(where) { returning }` |

Generic over a `table` argument rather than one tool per table: far less
generated surface, and the role's permissions still gate every call (a table
the role can't touch simply errors through the normal permission path).

**Auth.** The MCP HTTP request carries the same headers; `resolve_session`
applies. No tool can bypass a role.

**What the agent knows.** A deployment with `mcp.yaml` may add a `context:`
section and a `knowledge/` directory of prose rules and worked examples beside
its metadata. The section publishes five engine-owned, read-only tools —
`get_instructions`, `recall_queries`, `get_context`, `describe_schema`,
`list_stored_queries` — that serve, per role and from what was loaded at boot,
the rules and worked examples that name the caller's role and a description of
the tables and columns the tools published to the caller reach. They run no
SQL and no model. That description is built from the table and column
comments in the metadata, each rendered as one line of visible text: a comment
is not refused at load for a line break or a hidden character, it is folded
and cleaned where it is served. See
[[decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]].

**What the agent remembers.** `context.store_query` in the same section names
the roles that get a sixth tool, `store_query`, and its only write: it records
a question with the published tool call that answered it. The call is proven
for the caller's role before anything is written, by the proof a worked
example passes at deploy time, and it has to be a call that only reads: a
stored pair is the answer to a question. The pair is kept in the engine's own
table, `donat.stored_query` — which no deployment may track — keyed by the
role, the person and the tenant the verified session names — no argument
names any of them, and the tenant is kept as the registry spells its key — in
one statement that updates the same question in place, keeps the call it
replaces once, and evicts whatever it finds beyond the caller's ceiling. For
a role that may store, `recall_queries` and `list_stored_queries` read the
caller's own pairs back with one statement, prove each again for the reader —
a pair whose tool was
unpublished or whose call the role can no longer make is left out, not
deleted — and rank them on one scale with the examples an analyst wrote, a
hand-written example first on a tie; every row says which it is in `source`,
and `agent` is a source no file may claim. A pair expires
`context.store_query.retention_days` (ninety unless declared) after it was
last stored; a drainable sweep, running only where a role may store,
removes what expired. The operator's side is deploy-time: `donat memory list`,
`forget` and `dump` — the last writes knowledge example files that do not
load until a person has replaced the source the dump gave them, and never
writes to a file a person wrote, so that a pair reaches anyone but its writer
only through a reviewed pull request — and `donat tenancy erase` and `export`
cover the table. See
[[decisions/016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]].

**What the agent can count.** A deployment may declare *cubes* in
`cubes.yaml` — measures over one tracked table, grouped by dimensions and by
time dimensions at a grain — and publish them with a `metrics:` section of
`mcp.yaml`, which names the roles that get `list_cubes`, `describe_cube` and
`query_cube`. A measure is typed (one of six aggregate functions over a
column, an optional filter, or a ratio of two measures) and never SQL. Every
role a cube lists must be allowed to aggregate the table and to select every
column the cube reaches, and says whether a number counts the caller's own
rows or everybody's; the load and the boot check both. `query_cube` is the one
MCP tool that does not execute a GraphQL document: it is planned into the IR
as a `Metric` root and rendered as one Postgres statement, under the same
`permission_predicate` — role filter, tenant, grants — every other read
passes. See
[[decisions/017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]].
`list_cubes` and `describe_cube` read no row and answer in the context tools'
envelope; `query_cube` returns its rows in `structuredContent` only, takes no
`sql_only`, and refuses every call while the query allowlist is on. Where the
deployment also has `context:`, a role's cubes are described after its tables
by `describe_schema` and `get_context`, and a worked example may name
`query_cube` — as may a pair `store_query` keeps, for a role `metrics:` admits,
proven against that role's cubes when it is stored and on every read.

**What waits for a person.** `approval: {by, when}` on a published tool holds
the calls its `when` rule (a `bool!` rule of `rules.yaml` over the call's typed
arguments; every call when left out) is true for: the call is not made, the
engine keeps it in `donat.approval_request` with the verified session that
asked, and answers with a request id. The block publishes `list_my_calls` to
the roles the tool is published to and `list_pending_calls`, `approve_call` and
`reject_call` to the roles `by` admits. An approved call is re-proven and made
once, as the person who asked, in the transaction that marks it decided; the
person who asked never decides it. `preview:` publishes `preview_call`, which
runs a write as the caller and rolls it back. See
[[decisions/019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]].

**Tool names.** The engine accepts any unique tool name, a dot included. The
examples and the skills use only letters, digits and underscores, at most 64
characters (`catalogue_search`), because at least one widely used client
refuses a dotted name and another filters the tool out.

## Conformance

TDD-first, same harness. Two extensions to `crates/conformance`:

1. **REST**: fixtures gain an HTTP `method` and a templated `url` plus
   optional query/body; the harness issues the real method and compares the
   (unwrapped) JSON body + status. New fixtures under `fixtures/rest/`, driver
   `tests/rest_endpoints.rs`.
2. **MCP**: fixtures express a JSON-RPC call to `/mcp` (`tools/list`,
   `tools/call`) and compare the JSON-RPC result. New fixtures under
   `fixtures/mcp/`, driver `tests/mcp_tools.rs`. The context tools have their
   own suite, `tests/it/mcp_context.rs` with fixtures under
   `fixtures/mcp/context/`; the harness drops `result.content` before it
   compares, so what a context tool puts there is asserted in Rust.

Each engine-behaviour change still starts from a failing conformance case;
the full conformance crate must stay green after rebuilding the `donat`
binary.

## Examples

The `examples/petshop` project gains `query_collections.yaml` +
`rest_endpoints.yaml` (e.g. `GET pet/:id`, `GET pets`, `POST pet`) and README
notes showing REST calls and how to point an MCP client at `/mcp`.

`examples/petshop-mcp` is the MCP surface alone, and the proof of the context
tools: a `context:` section, four rules and four worked examples under
`metadata/knowledge/`, and `knowledge/knowledge_test.yaml`, which calls the
five tools as each role and pins the answers — a customer is told no staff
rule, and the public role, which the context is not published to, cannot call
one. It is also the proof of what an agent remembers: `context.store_query`
gives `staff` the write tool, and `mcp_test.yaml`, beside `mcp.yaml`, stores a
pair and shows who is not handed it back — another member of staff, a
customer — and that a call the role's tool refuses, and a role the block does
not name, store nothing. And it is the proof of a call that waits: selling a
pet at 400 dollars or more (`mark_pet_sold`, a command, the only way
`pet.status` becomes sold) waits for a manager, and `mcp_test.yaml` previews a
sale, has one approved, rejected and failed, and refuses the person who asked
approving it. `donat test` runs them, and so does the conformance crate
(`tests/system/petshop_mcp_yaml.rs`).

## Risks

- **R1 — variable binding fidelity.** Path/query/body precedence and
  type coercion (query strings are stringly-typed) must match v2. Covered by
  conformance fixtures mined from v2 behaviour.
- **R2 — MCP spec churn.** Pin a protocol version; prefer a maintained Rust
  MCP SDK (`rmcp`) over hand-rolling, but keep the tool layer SDK-agnostic.
- **R3 — server coupling (multi-backend R5).** Both surfaces touch
  `crates/server`; keep them on this branch and merge independently of the
  multi-backend execution-dispatch work.
