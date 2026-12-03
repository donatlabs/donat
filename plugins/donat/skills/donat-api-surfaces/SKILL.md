---
name: donat-api-surfaces
description: Use when exposing a donat application over REST without writing controllers, publishing permission-scoped MCP tools for an agent, telling that agent the business's rules and worked examples (context and knowledge files), making an agent's call wait for a person's approval or letting it preview a change, keeping a journal of who called what and counting calls per person, team and tool, showing the owners which questions the assistant could not answer, or deciding which surfaces to mount.
---

# GraphQL, REST and MCP

The three surfaces are not parallel stacks. REST and MCP translate into the
same pipeline as GraphQL, so filters, error contracts and permissions cannot
drift by transport. A mounted route still needs an explicit role and a matching
permission — publishing something does not grant it.

All request-facing surfaces are on by default. Restrict at deploy time with
`DONAT_GRAPHQL_ENABLED_APIS=graphql`.

## GraphQL: nothing to declare

Tracking a table with a permission is what creates its GraphQL roots. Queries,
mutations, subscriptions, Relay connections, aggregates, relationships,
computed fields, JSONB and PostGIS all follow from the declaration. See
`donat-tables-and-permissions`.

Roles are asserted per request:

```bash
curl -s localhost:8080/v1/graphql \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $TOKEN" \
  -H 'x-donat-role: customer' \
  -H 'x-donat-user-id: customer-1' \
  -d '{"query":"{ orders { id order_status total_minor } }"}'
```

In production the role comes from a verified token, never from a header:
`x-donat-role` only picks between roles the token already grants.

**A refusal is an HTTP 200 with `errors` in the body**, on GraphQL and on
REST endpoints alike — a missing permission, a failed check, an invalid
token (`extensions.code: invalid-jwt`, `access-denied`, `validation-failed`).
That is the GraphQL convention and the Donat v2 contract, so a client and a
`*_test.yaml` read `errors`, not the status. Only the transport says
otherwise (a malformed body, a refused MCP request).

## Saved operations: `query_collections.yaml`

REST and MCP both publish **saved** GraphQL operations, so the shape a client
sees is reviewed rather than composed at request time.

```yaml
- name: petshop
  definition:
    queries:
      - name: Products
        query: |
          query Products {
            product(where: {status: {_eq: "published"}}, order_by: {slug: asc}) {
              slug
              title
              variants(order_by: {sku: asc}) {
                sku
                price_minor
                currency
                stock { available_quantity }
              }
            }
          }
      - name: ProductBySlug
        query: |
          query ProductBySlug($slug: String!) {
            product(where: {slug: {_eq: $slug}}) { slug title description }
          }
```

Name operations after the resource and the lookup — `Products`,
`ProductBySlug`, `Cart`, `UpsertCartLine`. The name is the API's vocabulary.

## REST: `rest_endpoints.yaml`

An endpoint binds a URL and methods to a saved operation. Path parameters,
query string and body become the operation's variables.

```yaml
- name: get_product_by_slug
  url: products/:slug
  methods: [GET]
  definition:
    query:
      collection_name: petshop
      query_name: ProductBySlug
  comment: Read one published product by slug.

- name: put_cart_lines
  url: cart/lines
  methods: [PUT]
  definition:
    query:
      collection_name: petshop
      query_name: UpsertCartLine
  comment: Reuse the permission-aware GraphQL cart-line upsert.
```

`:slug` in the URL supplies `$slug`. A mutation endpoint reuses the same
permission-aware operation the GraphQL client would call — there is no second
authorization path to keep in sync, which is the whole point.

Served under `/api/rest/<url>`.

## MCP: `mcp.yaml`

A tracked table or a saved operation is **not agent-visible unless it is listed
here**. Publication is an explicit act, separate from the permission.

```yaml
tools:
  - name: catalogue_search
    title: Search the catalogue
    description: List currently visible pets in catalogue order.
    source:
      saved_query:
        collection: agent
        query: AvailablePets
    permissions: [anonymous, customer, staff]
    arguments:
      limit: Maximum number of catalogue items to return.

table_tools:
  - table: { schema: public, name: pet }
    description: Staff inventory operations.
    operations:
      - operation: query
        name: inventory_lookup
        description: Search the inventory with a filter and order.
        permissions: [staff]
      - operation: insert
        name: inventory_create
        description: Create an inventory item.
        permissions: [staff]
      - operation: update
        name: inventory_update
        description: Update matching inventory items.
        permissions: [staff]
```

- `tools` publish a saved operation as a narrow, named tool. Prefer these:
  a fixed query with a documented argument is a far smaller surface than
  generic CRUD.
- `table_tools` publish generic query/insert/update over a table. Every
  operation is still bound by the role's permissions — an agent running as
  `staff` sees exactly what a `staff` request sees.
