# Petshop — MCP example

A pet store served by **donat** over the **Model Context Protocol only**. Same
schema, roles, and per-role permissions as the main [petshop](../petshop)
example, but the engine is started with `DONAT_GRAPHQL_ENABLED_APIS=mcp`, so
the only mounted surface is `POST /mcp` — `/v1/graphql` and `/api/rest` return
`404`. An LLM client reads and writes the store under a role; there is no admin
role, and every tool call goes through the same per-role permission system.

```
docker compose up
```

Deploy model (one-shot `migrate` → `validate` → serve) is identical to the
main example; only the served surface differs.

## The MCP server

`POST /mcp` speaks JSON-RPC 2.0 over HTTP: `initialize`, `tools/list`, and
`tools/call`. The separate [`metadata/mcp.yaml`](metadata/mcp.yaml) is an
explicit publication list: it exposes a curated catalogue search, three
staff-only inventory operations and the sale of a pet. A tracked table or saved GraphQL query is not
agent-visible unless that file names it. Tool calls still run through the
normal GraphQL planner, so a tool never bypasses a role, row filter, allowlist,
or column permission.

| Tool | Published to | What it does |
|---|---|---|
| `catalogue_search` | `anonymous`, `customer`, `staff` | The pets the caller may see, in catalogue order |
| `inventory_lookup` | `staff` | Search the inventory with a filter and an order |
| `inventory_create` | `staff` | Add a pet |
| `inventory_update` | `staff` | Change the pets a filter matches — never their `status`, and only pets listed under 400 dollars, to a price under 400 |
| `mark_pet_sold` | `staff` | Sell one pet at its listed price; at 400 dollars or more the sale [waits for a manager](#what-waits-for-a-manager) |

A tool name is letters, digits and underscores, at most 64 characters. A dot is
valid MCP, but one major client's API refuses a name that has one and another
filters the tool out — so `catalogue_search`, never `catalogue.search`.

## What the agent knows

`tools/list` gives an agent names and input schemas. It does not say what a
`status` of `pending` means, that a price is in dollars, or which tool answers
"what have we sold?". The shop says that in files beside its metadata, and the
engine serves them to the agent, cut to its role:

```
metadata/
  mcp.yaml                        # gains a `context:` section
  mcp_test.yaml                   # who is handed back what the assistant stored
  knowledge/
    rules/
      pet-status.md               # customer, staff
      prices.md                   # customer, staff
      price-changes.md            # staff
      catalogue-sections.md       # staff
    examples/
      available-pets.md           # customer  -> catalogue_search
      sold-pets.md                # staff     -> inventory_lookup
      mark-pet-sold.md            # staff     -> mark_pet_sold
      add-pet.md                  # staff     -> inventory_create
    knowledge_test.yaml           # the tests beside them
```

**The `context:` section publishes the tools.** In
[`metadata/mcp.yaml`](metadata/mcp.yaml):

```yaml
context:
  permissions: [customer, staff]
  instructions: >-
    A pet shop. Prices are US dollars with two decimals. Shoppers are shown
    only the pets that are for sale.
```

With it, `customer` and `staff` are listed five read-only tools the engine
owns, ahead of the published ones (`staff` gets a sixth, which writes:
[What the assistant remembers](#what-the-assistant-remembers)). None runs SQL or a model: each answers from
what was loaded at boot.

| Tool | What the agent gets |
|---|---|
| `get_instructions` | Every rule its role may read, as one Markdown text |
| `recall_queries` | The worked examples most like a question, best first — for `staff`, with what the caller's own assistant stored |
| `list_stored_queries` | Every worked example its role may read — for `staff`, then what the caller's own assistant stored |
| `describe_schema` | The tables and columns its tools reach, as plain text |
| `get_context` | That text whole while it is small; the best-matching parts of a large one |

`anonymous` is left out on purpose: a caller nobody signed in may search the
catalogue and is told nothing else. The one thing every caller does get is
`instructions`, which the engine adds to its `initialize` answer — that answer
is given before anyone is authenticated, so the sentence is public.

**A rule is a sentence and the prose behind it.**
[`knowledge/rules/price-changes.md`](metadata/knowledge/rules/price-changes.md):

```markdown
---
description: Change the price only of a pet that is still available, and name the pet by its id.
roles: [staff]
applies_to:
  tools: [inventory_update]
  columns: [pet.price, pet.status]
---
A pending pet is reserved at the price its shopper saw, and the price of a
sold pet is history: change neither. Before `inventory_update` sets a `price`,
look the pet up and check that its `status` is `available`.

Name the pet by `id` in `where`. Two pets may share a name, so a `where` on
`name` can reprice the wrong animal.
```

The file name is the rule's id. `roles` says who may read it: a customer's
`get_instructions` does not carry this rule at all. `applies_to` says what the
rule is about, and the engine holds it to that — a rule that names a tool, a
table or a column one of its roles cannot reach stops the deployment.

**An example is a tool call, not SQL.**
[`knowledge/examples/sold-pets.md`](metadata/knowledge/examples/sold-pets.md):

```markdown
---
question: Which pets have we sold?
tool: inventory_lookup
arguments:
  columns: [id, name, price]
  where: { status: { _eq: sold } }
  order_by: { id: asc }
roles: [staff]
tags: [inventory, sales]
source: analyst
---
```

It pairs a question, in the words somebody would ask it, with a published tool
and arguments that tool accepts. At boot and in `donat validate` the engine
builds that call for every role the file names, so an example that the tool
would refuse never reaches an agent. The agent is given the question, the
tool, the arguments and the tags — and, as `notes`, whatever is written under
the front matter, to every role the file names:
[`mark-pet-sold.md`](metadata/knowledge/examples/mark-pet-sold.md) says there
why the sale names the pet's id and its listed price. A caveat about one call belongs under its
example; something an agent should know whether or not it finds that example
is a rule.

The same question can have a different answer per role: "which pets are for
sale?" is `catalogue_search` for a customer, because the catalogue shows a
customer only available pets, and it is not offered to staff, for whom the
same tool returns every pet.

**The schema text comes from the comments.** `configuration.comment` and
`column_config.<column>.comment` in
[`public_pet.yaml`](metadata/databases/default/tables/public_pet.yaml) are
what `describe_schema` prints. A customer, whose only tool reads four columns,
is described four:

```
### Model: pet — A pet the shop sells, one row per animal
  Primary key: id
  Columns:
    - id (int4) — The pet's number; use it, never the name, to say which pet is meant NOT NULL PRIMARY KEY
    - name (text) — The name on the tag, such as Rex; two pets may share one NOT NULL
    - price (numeric) — What the shop asks for the pet, in US dollars with two decimals, such as 350.00 NOT NULL
    - status (text) — available (for sale), pending (reserved in a cart) or sold NOT NULL
```

Staff are described all six. `category`, `customer`, `orders` and `order_item`
are tracked and permitted, and no published tool returns their rows, so they
are described as tables to nobody: publishing a tool stays the one decision
that shows data to an agent. After the tables, each role is described the
cubes it may query — see [The shop's numbers](#the-shops-numbers).

**The tests sit beside the files.**
[`knowledge/knowledge_test.yaml`](metadata/knowledge/knowledge_test.yaml) calls
the five tools as each role and pins the whole answer — including the
refusals: a customer is told no staff rule and recalls no staff example, and
`anonymous` cannot call a context tool at all.
[`public_pet_test.yaml`](metadata/databases/default/tables/public_pet_test.yaml)
does the same for the table's permissions. Run them against any Postgres:

```bash
donat test --app-dir . --database-url postgresql://postgres:postgres@localhost:5432/postgres
```

(From the repository root, `make app-test APP_DIR=examples/petshop-mcp`.)

## What the assistant remembers

The examples above were written before the shop opened. An assistant that
answers a question nobody wrote an example for has to work the call out again
the next time. One block in [`metadata/mcp.yaml`](metadata/mcp.yaml) lets the
staff assistant keep it:

```yaml
context:
  permissions: [customer, staff]
  store_query:
    permissions: [staff]
```

`staff` is now listed a sixth engine tool, `store_query`, and the only one
that writes. Once a call has answered a question, the assistant stores the
question — in the user's own words — with the published tool and the arguments
it used. `recall_queries` and `list_stored_queries` hand the pair back the
next time, labelled `source: agent`; what an analyst wrote keeps its own
source, and comes first when the two score alike.

What that block does, and what it cannot be made to do:

- **A pair belongs to the person who stored it.** It is kept for the role, the
  person and — in a deployment with tenants — the tenant the verified token
  names, and nothing the call says can name another. Another member of staff
  asking the same question is not shown it. `X-Donat-User-Id` says who the
  person is; a request that does not say stores nothing.
- **Only a call the role could make.** The call is checked as if the assistant
  made it now: a tool not published to `staff`, or arguments that tool would
  refuse from `staff`, is refused and nothing is written. It is checked again
  every time it is read, so a redeploy that takes a tool or a column away from
  `staff` takes the pairs that used it out of every answer at once — and a
  redeploy back returns them.
- **Only a call that reads.** What is stored is the answer to a question, so
  the tool has to be one that only reads: `inventory_lookup`,
  `catalogue_search`, or `query_cube` — which asks for one of
  [the shop's numbers](#the-shops-numbers) and is proven, like a worked
  example that names it, against the cubes `staff` may query.
  `inventory_create`, `inventory_update` and `mark_pet_sold` are published
  to `staff` and are refused all the same — a remembered "show the sold pets"
  must never come back as the call that marks them sold. An analyst may still
  write an example that names such a tool, as
  [`mark-pet-sold.md`](metadata/knowledge/examples/mark-pet-sold.md) does: a
  person reviewed it.
- **It expires.** Ninety days after it was last stored, a pair is gone.
- **`customer` remembers nothing**, because the block does not name it, and
  `anonymous` could not be named at all: a pair belongs to a person, and the
  engine refuses to start when the role an unauthenticated request runs as
  may store.
- **Nothing is shared at run time.** There is no setting that shows one
  person's pair to a role or to everyone.

The pairs are kept in a table the engine owns, `donat.stored_query`, which
its migrations create — `docker-compose.yml` already applies them — and which
no role reads. The person who operates the shop reads it from the command
line:

```bash
donat memory list   --source default --metadata-dir metadata
donat memory forget --source default --metadata-dir metadata --subject alice --confirm alice
donat memory forget --source default --metadata-dir metadata --expired
donat memory dump   --source default --metadata-dir metadata --out review/
```

`forget --expired` removes what has expired. The engine does that itself,
hourly, while the block above is declared; the command is for a shop that has
taken the block out, where nothing sweeps any more.

`dump` is how a good pair becomes everybody's: it writes each one as an
example file like [`sold-pets.md`](metadata/knowledge/examples/sold-pets.md),
naming the role and nothing about the person. What it writes is an agent's
call that nobody has read yet, and the engine holds it to that:

- Every dumped file carries `source: stored query`, and **a file that still
  says so does not load** — `donat validate` and the engine at start both
  refuse the directory and name the file. Read the question and the call, and
  when they are what you would have written, replace that line with a source
  of your own (`source: reviewed by Dana`, or no line at all). That edit is
  the review.
- **A file a person wrote or reviewed is never rewritten.** Dumped into
  `metadata/knowledge/examples`, a pair that asks what
  [`sold-pets.md`](metadata/knowledge/examples/sold-pets.md) already asks is
  written beside it under the next free name, and the command says which file
  it left alone; a pair that repeats an example's call exactly adds nothing
  and is not written. Only a file an earlier dump wrote, still unreviewed, is
  rewritten in place, keeping any notes below its front matter.

Dump into a directory of its own, as above, and move in what you keep; or
dump straight into `metadata/knowledge/examples` and review before anything
else — until then the directory does not load, for any command. Then commit
and redeploy: from then on each file is an example the analyst wrote, checked
for the roles it names like every other. Promotion is a pull request.

[`mcp_test.yaml`](metadata/mcp_test.yaml), beside the declaration, proves the
refusals: another person does not see a stored pair, a call the role's tool
refuses — or a call that writes — is not stored, and a role the block does not
name cannot store.

## The shop's numbers

"Staff see revenue by month and by order status; a customer sees their own."
An agent could answer that by fetching order lines and adding them up — if a
tool returned order lines, which none here does, and if a model could be
trusted to add. Instead the shop declares the number, and the engine computes
it:

```
migrations/
  V20261129000000__order_item_line_total.sql   # revenue of a line, as a column
metadata/
  mcp.yaml                # gains a `metrics:` section
  cubes.yaml              # - "!include cubes/order_lines.yaml"
  cubes/
    order_lines.yaml      # the cube
  cubes_test.yaml         # the tests beside it
```

**A cube is measures over one table.**
[`cubes/order_lines.yaml`](metadata/cubes/order_lines.yaml):

```yaml
name: order_lines
description: Order lines sold, and what they earned.
table: { schema: public, name: order_item }
measures:
  - name: revenue
    description: What the lines earned, in US dollars.
    aggregate: sum
    column: line_total
  - name: line_count
    aggregate: count
  - name: big_lines
    description: Lines of more than one unit.
    aggregate: count
    filter: { quantity: { _gt: 1 } }
  - name: average_line
    description: Revenue per order line.
    ratio: { numerator: revenue, denominator: line_count }
dimensions:
  - name: status
    column: order.status
time_dimensions:
  - name: ordered_at
    column: order.created_at
    time_zone: UTC
permissions:
  - role: staff
    rows: shared     # every staff member gets the same numbers
  - role: customer
    rows: own        # each customer gets the numbers over their own lines
```

There is no SQL in it. A measure is one of `count`, `count_distinct`, `sum`,
`avg`, `min`, `max` over a column, optionally with a `filter` on the table's
own columns, or a `ratio` of two measures. A dimension is a column — of this
table, or reached through an object relationship: `order.status` is the status
of the line's order. A time dimension over a `timestamptz` column says which
zone its days and months are counted in, because an order placed late on the
31st in one zone is on the 1st in another.

**A derived quantity is a column.** Revenue of a line is quantity times unit
price. That product is not written in the cube; it is a generated column in
[a migration](migrations/V20261129000000__order_item_line_total.sql), where
the rest of the schema is, and the measure sums it:

```sql
ALTER TABLE order_item
    ADD COLUMN line_total numeric(12, 2)
        GENERATED ALWAYS AS (quantity * unit_price) STORED;
```

**The table's permission decides who may ask, and over which rows.** A role a
cube lists needs `allow_aggregations: true` in its select permission on the
cube's table, and must be able to select every column the cube reaches — there
is no way to add up a column a role cannot read, and a cube that would need
one stops the deployment. The row filter is the select permission's, applied
before anything is added up; `rows:` says, in a word the engine checks against
that filter, what it makes of the number. For `staff`, `filter: {}` — the
shop's revenue, `shared`. For `customer`, the lines of their own orders —
their own spend, `own`.

**The `metrics:` section publishes the tools.** In
[`metadata/mcp.yaml`](metadata/mcp.yaml):

```yaml
metrics:
  permissions: [staff, customer]
```

With it, `staff` and `customer` are listed three more read-only tools the
engine owns, after the context tools (and, for `staff`, after `store_query`):

| Tool | What the agent gets |
|---|---|
| `list_cubes` | The cubes its role may query, with the names of their members |
| `describe_cube` | One cube whole: each member's type and declaration, and `rows` for its role |
| `query_cube` | The numbers: measures, grouped, filtered, ordered, at most `limit` rows |

`query_cube` takes names and short strings, never a query: `time_dimension` is
`name:granularity[:start,end]`, a filter is `dim:op[:value]`, an order is
`member:direction`. The engine plans one statement from them, under the
caller's row filter, and returns `{columns, rows, row_count, truncated}`.

**The tests sit beside the cube.**
[`cubes_test.yaml`](metadata/cubes_test.yaml) asks as each role and pins the
whole answer. Staff get the shop's revenue by status; the very same request
gives a customer only their own; a pet a shopper may no longer see is a group
with no name rather than a name; and `anonymous`, which the metric tools are
not published to, is given no number and no cube.
[`public_order_item_test.yaml`](metadata/databases/default/tables/public_order_item_test.yaml)
says the same about the table the cube is over.

## What waits for a manager

"Marking a pet sold at 400 dollars or more needs a manager." "Staff's
assistant may show what a change would do before making it." Each sentence is
one entry in [`metadata/mcp.yaml`](metadata/mcp.yaml), with the threshold in
[`metadata/rules.yaml`](metadata/rules.yaml):

```yaml
tools:
  - name: mark_pet_sold
    source:
      saved_query: { collection: agent, query: MarkPetSold }
    permissions: [staff]
    approval:
      by: [manager]
      when:
        rule: sale_needs_a_manager      # price >= 400.00
        with:
          price: { arg: price }

preview:
  permissions: [staff]
```

A sale of Rex (350.00) is made at once. A sale of Bella (420.00) is not made:
the assistant is answered with a request id and the time it waits until, and
the sale is kept in `donat.approval_request`, a table the engine owns. A
manager's assistant is listed three tools no file declares —
`list_pending_calls`, `approve_call` and `reject_call` — and staff's one more,
`list_my_calls`, which says what became of each sale they asked for. An
approved sale is made **once, as the member of staff who asked**, under their
permissions, and checked again first: the tool still published to them, the
manager still allowed to make the sale. The person who asked never decides
their own sale, even holding the manager role. A request nobody decides
expires after seven days.

**The condition is only as good as the argument.** `when` reads the call's
`price`, not the pet. So the sale is the command
[`mark_pet_sold`](metadata/commands.yaml), whose guard `can_sell_pet` refuses a
sale that names any price but the one the pet is listed at — a sale of Bella
"at 1 dollar", to stay under the threshold, changes nothing.

**There is one way to sell a pet.** An approval supervises one tool. Were
`inventory_update` still able to set `status`, the assistant would sell Bella
through it and no manager would hear of it. So staff's ordinary update
permission on `pet` leaves `status` out, and only the command's own
`command_update_permissions` may set it. Nor can a price be moved round the
threshold: were staff able to re-price Bella from 420.00 to 399.00, sell her at
399.00 and re-price her back, the guard would pass and no manager would hear of
it. So staff's update reaches only pets listed under 400 and may not raise one
to 400 or more (`filter` and `check` on `price`). The engine serves only MCP
here; with GraphQL served, staff could call `mark_pet_sold` there, and
`donat validate` warns about exactly that.

**A preview runs the sale and undoes it.** `preview_call` runs a staff tool's
write exactly as the call would, as the caller, in a transaction that is
rolled back, and answers with what the call would return, how many rows it
would change in each table, and whether it would wait for a manager. A number
drawn from a sequence is still spent; nothing else of it is kept.

**The tests sit beside the declaration.** [`mcp_test.yaml`](metadata/mcp_test.yaml)
previews a sale and finds nothing sold, sells Rex at once, refuses Bella "at
1 dollar", has a manager
approve Bella's sale and Alice see what it returned, refuses Alice approving
her own sale as a manager, refuses a second approval, carries a rejection's
reason back to Alice, records as failed a sale whose price changed while it
waited, refuses `inventory_update` setting `status`, and refuses re-pricing
Bella under the threshold to sell her. The person who
operates the shop reads and clears the kept requests from the command line
(`donat approvals list`, `donat approvals forget`).

## Who called what

"A manager can see who called what, and how many calls each person made" is
one block of [`mcp.yaml`](metadata/mcp.yaml):

```yaml
journal:
  permissions:
    - role: staff
      rows: own        # a member of staff reads back their own calls
    - role: manager
      rows: shared     # a manager reads everybody's
  retention_days: 90
```

Every call into the shop then leaves one row in the engine's table
`donat.call_log`: the role, the person, the tool, when, how long, and whether
it was answered, refused or failed. What a call asked and what it returned
are never kept. Staff and managers get three read-only tools: `list_calls`,
`call_totals` (per person, role, tool, day) and `describe_journal`. A
customer gets none of them. The two cases at the end of
[`mcp_test.yaml`](metadata/mcp_test.yaml) show Alice listed her own search,
Bob listed nothing of hers, a manager counting it, and a customer's refused
`list_calls` journalled as refused.

## What the assistant could not answer

"Show the manager which questions the assistant could not answer, so we can
add what is missing" is one more block under `context:`:

```yaml
context:
  unanswered:
    roles: [staff]       # staff's assistant reports what it could not answer
    readers: [manager]   # a manager reads and counts them
    retention_days: 90
```

Staff's assistant gets `report_unanswered`: the person's question, why it went
unanswered (`no_knowledge`, `no_data`, `not_permitted` or `unclear`) and the
tools it tried. The engine keeps it in `donat.unanswered_question` under the
person who asked. A manager reads them with `list_unanswered` and counts them
per reason or day with `unanswered_totals`, and the panel shows them on the
Unanswered screen. The two cases at the end of
[`mcp_test.yaml`](metadata/mcp_test.yaml) show Alice's assistant reporting a
question about suppliers, a manager reading and counting it, and staff and
customers refused the other side.

## Auth

The MCP request carries the same auth as the rest of the engine: a verified
token (`Authorization: Bearer <jwt>`), with the role read from its claims. An
`X-Donat-Role` header only *picks* between several roles one token carries.
Curated `tools/list` and `tools/call` both need a role, because the published
catalogue is role-scoped. A request with no token runs as `anonymous`, the
role `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` names in `docker-compose.yml`.

## Connect an MCP client

Point an HTTP-capable MCP client at `http://localhost:8080/mcp` and attach the
role headers. For example, a project `.mcp.json`:

```json
{
  "mcpServers": {
    "petshop": {
      "type": "http",
      "url": "http://localhost:8080/mcp",
      "headers": {
        "Authorization": "Bearer <token from ../mint-token.sh staff>"
      }
    }
  }
}
```

For a stdio-only client, bridge with `mcp-remote`:

```json
{
  "mcpServers": {
    "petshop": {
      "command": "npx",
      "args": [
        "mcp-remote", "http://localhost:8080/mcp",
        "--header", "Authorization:Bearer <token from ../mint-token.sh staff>"
      ]
    }
  }
}
```

## Try it with curl

A role comes from a verified token; this engine has no admin role and no
header that names one. Mint one for this stand with the shared development
key:

```bash
STAFF=$(../mint-token.sh staff)
```

List the tools for a role:

```bash
curl -s localhost:8080/mcp -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

Ask what the shop wants its agents to know, as the role the token carries:

```bash
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{
        "name":"get_instructions", "arguments":{}}}'
# result.structuredContent: {"instructions":"## rules/catalogue-sections.md\n\n..."}
```

Find the worked example for a question, then send the call it names:

```bash
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{
        "name":"recall_queries",
        "arguments":{"question":"Which pets have we sold?"}}}'
# result.structuredContent.matches[0]:
#   {"nl_query":"Which pets have we sold?","tool":"inventory_lookup",
#    "arguments":{"columns":["id","name","price"],"where":{"status":{"_eq":"sold"}},"order_by":{"id":"asc"}},
#    "tags":"inventory,sales","source":"analyst",
#    "path":"knowledge/examples/sold-pets.md","score":10}
```

Call the curated inventory lookup tool:

```bash
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
        "name":"inventory_lookup",
        "arguments":{"columns":["id","name","status"],"order_by":{"id":"asc"}}}}'
```

Search the catalogue as any permitted role; its variables are passed through
to the saved GraphQL operation:

```bash
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
        "name":"catalogue_search", "arguments":{"limit":10}}}'
