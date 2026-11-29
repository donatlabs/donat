<div align="center">

# Donat

## The open-source business layer for AI agents

**Where AI learns your business and gets real work done.**

Connectors tell an agent where your data lives. Donat tells it what your
business means, what each person may see and what it may do, inside the
assistants your people already use: Claude, ChatGPT, Claude Code, Cursor,
Codex and any MCP client.

[![CI](https://github.com/donatlabs/donat/actions/workflows/ci.yml/badge.svg)](https://github.com/donatlabs/donat/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/donatlabs/donat?display_name=tag&label=release)](https://github.com/donatlabs/donat/releases)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

[Website](https://donatlabs.github.io/donat/) · [Try it in five minutes](#try-it) · [What an agent gets](#what-an-agent-gets) · [Why it is safe](#safe-by-construction) · [Architecture](#one-execution-path)

</div>

---

## Everyone has an assistant. Nobody runs them.

AI arrived in companies one personal account at a time. The company's
knowledge, data and rules never followed it. Each person pastes their own
prompt; the pricing rule lives in a chat thread and three different custom
GPTs; the assistant either sees nothing or sees everything through one shared
key; and the first person to notice a wrong action is the customer.

Donat is the place where the business decides, once, what all of those
assistants know, remember, can reach and may do, for each role, in every
client. Nobody writes code: an analyst says what the business needs, an AI
agent writes it down as declarations, and the engine refuses anything wrong
before it reaches an employee.

## What changes, team by team

| Team | Before | With Donat |
|---|---|---|
| **Marketing** | Campaign numbers take an analyst and three days; segments are copied into the mailing tool by hand. | Ask for conversions by channel and get the declared number; the segment syncs to Mailchimp through an approved workflow. |
| **Logistics** | A dispatcher checks three systems every morning, then phones the warehouse and emails customers one by one. | "Late" is defined once in the knowledge base; the assistant finds the late shipments, reschedules them and texts customers through Twilio. |
| **Customer support** | Agents juggle the help desk, the order system and the payment provider; refunds are approved in chat threads. | The assistant checks the order and starts the refund; a manager approves in one click; the Zendesk ticket updates itself. |
| **Sales** | Reps read the discount policy from a PDF, chase approvals by email and update Salesforce after every call. | The discount comes from a decision table sales owns; bigger ones wait for the director; Salesforce is updated by the workflow. |
| **Finance** | Month-end means exports, a reconciliation spreadsheet and a week of reminder emails. | Overdue is a declared metric; reminders go out from Xero data through Postmark, on request and every Monday. |
| **People** | Onboarding is a checklist in a document, tickets opened by hand and meetings booked one by one. | One request starts the onboarding workflow: BambooHR, a Jira ticket, a Slack welcome and calendar invites. |

## What an agent gets

Three things make an assistant useful at work. Each one is declared by the
business and enforced by the engine.

### Know

| | What it is |
|---|---|
| **Knowledge base** | The business's rules, definitions and worked examples, one plain-language Markdown file each, with the roles that may read it and the tools and fields it applies to. Every assistant is told them before it answers, cut to the reader's role. Import existing policies from Notion, Confluence and Google Drive as draft rules a person approves, and let process owners edit rules in the panel. |
| **Memory** | Each assistant remembers what answered a question, for its own person only, re-proven against that person's permissions on every read. Read-only answers only, bounded per person, swept after 90 days. Good answers are promoted to company knowledge after a person reviews them, from the panel or with `donat memory dump`. |

### Answer

| | What it is |
|---|---|
| **Data sources** | PostgreSQL, MySQL, SQLite and ClickHouse, plus the warehouses analytics teams run on: Snowflake, BigQuery, Redshift and SQL Server. Several sources at once, each answer planned under the caller's row filter. |
| **Metrics** | Revenue means one thing in your company. Declare it once in `cubes.yaml` (what is summed, how it can be split, who may ask) and every assistant gets the same number, planned by the engine into one statement. There is no tool that lets a model write its own SQL. |
| **Published tools** | Nothing is reachable because it exists. `mcp.yaml` lists what each role's assistant may use; everything else is not there at all. |

### Act

| | What it is |
|---|---|
| **Business logic** | Rules, decision tables, guarded multi-step commands and per-role validators, written as configuration the business can read. Change a discount in an afternoon, not a sprint. |
| **Workflows** | Durable processes that wait for people, timers and providers, with retries, deadlines and compensation; schedules; reactions to data changes; verified inbound events; PDF, email, spreadsheet and calendar documents; CSV and Excel imports. |
| **Apps** | 65+ ready connectors and nearly 500 operations: Slack, Teams, Gmail, Outlook, Google Drive and Sheets, Notion, Jira, Linear, Salesforce, HubSpot, Zendesk, Stripe, PayPal, Shopify, Xero, GitHub, PagerDuty and more, plus any HTTP API you describe. People can connect their own Google, Microsoft or Slack account so the assistant acts with exactly their access, and the MCP servers your teams already run can sit behind Donat with one sign-in and one set of roles. |
| **Approvals** | Your rules decide which calls wait for a second person: `approval: { by: [manager], when: { rule: refund_needs_a_manager } }`. The approver decides in the panel, in their own assistant, or from Slack, Teams or email; the call is re-checked and runs once, as the person who asked. An assistant can also preview a change and roll it back. |

## Works in the assistants you already use

Donat is a layer, not another chat app to adopt. It speaks MCP, the one
protocol every major assistant supports, and publishes everything as tools,
the one MCP channel every client implements.

Each person connects with their own account. The engine signs people in
itself (password, Google, Microsoft Entra or any OIDC provider), is the OAuth
authorization server for its own `/mcp`, and shows one consent screen. The
session an assistant receives carries exactly one role and ends when the
person is blocked. Users and groups can be provisioned from your directory
with SCIM.

## Hand us your systems. Our agent builds the setup.

Nobody on the business side writes configuration. Point Donat at your
database, your apps and your policy documents, and an AI agent with Donat's
skills does the setup:

1. **Reads** the schema, relationships and personal-data columns, the apps you
   use and the documents your policies live in.
2. **Asks** the people who own each process what it cannot infer: *who approves
   refunds over $500?*
3. **Drafts** the whole setup: roles and permissions, metrics, knowledge,
   tools and approval rules, with a test beside every permission proving what
   it refuses.
4. **Hands it over** for review in plain language. Nothing goes live until
   `donat validate` and `donat test` say it holds.

This repository is a [Claude Code plugin marketplace](plugins/donat):

```
/plugin marketplace add donatlabs/donat
/plugin install donat@donat
```

It installs the skills for the whole declarative surface, each pointing at a
worked example in this tree. For OpenAI Codex,
[`plugins/donat/codex`](plugins/donat/codex) ships the same material as an
`AGENTS.md` section and prompts.

## Safe by construction

An application here is not code an agent wrote. It is declarations the engine
accepts whole or refuses. So the promise is not "the agent will not make
mistakes"; it is that everything the agent gets wrong is refused before it
reaches anyone, by the engine, not by a reviewer's attention.

| What usually goes wrong with AI on company data | Why it cannot happen here |
|---|---|
| One shared key behind every assistant | There is no shared key. Every call carries one person's verified session and one role. There is **no admin role** to leak: the permission bypass was removed, not disabled. |
| A prompt talks the agent into more | The engine plans every call under the caller's role. No prompt, header or parameter can widen it. |
| Invented numbers | Numbers come only from declared metrics and published tools. Agents never write SQL. |
| An action nobody checked | Only published tools exist, each within the person's permissions. Your rules decide what waits for a second person, and the approved call runs exactly once. |
| Memory that leaks between people | A memory belongs to the person who stored it and is re-proven on every read. |
| Access after someone leaves | Blocking a person ends their sessions, including their assistant's, and is re-checked before an approved call runs. |
| One customer's rows in another's answer | A tenant is declared once in `tenancy.yaml` and compiled into every read and write. A table that neither carries the key nor declares an exemption stops the boot. |
| A "quick fix" run by hand against production | No `run_sql`, no metadata API, no admin surface. Change arrives as a migration and configuration, through review. |

Around that core: every tool call lands in an audit log searchable in the
panel, sensitive fields are masked per role, credentials come from your
environment, Vault, AWS Secrets Manager or Azure Key Vault and are never
returned, request rates are limited per role and per company, and the engine
sends **no telemetry**.

## Try it

A whole pet store served to assistants over MCP, with its tests:

```sh
cd examples/petshop-mcp
docker compose up
```

Then point an MCP client at `http://localhost:8080/mcp`. For this local stand,
mint a role's token with the shared development key and add it as a header:

```json
{
  "mcpServers": {
    "petshop": {
      "type": "http",
      "url": "http://localhost:8080/mcp",
      "headers": { "Authorization": "Bearer <token from ../mint-token.sh staff>" }
    }
  }
}
```

Ask it what the shop wants its agents to know, which pets are available, what
sold last month, or to sell a $640 pet, and watch the sale wait for a manager.
[`examples/petshop-mcp`](examples/petshop-mcp) walks through every tool and
the tests that prove who is told what.

For the default deployment, with the engine's own sign-in, the panel and file
storage:

```sh
make up                           # http://localhost:5180
```

One command, nothing to fill in. It prints the password to sign in as
`operator@example.com`. Every other credential is generated on this machine
the first time, into `.env`. It has no application in it: add tables to
`deploy/metadata/databases/default/tables/` with per-role permissions beside
them, and the panel renders them.

To embed the engine inside a Go application instead of running it beside one,
start with the [Go SDK](sdk/go) and the
[lending-golang](examples/lending-golang) example.

## What you declare

In a system design interview you draw a checkout in two minutes: a box that
takes the order, an arrow to the payment provider, a note that says *retry with
backoff*, a branch for *what if it times out and we don't know whether it
charged*. Donat is the bet that the drawing was already the specification.

| You draw | You declare | You do not write |
|---|---|---|
| What an assistant must know | A **knowledge** file: a rule or a worked example, with the roles that read it | A prompt per app, kept in sync by hand |
| A number the business tracks | A **cube**: measures, dimensions, time grains and the roles that may ask | Text-to-SQL and the query nobody reviewed |
| A box that changes state | A **Command**: ordered steps in one transaction, with guards, batch writes and an idempotency key | Transaction plumbing, replay handling, a re-select after every write |
| A decision | A **Rule** or decision table: typed inputs, an expression or ordered rows, unit-testable in metadata | A tangle of `if` in three services that disagree |
| A long-running flow | A **Process**: states, waits, timers, signals, bounded fan-out, compensation, pinned revisions | An outbox, a scheduler, a status column that lies |
| An external system | A **Connector**: declared operations with request and response contracts, error classes, retry, rate limits, idempotency headers | A hand-rolled client per provider, and the reconciliation script |
| A call that needs a second person | An **approval** on a published tool: who decides and when | An approvals table, a queue, a notification service |
| A file on a record | An **Attachment**: a uuid column declared beside the table's permissions, stored in S3 | An upload service, a second permission model, a cleanup cron |
| Who may see what | Per-role row filters, column sets and presets | An authorization layer per transport |

A provider call, its retry note and its "what if it times out" branch:

```yaml
- id: request_authorization
  request:
    connector: mock_payment
    operation: authorize
    idempotency_key: { stable: { run: id, state: request_authorization } }
    retry:
      retry_on: [transport, timeout, http_429, http_5xx]
      max_attempts: 3
      initial_interval: 100ms
      jitter: deterministic_full
    next: route_authorization_response
    on_error:
      # A transport error does not prove the provider skipped the charge.
      fallback: { next: reconcile_authorization }
```

All of it is YAML and SQL migrations in review, applied at deploy time. The
engine is one Rust binary that reads it and serves.

## It runs, not just parses

[`examples/petshop`](examples/petshop) is a store with **11 durable
Processes**, **73 Commands**, **60 rules and 10 decision tables** over **41
declared types**, and **5 connectors**: checkout with tax and authorization,
cancellation racing an in-flight charge, partial fulfilment with per-shipment
capture, returns with three human approvals, subscription dunning, B2B credit
approval, marketplace payouts, prescription review and payment reconciliation.

It is tested the way it is built. Over **140 test cases live beside the
metadata they prove** (`*_test.yaml` next to each table, flow and endpoint),
run by `donat test` against the real binary on a fresh database per case. The
whole store, with **zero lines of code, tests included**.

## Durable by construction

A Process is not a background job with a status column. Its journal lives in
the same database as your data, so a state transition and the rows it wrote
commit together or not at all.

- **Waits** park on a verified signal or a timer, for minutes or for a month.
- **Activities** hold a lease, retry on the classes you declared, and stop at
  the attempt limit.
- **Ambiguity is a first-class branch.** A timeout does not mean "it did not
  happen": declare the read-only lookup that decides, and route on its answer.
- **Fan-out is bounded**, with a per-item journal and a declared ceiling.
- **Revisions are pinned.** A running instance keeps the definition it started
  under.

## Access and tenancy

Every data access resolves through an explicit per-role permission, including
the ones a Process makes on your behalf. A role is established by a verified
token or an authentication hook and by nothing else; `X-Donat-Role` only picks
between roles a token already granted.

A tenant is one declaration, not a column you remember to compare:

```yaml
# tenancy.yaml
source: default
variable: X-Donat-Tenant-Id
key: tenant_id
registry:
  table: { schema: public, name: tenant }
  key: id
  status: { column: status, serving: [active] }
```

Every read and write is then bounded by the caller's tenant, commands and
processes included. Inside a tenant, `iam.yaml` lets the tenant grant its own
roles `service:action` scopes, and `quotas.yaml` caps what a tenant holds. With
`unbounded_permissions: declared`, every permission that admits rows it does
not bound to the caller has to name why. `examples/pethub` composes the
Petshop unchanged with `extends:` and adds tenancy, grants and ceilings in four
files. See the decisions on
[tenancy](knowledgebase/declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered.md),
[in-tenant grants](knowledgebase/declarative-saas/decisions/098-a-compiled-role-is-the-shape-and-a-grant-is-the-scope.md)
and [declared bounds](knowledgebase/declarative-saas/decisions/099-an-unbounded-permission-says-so.md).

## One execution path

A request resolves into a SQL-free intermediate representation before the
backend generates a query. On Postgres the response JSON is assembled in the
database: one statement per root operation, permission predicates inside the
plan, no N+1. MCP, REST and GraphQL translate into that same pipeline, so
filters, error contracts and policy cannot drift by transport.

<p align="center">
  <img src="docs/assets/data-plane-overview.png" alt="SQL migrations and metadata feed the Donat engine, which serves GraphQL, REST, MCP, and automation interfaces." width="1200" />
</p>

| Surface | What it is for |
|---|---|
| **MCP** | The agent surface: published, role-scoped tools; the context tools that serve the knowledge base, schema descriptions and worked examples; memory; metrics; approvals and previews. The engine is the OAuth authorization server for it. |
| **GraphQL** | Queries, mutations, subscriptions, Relay, aggregates, relationships, computed fields, JSONB and PostGIS, for your own apps. |
| **REST** | Metadata-declared endpoints over saved operations. |
| **Commands & Processes** | Transactional domain operations and durable flows. |
| **Events & actions** | Event triggers, durable cron delivery, verified inbound webhooks, typed synchronous actions. |
| **Files** | Presigned upload and download URLs for declared file columns on any S3-compatible store. No file byte passes through the engine. |
| **Panel** | The platform UI over the same engine: data, plus what each assistant is told, remembers, counts and waits for. An ordinary role rendered, not an admin surface. |

Restrict the mounted surfaces at deploy time, for example
`DONAT_GRAPHQL_ENABLED_APIS=mcp`.

## Designed to be operated, not bypassed

<p align="center">
  <img src="docs/assets/deployment-flow.png" alt="A deploy-time flow from migrations and metadata through validation to a protected Donat engine serving controlled interfaces." width="1200" />
</p>

1. Apply versioned DDL with `donat migrate`.
2. Deploy Process revisions and check the metadata against the migrated
   database with `donat validate`, which also refuses whatever the engine
   would refuse at start-up about how sessions are resolved.
3. Start the engine: the official image `ghcr.io/donatlabs/donat`, Docker
   Compose, or the Helm chart and Terraform module for larger fleets. It runs
   self-hosted, multi-region or air-gapped.

It connects to a managed database with `sslmode` in the connection URL
(`verify-full` included, with a private CA in `DONAT_PG_SSL_ROOT_CERT`). On
`SIGTERM` it reports itself not ready while still serving, then drains. Point
readiness at `/readyz` and liveness at `/healthz`. Logs are human or JSON, and
traces and metrics export to OpenTelemetry, Datadog and Prometheus.

| Knob | Default | What it bounds |
|---|---|---|
| `pool_settings.statement_timeout` (per source) | 30s | Any single statement. |
| `DONAT_REQUEST_TIMEOUT_SECONDS` | 60 | Every request-response surface. |
| `DONAT_UPSTREAM_MAX_BODY_BYTES` | 16 MiB | How much an action handler or remote schema may return. |
| `DONAT_SHUTDOWN_READINESS_DELAY_SECONDS` | 5 | How long the replica keeps serving after reporting not ready. |
| `DONAT_SHUTDOWN_GRACE_SECONDS` | 15 | How long draining (requests in flight and worker items) may take before the process exits. With the delay, 10 s inside Kubernetes' default 30 s grace period. |
| `DONAT_LOG_FORMAT` | human | `json` emits structured logs with the request span. |

A stuck instance is read with `donat process inspect`, and
`donat process verify-history` checks that its recorded history agrees with
itself. Both are read-only; recovery is an explicit declared command.

## Backend support

| Backend | Use |
|---|---|
| **PostgreSQL + PostGIS** | The reference backend: the full feature set, including Commands and Processes, Relay, JSONB, geo, upsert, nested inserts and subscriptions. |
| **MySQL 8.0.14+** | Application data. |
| **SQLite** | Embedded and edge deployments. |
| **ClickHouse** | Analytics, read-only. |
| **Snowflake, BigQuery, Redshift** | Warehouses for metrics and answers, read-only. |
| **SQL Server** | Application data. |

The [CI matrix](.github/workflows/ci.yml) runs each backend against the
fixtures its declared capabilities support.

## Open source at the core

| Plan | For |
|---|---|
| **Open source** | Free forever, self-hosted. Everything the engine does. Apache-2.0; it runs without us. |
| **Cloud** | We host, upgrade and back it up; our agent does the onboarding. |
| **Enterprise** | Self-hosted, multi-region or air-gapped, SCIM, secret managers, observability export, support with SLAs and a named engineer. |

Donat never sits between your assistant and its model, so there is no per-call
fee and you keep your existing AI subscriptions. [Talk to us](https://donatlabs.github.io/donat/#/contact).

## Evidence over assertions

A behaviour change starts from a failing fixture. The result must then pass
unit and snapshot tests plus the native harness against real services.

- [CI](https://github.com/donatlabs/donat/actions/workflows/ci.yml) runs the
  workspace against Postgres, more than 700 conformance fixtures, the backend
  matrix and `cargo audit`.
- Security fixtures cover SQL injection, IDOR, hidden columns, preset
  enforcement and missing session variables.
- Design decisions, including the ones that were wrong first, live as ADRs in
  the [knowledge base](knowledgebase/).

## The crates

One line divides this workspace: whether a crate can reach the outside world.
Everything that turns a request into SQL is pure, so it compiles to `wasm32`
and runs inside a host that is not Rust; everything that opens a socket stays
behind that line.

| Crate | What it owns |
| --- | --- |
| [`metadata`](crates/metadata) | The metadata types and the YAML directory loader. An export from an existing Donat v2 project loads unconverted. |
| [`catalog-types`](crates/catalog-types) | The catalog snapshot as plain serde types. |
| [`rules`](crates/rules) | The restricted expression language a declaration uses, so a business rule is data rather than code. |
| [`value-contract`](crates/value-contract) | The closed value types shared by commands, processes and connectors. |
| [`action`](crates/action) | Actions minus their transport. |
| [`schema`](crates/schema) | The planner: GraphQL + metadata + catalog → IR, with permissions woven in. |
| [`ir`](crates/ir) | The SQL-free, permission-resolved plan. |
| [`backend`](crates/backend) | What differs between databases, kept in one place. |
| [`sqlgen`](crates/sqlgen) | IR → one statement that returns the finished JSON. |
| [`storage`](crates/storage) | File attachments and URL signing. |
| [`wasm-core`](crates/wasm-core) | The pure crates compiled to `wasm32`; the blob the Go SDK embeds. |
| [`catalog`](crates/catalog) | Reading the database catalog. |
| [`connectors`](crates/connectors), [`connector-abi`](crates/connector-abi), [`connector-catalog`](crates/connector-catalog) | The provider connectors, their host traits and the reviewed static catalog. |
| [`processes`](crates/processes) | Durable process execution. |
| [`server`](crates/server) | The binary: `/mcp`, `/v1/graphql`, `/api/rest`, the engine's own login, cron, processes, plus `migrate`, `validate`, `test` and the operator commands. |
| [`testkit`](crates/testkit), [`conformance`](crates/conformance) | The `*_test.yaml` runner and the conformance harness, the executable source of truth. |

From source: `make build`, `make test`, `make run`, and `make conformance` for
the compatibility suite.

## Agentic contribution

Much of the work here is done by coding agents, and the repository makes an
agent answerable to gates that refuse rather than to a reviewer's attention.
[`CLAUDE.md`](CLAUDE.md) and [`AGENTS.md`](AGENTS.md) carry the rules; `make
gate` and the `Change gate` workflow check what can be checked from a diff and
ask the pull request to explain the rest, one line per kind; a nightly loop
opens pull requests and never pushes to `main`. See
[`knowledgebase/engineering`](knowledgebase/engineering/_index.md).

## Get involved

Star or watch the [repository](https://github.com/donatlabs/donat), report an
[issue](https://github.com/donatlabs/donat/issues), or start with the
[examples](examples/). Fixture conventions are in the
[conformance harness](crates/conformance/PORTING.md).

## License

Licensed under the [Apache License, Version 2.0](LICENSE). Some conformance
fixtures are derived from a third-party Apache-2.0 test suite; its license and
attribution are retained in `crates/conformance/fixtures/LICENSE.hasura`.