- **What a table tool is called with** — the shapes, so a `*_test.yaml`
  step, a knowledge example or an analyst's question can name a write
  without a command of its own. Columns are the role's permitted columns;
  `where` is the GraphQL boolean expression (`{status: {_eq: available}}`,
  `_and` / `_or` / `_not`, `_in`, `_gt`, `_is_null` …):

  | Operation | Arguments | Returns |
  |---|---|---|
  | `query` | `where`, `columns` (list), `order_by` (`{name: asc}` or a list of them), `limit` (default and ceiling the engine's), `offset` — all optional | the rows |
  | `insert` | `objects` — a list of `{column: value}`, required; `returning` — columns, optional | `{affected_rows}`, plus `returning: [...]` when asked |
  | `update` | `where` and `set: {column: value}`, both required; `returning` | `{affected_rows}`, plus `returning` |
  | `delete` | `where`, required; `returning` | `{affected_rows}`, plus `returning` |

  ```yaml
  # inventory_create
  { objects: [{ name: Rex, status: available }], returning: [id] }
  # inventory_update
  { where: { id: { _eq: 1 } }, set: { status: sold }, returning: [id, status] }
  ```

  A write never returns rows unless `returning` names columns: what the
  database holds is untrusted text to an agent. A key the role may not set,
  or a `where` on a column it may not read, is refused, not ignored. An
  `update` or `delete` with an empty `where` is refused — a write to every
  row is a command's job, with a guard.
- `permissions:` on a tool lists which roles may see and call it. A tool with a
  role the table does not grant is a tool that always fails; `donat validate`
  is the place to catch it.
- `description` is what the agent reads when it picks a tool. Write it for a
  model that has never read your schema: what it returns, in what order, and
  what the arguments mean. What does not fit there — what a status means,
  which tool answers which question — goes in `knowledge/`, below.
- A tool `name` is letters, digits and underscores only, at most 64
  characters: `catalogue_search`, never `catalogue.search`. The engine accepts
  a dot and so does MCP, but one major client's API refuses such a name and
  another silently drops the tool.

Served at `/mcp` (streamable HTTP).

### A role served through MCP only: `mcp_only_roles`

An approval supervises a published tool, not a permission: a role that can
make the same write through GraphQL or a RESTified endpoint has a way round
it, and `donat validate` warns so. When the role is an agent's and nothing
but its tools should reach the business, say so in `mcp.yaml`:

```yaml
mcp_only_roles: [agent]
```

GraphQL, relay, subscriptions and RESTified endpoints then refuse a session
for `agent` — or for a role that inherits it — with `access-denied`, and a
REST endpoint may not `authenticate.run_as` it; its
published tools, and an approved call that runs as the person who asked,
work as before, and the warning goes. One engine serves both: no second
deployment with its own signing key.

### Who an MCP client is

An MCP call runs as a session, like every other call. Where the engine signs
people in itself, an MCP client obtains that session **on its own**: `/mcp`
answers an unauthenticated call with `401`, the client discovers the engine as
its authorization server, and a person approves it on a consent screen. The
session it gets is the person's — one role, the same permissions — so what an
agent may do is decided where everything else is: by the role's permissions and
by which tools `mcp.yaml` publishes to that role. There are no scopes to
declare. See `donat-authentication`, "An agent signing in".

To give an agent less than a person has, do not look for a setting: declare a
role that is granted less, and sign the agent in as an account that holds it.

### What the agent knows: `context:` and `knowledge/`

`tools/list` gives an agent names and input schemas. It does not tell it that
`pending` means reserved, that a price is in dollars, or which tool answers
"what have we sold?". That is declared too, in files beside the metadata:

```
metadata/
  mcp.yaml                    # gains a `context:` section
  mcp_test.yaml               # the test beside it, once a role's agent may store
  knowledge/
    rules/<id>.md             # one thing the agent should know
    examples/<id>.md          # one question, and the tool call that answers it
    knowledge_test.yaml       # the tests beside them
```

`context:` in `mcp.yaml` is the act of publication. `knowledge/` without it
does not load.

```yaml
context:
  permissions: [customer, staff]   # who gets the context tools; same meaning as on a tool
  instructions: >-                 # optional and public, at most 1,500 bytes (1,400 beside metrics:)
    A pet shop. Prices are US dollars with two decimals.
```

With the section, the roles in `permissions` are listed five read-only tools
the engine owns. You declare none of them, and may not name a tool of your own
after one (nor `store_query`, the sixth, below):

| Tool | What the agent gets |
|---|---|
| `get_instructions` | every rule its role may read, as one Markdown text |
| `recall_queries` | the worked examples most like a `question`, best first — each with its `source` |
| `list_stored_queries` | every worked example its role may read, optionally of one `source` |
| `describe_schema` | the tables and columns its published tools reach, as plain text |
| `get_context` | that text whole while it is small, its best-matching parts when it is large |

**A rule** — "the assistant should know that …":

```markdown
---
description: A pet can be bought only while its status is available.
roles: [customer, staff]
applies_to:
  tools: [catalogue_search]
  columns: [pet.status]
---
A pet's `status` is available (for sale), pending (reserved in a cart; do not
offer it) or sold (gone).
```

**An example** — "when someone asks X, the assistant should …":

```markdown
---
question: Which pets have we sold?
tool: inventory_lookup
arguments:
  columns: [id, name, price]
  where: { status: { _eq: sold } }
roles: [staff]
---
```

What holds for both:

- **The id is the file name**: lower-case letters, digits, `-` and `_`, then
  `.md`. There is no `id:` key. Any other file under `knowledge/` — a stray
  note, a subdirectory — refuses the whole deployment.
- **Every file names its roles.** `roles:` is required and may not be empty,
  and each role must be in `context.permissions`. A role the file does not
  name is not told a shortened version: the rule or example is simply not in
  its answers.
- **An example is a tool call, not SQL and not GraphQL.** `tool` is one of your
  published tools and `arguments` is what you would send it. `donat validate`
  and the boot build that call for every role the file names, and refuse the
  deployment if the tool would refuse it — a filter on a column the role
  cannot select, an argument the saved query does not declare. The one
  engine-owned tool an example may name is `query_cube` (below): the example
  then points at a declared number instead of restating how to compute it,
  and it is held to the cube the same way.
- **Name only the roles the file is true for.** The same tool returns different
  rows to different roles. "Which pets are for sale?" → `catalogue_search` is
  right for `customer`, who is shown only available pets, and wrong for
  `staff`, for whom the same call returns every pet. That is two examples, or
  one that names one role.
- **`applies_to` is checked; prose is not.** Every tool, table and
  `<table>.<column>` a rule lists must be reachable by every role it names
  through the tools published to that role, or the deployment is refused. What
  the body says is yours to keep honest: do not describe a column the role's
  tools never return.
- **A rule has no `tags`; an example may.** A rule is returned whole, so a tag
  on one would be read by nothing, and the file is refused. An example's
  `tags:` come back with it.
- **What you write under an example's front matter is served.** The agent is
  given an example's question, tool, arguments and tags, and the text under
  the front matter as `notes`, to every role the file names. Put a caveat
  about that one call there. What an agent should know whether or not it
  finds this example goes in a rule.
- **No invisible characters.** A zero-width space or joiner, a soft hyphen, a
  byte-order mark anywhere but the first character of the file, or a
  direction override refuses the file, naming the line and the code point:
  text an agent would read and you could not see. Retype the line.
- **Recall matches words, not meanings.** Write `question` in the words someone
  would type; a question that shares no word with it, its tool name or its
  arguments does not find it.
- **`context.instructions` is public.** It is added to the answer to
  `initialize`, which is given before anyone is authenticated. One sentence
  about the business, nothing a role should be needed for.

`describe_schema` and `get_context` print what you wrote in the table files:
`configuration.comment` for the table and `column_config.<column>.comment` for
each column, and only for the tables and columns the caller's published tools
reach. Each comment lands in the middle of a line — `- price (numeric) — <your
comment> NOT NULL` — so write a phrase with no final full stop:

```yaml
configuration:
  comment: A pet the shop sells, one row per animal
  column_config:
    status:
      comment: available (for sale), pending (reserved in a cart) or sold
```

**The test is `knowledge/knowledge_test.yaml`**, and the case that matters is
the role a file does not name, asking and not being told:

```yaml
tests:
  - name: a customer is told the shop's rules and not the staff's
    steps:
      - url: /mcp
        headers: { X-Donat-Role: customer }
        body:
          jsonrpc: "2.0"
          id: 1
          method: tools/call
          params: { name: get_instructions, arguments: {} }
        response:                       # compared exactly, so an extra rule fails it
          jsonrpc: "2.0"
          id: 1
          result:
            isError: false
            structuredContent:
              instructions: |-
                ## rules/pet-status.md

                A pet can be bought only while its status is available.

                A pet's `status` is available (for sale), pending (reserved in a cart; do not
                offer it) or sold (gone).
      - url: /mcp
        headers: { X-Donat-Role: anonymous }     # not in context.permissions
        body:
          jsonrpc: "2.0"
          id: 2
          method: tools/call
          params: { name: get_instructions, arguments: {} }
        response: { jsonrpc: "2.0", id: 2, result: { isError: true } }
```

A successful answer is pinned whole — each rule is rendered as
`## rules/<id>.md`, its description, then its body, in file-name order. A
refusal is asserted as `isError: true` and nothing more: the runner does not
compare a tool's `content`, nor the details of an error.

### How to do a piece of work: `knowledge/skills/`

A rule says what is true; a **skill** says how to do a job with the tools, step
by step — "selling a pet", "processing a return". It is an Agent Skill: one
directory per skill under `knowledge/skills/`, holding `SKILL.md` and the text
files it links to. When someone says "the assistant should know how we sell a
pet", this is the declaration.

```markdown
<!-- knowledge/skills/sell-a-pet/SKILL.md -->
---
name: sell-a-pet                 # equals the directory name: a-z, 0-9, single hyphens
description: Sell a pet to a customer, from finding it to marking it sold. Use when a customer wants to buy a pet.
metadata:
  donat-roles: staff             # who is served it, space-separated; at least one
  donat-tools: catalogue_search mark_pet_sold list_my_calls
---
# Selling a pet

1. Find the pet with `catalogue_search`; confirm its name and listed price.
2. Mark it sold with `mark_pet_sold`. See [what a sale needs](references/what-a-sale-needs.md).
3. A sale at 400 dollars or more waits for a manager: check later with `list_my_calls`.
```

- **Front matter is pure Agent Skills:** `name`, `description`, `license`,
  `compatibility`, `metadata` and nothing else. Roles and tools go in
  `metadata` (`donat-roles`, `donat-tools`), never as new top-level keys.
  `allowed-tools` is refused: a client must ignore it for a skill it got over
  MCP.
- **Every tool the skill names must be published to every role it names.**
  That covers `donat-tools`, and any tool name the Markdown puts in
  backticks. A tool not published to one of the roles stops the load,
  naming the file and line. A backticked word that is no tool, such as a
  column, is fine.
- **Supporting files are text only:** `.md`, `.txt`, `.csv`, `.json`,
  `.yaml`, at most three directories deep. A script or a binary is refused.
  The skill is served, never run.
- **`context:` must be published.** Each role is served its skills through
  `list_skills` and `read_skill_file`, which are listed only to a role served
  at least one skill. A 2026-07-28 client also gets them through MCP's Skills
  extension.

**The test** sits in `knowledge/knowledge_test.yaml`: a role the skill does
not name reads its `SKILL.md` and is refused. `scripts/check_app_tests.py`
fails CI without it.

```yaml
  - name: a customer cannot read the sell-a-pet skill
    steps:
      - url: /mcp
        headers: { X-Donat-Role: customer }
        body:
          jsonrpc: "2.0"
          id: 1
          method: tools/call
          params: { name: read_skill_file, arguments: { uri: skill://sell-a-pet/SKILL.md } }
        response: { jsonrpc: "2.0", id: 1, result: { isError: true } }
```

### What the agent remembers: `context.store_query`

"The staff assistant should remember what worked" is one block in the same
section — not a table, a role and a tool of your own:

```yaml
context:
  permissions: [customer, staff]
  store_query:
    permissions: [staff]     # each must also be in context.permissions
    retention_days: 90       # 90 when left out; 1 to 3650
```

The roles it names are listed a sixth engine tool, `store_query`, the only one
that writes. Once a call has answered a question, the agent stores the
question, in the user's words, with the published tool and the arguments it
used; `recall_queries` and `list_stored_queries` hand the pair back to the
same person next time, with `source: "agent"`. An example you wrote keeps its
own `source` (`user` when its file names none) and comes first when the two
score alike.

The same roles are also listed `remember_fact` and `recall_facts`: a fact the
user told the agent or confirmed — what it is about (`customer 42`), its topic
(`payment`), one sentence (`pays by bank transfer`). A newer fact on the same
topic about the same thing replaces the older one, which is kept closed as
history, and `recall_facts` returns what is true now. Facts follow every rule
below for pairs — the person's own, kept as long, removed by `donat memory
forget --subject` and with the tenant — and need nothing declared beyond the
block. "Remember that this customer pays by transfer" is this, never a notes
column or a table of your own.

What the block means, none of which you declare:

- **A pair belongs to the person who stored it.** It is kept for the role, the
  person and — with `tenancy.yaml` — the tenant, all three read from the
  verified session. No argument names any of them, and no other person, role
  or tenant is shown the pair. The person is the session variable
  `X-Donat-User-Id`; a deployment whose tokens name people in another variable
  says so with `subject:` in the block. It has to be a variable that names a
  person: `X-Donat-Role` and the variable `tenancy.yaml` declares are refused
  at load, because either would give a whole role or a whole tenant one
  memory. A request that names nobody — no value, an empty one, or a token
  whose subject is `null` — stores nothing.
- **Only a call the role could make now.** A tool not published to the role,
  or arguments it would refuse from that role, is refused and nothing is
  written. The check runs again on every read: unpublish a tool or narrow a
  permission, and the pairs that needed it leave every answer at once.
- **Only a call that reads.** What is stored is the answer to a question, so
  the tool must be a table tool's `query` operation or a saved query that is
  a `query` — the tools listed with `readOnlyHint: true` — or `query_cube`,
  for a role `metrics:` admits too, held to the role's cubes the way a worked
  example that names it is. `list_cubes` and `describe_cube` are refused, as
  the context tools are. An insert, update or
  delete tool, a saved mutation and an action are refused in the words an
  unpublished tool is, even though the role holds them: recalled later, such a
  pair would be offered as the way to answer. An example *you* write may name
  a tool that writes; an agent's may not. Do not look for a key that allows
  it.
- **It expires** `retention_days` after it was last stored — ninety when the
  block leaves it out, at most 3650 (ten years). "Keep what the agent learns
  for two years" is `retention_days: 730` in `context.store_query`; the tool
  descriptions tell the agent the number. Lowering it shortens what is
  already kept, from the sweep's next pass (at boot, then hourly); raising it
  lengthens only what is stored from then on. There is no "never": a person's
  memory that outlives them is what `donat memory dump` turns into reviewed
  knowledge instead. The other ceilings (200 pairs per person) are the
  engine's.
- **The engine's own migrations must be applied.** The pairs are kept in
  `donat.stored_query`, which they create; without it the deployment does not
  start and `donat validate` names the command.

What it may not become:

- **Never a tracked table.** `donat.stored_query` is the engine's. Tracking it
  — to show the pairs in a screen, to let a role insert one — is refused at
  load: a permission on it would be a second way in that proves nothing.
- **Never the unauthenticated role.** A pair belongs to a person; the engine
  refuses to start when `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` is a role in the
  block. A shared or kiosk login is the same mistake the engine cannot see:
  everyone behind one subject shares one memory.
- **Nothing is shared at run time.** There is no key that shows one person's
  pair to a role or a tenant, and do not build one — no table of "shared
  queries", no tool that copies a pair. A pair becomes everybody's the way any
  example does: `donat memory dump --source <name> --out <dir>` writes each as
  an example file (`source: stored query`, the role and nothing about the
  person); a person reads them, keeps what is right, narrows `roles:`,
  **replaces `source: stored query` with a source of their own**, commits, and
  the deploy proves them. **Promotion is a pull request.**
- **A dumped file does not load until it is reviewed.** `source: stored query`
  is the dump's marker and the loader refuses it — `validate`, the engine and
  every `donat` command on that directory. Changing that line is the review;
  never change it for the person without them reading the question and the
  call, and never script it. A dump does not rewrite a file a person wrote or
  reviewed: a pair that asks the same question is written beside it
  (`<name>-2.md`) and the command names the file it left alone.
- **A file may not pose as memory.** `source: agent` in a knowledge example is
  refused: that label is the engine's, for what an agent stored.

**The test is `mcp_test.yaml`, beside `mcp.yaml`.** Store as one person, then
ask as another — and store one accepted call in every refusal case, so that a
refusal is about what was asked and not about a tool that is not there:

```yaml
tests:
  - name: another person in the same role is not shown what was stored
    steps:
      - url: /mcp
        headers: { X-Donat-Role: staff, X-Donat-User-Id: alice }
        body:
          jsonrpc: "2.0"
          id: 1
          method: tools/call
          params:
            name: store_query
            arguments:
              nl_query: Which pets have we sold?
              tool: inventory_lookup
              arguments: { where: { status: { _eq: sold } } }
        response:
          jsonrpc: "2.0"
          id: 1
          result:
            isError: false
            structuredContent:       # derived from role, person and question: stable
              path: stored_queries/<the id the first run prints>
      - url: /mcp
        headers: { X-Donat-Role: staff, X-Donat-User-Id: bob }
        body:
          jsonrpc: "2.0"
          id: 2
          method: tools/call
          params: { name: list_stored_queries, arguments: { source: agent } }
        response:
          jsonrpc: "2.0"
          id: 2
          result: { isError: false, structuredContent: { queries: [] } }
```

Write four cases: the writer recalls its pair, labelled `agent`; another
person does not; a call the role's tool refuses — and a call to a tool the
role holds that writes — is not stored (assert the table with a `sql:` step on
`donat.stored_query`); a role the block does not name cannot call
`store_query`.

### What the agent could not answer: `context.unanswered`

"Show the manager which questions the assistant could not answer, so we can
add what is missing" is one more block under `context:` — never a feedback
table, a `questions` tool of your own, or a scan of the journal:

```yaml
context:
  permissions: [customer, staff]
  unanswered:
    roles: [staff]          # whose agents report; exact role names
    readers: [manager]      # who reads every report of their tenant; exact role names
    retention_days: 90      # 90 when left out; 1 to 3650
```

The roles in `roles` are listed `report_unanswered`; its description tells the
agent to call it once, just before it tells the person it cannot answer, with
`question` (the person's words, one line, at most 500 characters), `reason`
(`no_knowledge`, `no_data`, `not_permitted` or `unclear`) and optionally
`tried` (names of tools it called — only published or engine tools; anything
else is refused). The engine keeps it in `donat.unanswered_question` for the
role, person (`subject`, `X-Donat-User-Id` by default) and tenant of the
session, and journals the call. The `readers` are listed `list_unanswered`
(newest first; `reason`, `from`, `to`; `after`/`next`) and `unanswered_totals`
(`by` up to two of `reason`, `day`, `person`, `role`), always within their own
tenant; the panel draws them on the Unanswered screen. `tried` may name the
deployment's tools, table tools, `upstreams:` tools and the engine's own. A reporter does not
read, a reader does not report, and a role named in neither list gets
neither — the tool is "unknown" to it. Never name the role unauthenticated
requests run as: the engine refuses to start. With `unbounded_permissions:
declared`, add `unbounded: operator` to the block. `donat memory forget
--subject` and a tenant's erasure remove the questions with the person; once
the block is removed, `donat memory forget --expired [--unanswered-days N]`
removes what no sweep removes any more.

**The test is in `mcp_test.yaml`** (`scripts/check_app_tests.py` refuses the
block without a case that calls `list_unanswered`): a member of staff reports
and the row is asserted with a `sql:` step on `donat.unanswered_question`; a
reader lists it (capture `id` and `asked_at`) and counts it with
`unanswered_totals`; a reporter calling `list_unanswered` and a role named in
neither list calling `report_unanswered` are refused, and nothing was kept.

### Numbers an agent can ask for: `cubes.yaml` and `metrics:`

"Revenue by month, per order status, for staff; a customer sees their own" is
not a tool that returns rows for a model to add up, not a saved aggregate
query per question, and not a knowledge rule explaining the arithmetic. It is
a **cube**: measures over one table, grouped by dimensions and by a time
dimension at a grain. You declare it; the engine computes it.

```
metadata/
  mcp.yaml              # gains a `metrics:` section
  cubes.yaml            # a list: - "!include cubes/order_lines.yaml"
  cubes/order_lines.yaml
  cubes_test.yaml       # the tests beside them
```

```yaml
# cubes/order_lines.yaml
name: order_lines
description: Order lines sold, and what they earned.
table: { schema: public, name: order_item }
measures:
  - name: revenue
    description: What the lines earned, in US dollars.
    aggregate: sum                 # count | count_distinct | sum | avg | min | max
    column: line_total
  - name: line_count
    aggregate: count               # count needs no column
  - name: big_lines
    aggregate: count
    filter: { quantity: { _gt: 1 } }   # this table's own columns only
  - name: average_line
    ratio: { numerator: revenue, denominator: line_count }
dimensions:
  - name: status
    column: order.status           # through an object relationship, up to three
time_dimensions:
  - name: ordered_at
    column: order.created_at
    time_zone: UTC                 # required on a timestamptz column
permissions:
  - role: staff
    rows: shared                   # every staff member gets the same numbers
  - role: customer
    rows: own                      # each customer gets numbers over their own rows
```

```yaml
# mcp.yaml
metrics:
  permissions: [staff, customer]   # who gets the three tools; a cube lists only these
```

With the section, those roles are listed three more read-only tools the engine
owns. You declare none of them and may not name a tool after one:

| Tool | What the agent gets |
|---|---|
| `list_cubes` | the cubes its role may query, with their members' names |
| `describe_cube` | one cube whole: each member's type and declaration, and `rows` for its role |
| `query_cube` | the numbers: `{columns, rows, row_count, truncated}` |

What holds for a cube:

- **There is no SQL in it, and no arithmetic.** A measure is one of the six
  aggregates over a column, optionally with a `filter` that compares the
  table's own columns with constants (`{status: {_eq: cancelled}}`, never
  `_ceq` and its siblings, a relationship or a session variable), or one
  `ratio` of two such measures. A quantity made of several columns — revenue is quantity
  times unit price — is a `GENERATED ALWAYS AS (…) STORED` column in a
  migration, and the measure sums it. See `donat-schema-and-migrations`.
- **A cube grants nothing.** Each role it lists needs `allow_aggregations:
  true` in its select permission on the cube's table, and must be able to
  select every column the cube reaches — measure columns, filter columns,
  dimensions, and the table at every relationship hop. There is no
  "aggregate-only" access to a column a role cannot read, because a count
  grouped by it, or a sum over one row, hands the value back. A cube that
  would need one stops the deployment; `donat validate` names the member, the
  role and the column.
- **`rows:` says whose rows a role's number counts, and the engine checks
  it.** `own` when the role's select filter on the cube's table bounds rows to
  the caller, `shared` when every caller holding the role gets the same
  number. Where the filter's shape proves it — the caller on every arm, or no
  session variable at all — the wrong word refuses the load, naming the right
  one. A filter between the two (`_or` with a public arm, `_not`, an
  `_exists` gate, an inherited role whose parents differ) takes the word you
  write, so write the true one: does a second caller get a different number?
  A role served through in-tenant grants (`iam.yaml`) is always `own`. The
  row filter itself is never repeated in the cube: it is applied before
  anything is added up, as is the tenant where `tenancy.yaml` exists.
- **A cube lists roles by exact name.** An inherited role that should query it
  is listed itself.
- **A day is counted in a declared zone.** A time dimension over `timestamptz`
  needs `time_zone:` (an IANA name); over `date` or `timestamp` it must not
  have one. Ask which zone the business closes its day in — do not default it.
- **A dimension through a relationship must be an object relationship.** An
  array relationship would multiply rows and inflate every sum; it is refused.
- **Names are letters, digits and `_`**, at most 64, and a member name has no
  `__`: a time bucket comes back under the key `<name>__<grain>`
  (`ordered_at__month`), and its value is the bucket's start as a timestamp
  (`2026-11-01T00:00:00`), not a month name — a test matches it as written.

What the agent sends `query_cube` is names and short strings, never a query:
`cube`, `measures`, `dimensions`, `time_dimension` as
`name:granularity[:start,end]` (year, quarter, month, week, day, hour,
minute; the range includes its start and excludes its end), `filters` as
`dim:op[:value]`, `order_by` as `member:direction`, `limit` (1,000 by
default, 10,000 at most), `offset`. A filter may name only a declared
dimension or time dimension. While the query allowlist is on, `query_cube`
refuses every call.

Where the deployment also has `context:`, `describe_schema` and `get_context`
describe each role's cubes after its tables, a worked example — or a pair
`store_query` keeps — may name `query_cube`, and so may a rule's
`applies_to.tools` (a rule about how numbers are counted).

**The test is `cubes_test.yaml`**, beside `cubes.yaml`, and the cases that
matter are the two refusals: the same request giving a narrower role its own
rows only, and a role outside `metrics.permissions` getting nothing.

```yaml
tests:
  - name: a customer sees their own
    steps:
      - url: /mcp
        headers: { X-Donat-Role: customer, X-Donat-User-Id: "1" }
        body:
          jsonrpc: "2.0"
          id: 1
          method: tools/call
          params:
            name: query_cube
            arguments: { cube: order_lines, measures: [revenue], dimensions: [status] }
        response:                       # compared exactly: staff would get two rows
          jsonrpc: "2.0"
          id: 1
          result:
            isError: false
            structuredContent:
              columns: [status, revenue]
              rows:
                - { status: placed, revenue: 420.0 }
              row_count: 1
              truncated: false
  - name: the wrong role gets nothing
    steps:
      - url: /mcp
        headers: { X-Donat-Role: anonymous }     # not in metrics.permissions
        body:
          jsonrpc: "2.0"
          id: 1
          method: tools/call
          params:
            name: query_cube
            arguments: { cube: order_lines, measures: [revenue] }
        response: { jsonrpc: "2.0", id: 1, result: { isError: true } }
```

### What waits for a person: `approval:` and `preview:`

"A sale of 400 dollars or more needs a manager" and "the assistant may show
what a change would do before making it" are not a process, an approvals
table, a status column or a tool of your own. Each is one entry in `mcp.yaml`:

| The business says | You declare |
|---|---|
| "Staff's assistant may show what a change would do first." | `preview: { permissions: [staff] }` |
| "Every refund needs a manager." | `approval: { by: [manager] }` on the refund tool |
| "A refund over 5,000 needs a manager." | `approval: { by: [manager], when: { rule: refund_needs_a_manager, with: { amount: { arg: amount } } } }`, and the rule `amount > 5000.00` in `rules.yaml` |
| "A manager sees what waits for them and approves or rejects it." | nothing more |

The petshop's sale, whole (`examples/petshop-mcp`):

```yaml
# rules.yaml
rules:
  - name: sale_needs_a_manager
    description: the pet is sold at 400 dollars or more   # what the agent and the manager are told
    parameters: { price: decimal! }
    result: bool!
    expression: "price >= 400.00"

# mcp.yaml
tools:
  - name: mark_pet_sold
    source: { saved_query: { collection: agent, query: MarkPetSold } }   # runs the command
    permissions: [staff]
    approval:
      by: [manager]                   # who decides; never the role that asked
      when:                           # leave out: every call waits
        rule: sale_needs_a_manager    # a bool! rule of rules.yaml
        with:
          price: { arg: price }       # every parameter, bound to a variable of the saved query
preview:
  permissions: [staff]
```

A call the condition holds for is **not made**. The agent is answered with a
request id and the time it waits until (seven days), and is told to say so to
the user. The engine then lists, with no declaration of yours, `list_my_calls`
to the roles the tool is published to (what became of each request, and what
an approved call returned) and `list_pending_calls`, `approve_call` and
`reject_call` to the roles `by` admits. An approved call is made **once, as the
person who asked**, under their permissions, after the engine proves again
that the tool is still published to them and that the approver could make the
call themselves. The person who asked never decides their own call, even
holding the approver's role, and an approver of another tenant sees nothing.
`tools/list` adds one sentence to the tool's description saying which calls
wait.

When the person's MCP client can ask them a question (form elicitation,
revision 2026-07-28), the engine asks the person, through their client,
before anything waits. The question shows the call and who decides, and has room for
a reason. Declined, nothing is sent. Confirmed, the reason is shown to the
approver beside the call, as data — a client that answers for its user could
have written it. Older clients are answered as above. There is
nothing to declare: do not add a "confirm" argument or a reason column of your
own.

The same client is also asked for a **required argument its agent left out**
of a published saved query without `approval:` — a non-null variable with no
default — instead of the call failing. So declare the arguments a person
must choose as non-null variables with a one-line description under
`arguments:`: the description is the form's label.

Three rules decide whether the declaration supervises anything:

- **The condition is only as good as the argument.** `when` reads the call's
  arguments, never a row: "the price is 400 or more" is about the `price` the
  agent sent. If nothing binds that argument to the row, the agent sells Bella
  "at 1 dollar" and no manager hears of it. So publish a **command** whose
  guard holds the argument to the row — the petshop's `can_sell_pet` asserts
  that the stated price equals the listed one (`donat-commands`,
  `donat-rules`) — and supervise the command's saved mutation.
- **The supervised tool must be the only way to make that write.** Approval
  supervises one published tool; it is not a permission. If `inventory_update`
  can still set `pet.status`, the agent uses it and the approval is
  decoration. Take the column out of the role's ordinary update permission and
  grant it in `command_update_permissions`, which only the command can use
  (`donat-tables-and-permissions`). A column the command's guard compares
  with is part of the write too: if staff may re-price Bella to 399, sell her
  and re-price her back, the guard passes — keep that column out of reach as
  well (the petshop bounds staff's re-pricing below the threshold). Other
  tools published to the same roles, and GraphQL and REST if they are
  served, are routes round the approval: `donat validate` prints a
  `warning: $.mcp.approval: tool ... can make the same write without it
  through ...` line for each one it sees and still passes, so read its
  output, not only its exit code. An MCP-only deployment
  (`DONAT_GRAPHQL_ENABLED_APIS=mcp`) has no GraphQL or REST route.
- **The approver must be able to make the call.** An approval is planned under
  the approver's own session first, so the approver's role must be in the
  command's `permissions` and hold what its steps read and write
  (``approver role `manager` may not make this call`` from `donat validate`
  says which part is missing). The approver needs no business tool of its own.

What the engine refuses, so do not write it: `when` on a table tool (its
arguments are a filter and a set — publish a saved mutation), `approval:` on an
action (it calls outside the database and cannot be run exactly once — publish
the command that starts the work), on a tool that only reads, or with a `by`
that admits only the role that asks; the unauthenticated role as requester or
approver (the engine does not start); a misspelled key (`aproval:` stops the
load rather than publishing an unsupervised write); and a tracked
`donat.approval_request`. A rule that must hold **whoever acts** — from any
client, any tool, a person at a screen — is not `approval:`: it is a command
guard, or a process `wait` when it is a step of the business
(`donat-processes`).

**`preview_call` is for "show me first".** It runs a published write — a saved
mutation or command, a table insert, update or delete — exactly as the call
would, as the caller, and rolls it back: the answer is what the call would
return, how many rows it would change per table the caller may read, and
whether it would wait for approval. A call that would wait is not run: its
preview says who decides and has no result and no changes, because what the
call would return is what the approval is there to hold. What a preview cannot undo: a number drawn
from a sequence (the real call gets another id), a deployment's own
non-transactional code (`dblink`, an untrusted-language function), and the
moment between preview and call — the data may change. An action, a remote
schema and a file-upload request are refused.

What the engine refuses at the call, and says why: an argument with more
decimal places than the column it is written to keeps (`399.995` into a
`numeric(10,2)` under `price >= 400.00` would be judged under and stored as
`400.00`) — and at deploy time a `decimal` condition whose argument the engine
cannot follow to a numeric or integer column; arguments over 16,384 bytes or
holding a character a reader cannot see; a person's 101st waiting call. An
approval is refused, and the request left waiting, when the requester's
session from the engine's own login has ended since they asked (blocked,
another role, signed out everywhere), and when the database was only busy
(the approver is told to try again).

Requests are kept in `donat.approval_request`, which the engine's migrations
create, with the requester's **whole session** — every variable a token or an
authentication hook put in it, a credential an auth hook passes along
included — for up to 37 days; decided and expired ones are removed thirty
days after. An approver's in-tenant grants are not consulted: "could make the
call" is the approver's compiled role, and the call is held to the
requester's grants. The operator
reads them with `donat approvals list` and erases one person with
`donat approvals forget --subject <s> --confirm <s> [--tenant <t>]` — what
they asked is removed and their name is cleared from what they decided;
deploy-time commands, nothing over HTTP. With `tenancy.yaml`, they are kept per tenant and erased
and exported with it.

**The tests are in `mcp_test.yaml`**, beside `mcp.yaml`. The id and times are
the engine's to choose: an HTTP step captures them with `capture:` (a JSON
pointer), matches them in its own `response` as `${name}`, and later steps use
them. Write these cases, each from a fresh stand:

```yaml
tests:
  - name: the member of staff who asked cannot approve it, even as a manager
    steps:
      - url: /mcp
        headers: { X-Donat-Role: staff, X-Donat-User-Id: alice }
        body:
          jsonrpc: "2.0"
          id: 1
          method: tools/call
          params: { name: mark_pet_sold, arguments: { pet_id: 2, price: 420.00 } }
        capture:
          call_id: /result/structuredContent/approval/id
          expires_at: /result/structuredContent/approval/expires_at
        response:
          jsonrpc: "2.0"
          id: 1
          result:
            isError: false
            structuredContent:
              approval:
                id: ${call_id}
                status: pending
                by: [manager]
                condition: the pet is sold at 400 dollars or more
                expires_at: ${expires_at}
      - url: /mcp
        headers: { X-Donat-Role: manager, X-Donat-User-Id: alice }   # same person, the approver's role
        body:
          jsonrpc: "2.0"
          id: 2
          method: tools/call
          params: { name: approve_call, arguments: { id: "${call_id}" } }
        response: { jsonrpc: "2.0", id: 2, result: { isError: true } }
      - sql: select status from pet where id = 2
        expect: [{ status: available }]
```

- the call under the threshold is made at once; the one over it waits and
  writes nothing (a `sql:` step);
- another person in the approver's role is listed it by `list_pending_calls`,
  approves it, the write is made, and the requester's `list_my_calls` shows
  `executed` with the result;
- the person who asked cannot approve it, even holding the approver's role
  (`scripts/check_app_tests.py` refuses an `approval:` with no test that calls
  `approve_call`);
- a second approval is refused; a rejection is not made and its reason reaches
  the requester;
- an argument that does not match the row ("at 1 dollar") is refused, not
  waved through;
- the other tool that used to make the write now cannot, and neither can an
  edit of a column the guard compares with (re-price, then sell);
- with `tenancy.yaml`: an approver of another tenant is listed nothing and
  cannot approve.

### Who called what: `journal:`

"Show me who called what, when, and whether it worked", "how many calls per
person, per team, per tool" — the first thing a platform team asks. It is one
block of `mcp.yaml`, and nothing else to declare:

| The analyst says | You write |
|---|---|
| "Keep a record of every call." | `journal: {}` |
| "Each member of staff can see their own calls." | `- { role: staff, rows: own }` under `journal.permissions` |
| "A manager sees everybody's calls, and the totals." | `- { role: manager, rows: shared }` |
| "Count per team." (the team is a claim of the token) | `record: [X-Donat-Team-Id]` |
| "Keep three months." | `retention_days: 90` (30 when left out) |

```yaml
# mcp.yaml
journal:
  permissions:
    - { role: staff, rows: own }        # reads back their own calls
    - { role: manager, rows: shared }   # reads every call of the tenant
  record: [X-Donat-Team-Id]
  retention_days: 90
```

- **Every call is journalled once the block exists** — every MCP tool call,
  GraphQL operation and REST call, under the role, the person
  (`journal.subject`, `X-Donat-User-Id` by default), the tenant and the
  `record`ed session values of the verified session. What was called, when,
  how long, and `ok` / `refused` / `error` with the error code. **Never what a
  call asked or returned** — do not promise an analyst "we keep what the agent
  searched for". A request no token or hook authenticated is not journalled.
- The block publishes three read-only tools to the roles it names:
  `list_calls` (filters `from`, `to`, `tool`, `subject`, `role`, `surface`,
  `status`; pages with `after` in and `next` out), `call_totals` (`by` up to
  three of `person`, `role`, `tool`, `surface`, `status`, `day`, or a
  `record`ed variable such as `x-donat-team-id`) and `describe_journal`
  (retention, what is recorded, who reads it). A role not listed gets none of
  them — the tool is "unknown" to it.
- `rows: own` is the caller's own calls and needs a session naming the person;
  `rows: shared` is every call in the caller's tenant. **The tenant is always
  applied**: a `shared` manager of one tenant never sees another's calls. List
  every reader by its exact role name; an inherited role is listed itself.
- With `unbounded_permissions: declared` in `permissions.yaml`, a `shared`
  reader says why: `- { role: manager, rows: shared, unbounded: operator }`.
  `unbounded:` on an `own` reader is refused.
- Never name the role unauthenticated requests run as
  (`DONAT_GRAPHQL_UNAUTHORIZED_ROLE`): the engine refuses to start. Never track
  `donat.call_log` in `databases/`: the load is refused.
- The table is created by the engine's migrations (`donat migrate
  --migrations-dir /usr/share/donat/migrations`); `donat validate` refuses the
  block without it. With `tenancy.yaml`, `donat tenancy export` / `erase`
  carry a tenant's journal.
- It is a journal, not a guaranteed audit trail: calls are written about once
  a second, a crashed replica loses up to that second, and a queue over its
  budget drops its oldest calls and says so in the log.

**The tests are in `mcp_test.yaml`.** Calls are written about a second later,
so wait for the first row before reading it, and filter what you list by
`tool:` so the reading calls do not count themselves:

```yaml
  - name: a member of staff reads back their own calls, and a colleague's are not shown
    steps:
      - url: /mcp
        headers: { X-Donat-Role: staff, X-Donat-User-Id: alice }
        body: { jsonrpc: "2.0", id: 1, method: tools/call,
                params: { name: catalogue_search, arguments: { limit: 1 } } }
      - await: { row: donat.call_log }
      - sql: select operation, role, subject, status from donat.call_log
        expect: [{ operation: catalogue_search, role: staff, subject: alice, status: ok }]
      - url: /mcp
        headers: { X-Donat-Role: staff, X-Donat-User-Id: bob }      # same role, another person
        body: { jsonrpc: "2.0", id: 2, method: tools/call,
                params: { name: list_calls, arguments: { tool: catalogue_search } } }
        response: { jsonrpc: "2.0", id: 2,
                    result: { isError: false, structuredContent: { calls: [], next: null } } }
```

`scripts/check_app_tests.py` refuses a `journal:` with no test that calls
`list_calls`. Write these cases: the caller is listed their own call (capture `id`,
`started_at`, `duration_ms`); a colleague in an `own` role is listed nothing;
a `shared` role counts it with `call_totals`; a role not named is refused
`list_calls` and its refusal is journalled as `refused`; with `tenancy.yaml`,
a `shared` reader of another tenant is listed nothing.

### A company's own MCP servers: `upstreams:`

When someone says "our agents should also reach Jira through donat", publish
the server's chosen tools under your names and roles. Nothing is ever called
with the person's donat session.

```yaml
# mcp.yaml
upstreams:
  - name: jira                              # a-z, digits, '_'
    url: https://mcp.atlassian.example/mcp  # https (http only for localhost)
    transport: streamable_http
    credential:
      header: { name: Authorization, scheme: Bearer, value_from_env: JIRA_MCP_TOKEN }
    tools:
      - { upstream: searchIssues, name: jira_search, title: Search Jira, reads_only: true, permissions: [staff] }
```

Then run `donat mcp pin --metadata-dir metadata --upstream jira`. It writes
`metadata/mcp_upstreams/jira.yaml` with what each published tool says; review
it and commit it. The engine serves exactly that, and refuses to start
without it. `credential: none` is for a server that needs nothing.

When the server signs people in with OAuth2 — "each employee should see Jira
as themselves" — declare `credential.oauth2` with `holder: person`. When one
service account is meant — "the bot account reads the wiki" — say
`holder: deployment`.

```yaml
    credential:
      oauth2:
        holder: person                     # or deployment: one account for everyone
        # person: X-Donat-User-Id          # the default; never a role or the tenant variable
        authorization_endpoint: https://auth.atlassian.example/authorize
        token_endpoint: https://auth.atlassian.example/oauth/token
        redirect_uri: https://ops.example.com/oauth/jira
        client_id: { value_from_env: JIRA_MCP_CLIENT_ID }
        client_secret: { value_from_env: JIRA_MCP_CLIENT_SECRET }
        scopes: [read:jira-work, offline_access]
```

The account decides only *who* the call is made as at Jira; *which roles*
may call a tool is still `permissions:`. Tokens are obtained at deploy time,
never by a request: `donat connector authorize --source default --instance
jira` for the deployment's account, `... --holder <person id> [--tenant <t>]`
for one person's (that person signs in at the printed URL). The engine needs
`DONAT_CREDENTIAL_KEY` to keep them, refreshes them on use, and will not
start while a `holder: deployment` upstream has no stored token. A person
who has not connected is told so, and nothing is sent. `donat connector
credentials list` shows each holder; `revoke --holder <person>` disconnects
one; `donat tenancy erase` removes a tenant's people's tokens. Authorize
before pinning: `donat mcp pin` lists an OAuth2 server with a stored token —
the deployment's, or `--holder <person>`'s for `holder: person`.

When the sentence is "each employee connects their own Jira account" — nobody
should have to run a command per person — add `connect: person` beside
`holder: person` (leave `person:` at its default). It needs the engine's own
sign-in (`DONAT_AUTH_PUBLIC_URL`, `DONAT_AUTH_SESSION_KEY`), and the
`redirect_uri` registered at the provider must be
`<DONAT_AUTH_PUBLIC_URL>/connect/jira/callback`; `donat validate` and the
engine refuse otherwise. A signed-in person then connects from
`<public URL>/connect/jira`, which asks them to confirm on the panel's Servers
screen before anything starts, an agent whose client supports URL
elicitation is asked to send them there, and each person can disconnect only
their own account. Leave `connect` out and connecting stays an operator's
`--holder` command.

An upstream tool that changes something in the company's system can wait for
a second person, like any other: `approval: { by: [manager] }` on its line
(never `when:` — it has no typed arguments a rule could read). The call is
sent once, when approved, as the call of the person who asked: with the
deployment's credential, or — `holder: person` — with that person's own
account, never the approver's (the approver needs no account at the
server). A call the server never received waits again, and so does one whose
requester has not connected their account: they are told in
`list_my_calls`, and the next approval after they connect sends it. One sent
with no answer is never sent twice.

A role given any upstream tool is also listed `describe_upstreams`, which
says which servers it reaches and what each was pinned as, without calling
any of them. The panel's Servers screen is built on it. Nothing to declare.

## The publishing checklist

1. The permission exists and is right — publication does not grant anything.
2. The operation is saved in `query_collections.yaml` and named for what it
   returns.
3. The REST route or MCP tool binds it, with a `comment`/`description` written
   for whoever calls it.
4. A test asks as the *wrong* role and gets nothing.
5. If the surface is not needed, leave it out and narrow
   `DONAT_GRAPHQL_ENABLED_APIS`.
6. For MCP: tool names use only letters, digits and `_`. What the agent must
   know beyond a tool's description is a rule or an example under
   `knowledge/`, each naming its roles, published by `context:` — and
   `knowledge/knowledge_test.yaml` asks as a role a file does not name and is
   not told it. A playbook is a skill under `knowledge/skills/<name>/`, and
   a role it does not name is refused its `SKILL.md`. Where `context.store_query` lets a role's agent remember,
   `mcp_test.yaml` stores as one person and asks as another.
7. For a number: a cube names its roles and says `rows: own` or `shared` for
   each, `metrics:` publishes the tools to them, and `cubes_test.yaml` proves
   the wrong role gets nothing and a narrower role gets only its own rows.
8. For a call that waits for a person: the supervised tool is the only way to
   make its write (a command, and a command-only permission for the column),
   its condition's arguments are held to the row by the command's guard, and
   the approver's role is in the command's `permissions`.
9. `mcp_test.yaml` proves the person who asked cannot approve their own call,
   even in the approver's role, and that the other route to the write is shut.
10. For a journal: every reader is named with `rows: own` or `shared`, the
    unauthenticated role is not among them, and `mcp_test.yaml` proves an
    `own` reader is not shown a colleague's calls.
11. For unanswered questions: `context.unanswered` names who reports and who
    reads, neither is the unauthenticated role, and `mcp_test.yaml` proves a
    reporter cannot read and a role in neither list cannot report.

## Files to read

- [`examples/petshop-rest/`](https://github.com/donatlabs/donat/tree/main/examples/petshop-rest) — a whole REST API: five tables, saved operations,
  endpoints, migrations. The fastest complete example in the repository.
- [`examples/petshop-mcp/metadata/mcp.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop-mcp/metadata/mcp.yaml) — the agent contract above
- [`examples/petshop-mcp/metadata/knowledge/`](https://github.com/donatlabs/donat/tree/main/examples/petshop-mcp/metadata/knowledge) — four rules, four worked examples
  and `knowledge_test.yaml`, which asks the five context tools as each role
- [`examples/petshop-mcp/metadata/mcp_test.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop-mcp/metadata/mcp_test.yaml) — `store_query` for
  `staff`: who is handed a stored pair back, and who is not
- [`examples/petshop-mcp/metadata/cubes/order_lines.yaml`](https://github.com/donatlabs/donat/blob/main/examples/petshop-mcp/metadata/cubes/order_lines.yaml)
  and `cubes_test.yaml` beside `cubes.yaml` — one cube, and who gets which
  number from it
- `examples/petshop/metadata/{query_collections,rest_endpoints}.yaml`
- `examples/petshop-mcp/metadata/{rules,commands}.yaml` and the `approval:` and
  `preview:` entries of its `mcp.yaml` — a sale that waits for a manager, with
  `mcp_test.yaml` beside it
- the `journal:` entry of `examples/petshop-mcp/metadata/mcp.yaml` and its two
  cases at the end of `mcp_test.yaml` — staff read their own calls, a manager
  everybody's, a customer none
- the `unanswered:` entry under `context:` of `examples/petshop-mcp/metadata/mcp.yaml`
  and its two cases at the end of `mcp_test.yaml` — staff's assistant reports,
  a manager reads and counts, staff and customers are refused the other tool
- `crates/conformance/tests/it/{rest_endpoints,mcp_tools,mcp_context,mcp_metrics,mcp_supervision,mcp_journal,mcp_unanswered}.rs`