```

Create an inventory item as staff:

```bash
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{
        "name":"inventory_create",
        "arguments":{"objects":[{"name":"Milo","category_id":2,"price":80,"status":"available"}],
                     "returning":["id","name"]}}}'
# result.structuredContent: {"affected_rows":1,"returning":[{"id":7,"name":"Milo"}]}
```

Ask for a number by name — revenue by order status, as staff:

```bash
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $STAFF" \
  -d '{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{
        "name":"query_cube",
        "arguments":{"cube":"order_lines","measures":["revenue"],"dimensions":["status"]}}}'
# result.structuredContent: {"columns":["status","revenue"],
#   "rows":[{"status":"placed","revenue":420.0},{"status":"shipped","revenue":90.0}],
#   "row_count":2,"truncated":false}
```

The same call with a `customer` token returns only that customer's own lines.

Sell Bella as a member of staff, and approve the sale as a manager. A request
for approval belongs to a person, so both tokens carry a user id:

```bash
ALICE=$(../mint-token.sh staff alice)
CAROL=$(../mint-token.sh manager carol)
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $ALICE" \
  -d '{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{
        "name":"mark_pet_sold", "arguments":{"pet_id":2,"price":420.00}}}'
# result.structuredContent: {"approval":{"id":"<request id>","status":"pending",
#   "by":["manager"],"condition":"the pet is sold at 400 dollars or more",
#   "expires_at":"<seven days from now>"}}
curl -s localhost:8080/mcp \
  -H 'content-type: application/json' \
  -H "authorization: Bearer $CAROL" \
  -d '{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{
        "name":"approve_call", "arguments":{"id":"<request id>"}}}'
# result.structuredContent: {"id":"<request id>","status":"executed"}
```

A mutating call under a role without permission is absent from discovery and
returns `isError: true` if called directly; it writes nothing.

## Reset

```bash
docker compose down -v   # also drops the seeded database volume
```
