# 004 — Advertised, not built yet

**Written against:** `1edc982`
**Kind:** backlog (each row is a feature the README and the site already describe as available)
**Effort:** per row; S is days, M is a week or two, L is a month or more.

The README and the [site prototype](https://donatlabs.github.io/donat/)
describe these as things Donat does. They do not exist in the engine yet. This
file is the list to work from until each one ships, and the place to check
before quoting the README to a customer. When a row ships, delete it here; when
one is dropped, change the README and the site in the same pull request.

On the site each of these carries a `roadmap` mark, shown with `?roadmap` in
the address.

## Know

| Feature | What the README says | What is true today | Effort |
|---|---|---|---|
| Import knowledge from documents | Existing policies come in from Notion, Confluence and Google Drive as draft rules a person approves. | Knowledge is hand-written Markdown under `knowledge/rules` and `knowledge/examples` (ADR api-surfaces/015). The Notion and Google Drive connectors exist, but nothing turns a document into a draft rule. Confluence has no connector. | M |
| Edit knowledge in the panel | Process owners edit rules in the panel. | The panel's Knowledge screen is read-only; rules change through files in review. | M |
| Promote a memory from the panel | Good answers are promoted to knowledge from the panel. | Only `donat memory dump`, which writes example files a person then edits (ADR api-surfaces/016). The Memory screen is read-only. | S |

## Answer

| Feature | What the README says | What is true today | Effort |
|---|---|---|---|
| Warehouses | Snowflake, BigQuery, Redshift as read-only sources for metrics and answers. | Backends are Postgres (reference), MySQL, SQLite and ClickHouse (multi-backend ADRs 001–016). | L per backend |
| SQL Server | SQL Server for application data. | Not a backend. | L |
| Backend limits | The backend table no longer lists per-backend limits. | MySQL has no `RETURNING`, upsert, `DISTINCT ON`, nested inserts or Relay; SQLite has no Relay, upsert, `DISTINCT ON` or nested inserts; ClickHouse is read-only without relationships; Commands and Processes are Postgres-only. Either close these gaps or restore the limits to the README. | — |

## Act

| Feature | What the README says | What is true today | Effort |
|---|---|---|---|
| Personal app connections | People connect their own Google, Microsoft or Slack account and the assistant acts with exactly their access. | One OAuth credential per connector instance, authorised by an operator at deploy time with `donat connector authorize` (ADR declarative-saas/041). | L |
| App operations as direct tools | Implied by "65+ apps" next to published tools. | An agent reaches a connector only through a published command that starts a process whose `request` state calls it. No connector operation is an MCP tool on its own. | M |
| Existing MCP servers behind Donat | The MCP servers teams already run sit behind Donat with one sign-in and one set of roles. | No MCP proxying or federation. | L |
| Approvals from Slack, Teams or email | Approvers decide from Slack, Teams or email. | Decisions are made with `approve_call` / `reject_call` over MCP, or on the panel's Approvals screen (ADR api-surfaces/019). Nobody is notified. | M |

## Operate and secure

| Feature | What the README says | What is true today | Effort |
|---|---|---|---|
| Audit log of every tool call | Every tool call lands in an audit log searchable in the panel. | Approvals record who asked and who decided; process instances keep a verifiable history. Plain tool calls are not journaled. | M |
| Usage by person, team and tool | (Site, Rollout page) adoption and unanswered questions. | Nothing counts usage. | M |
| Masking sensitive fields per role | Sensitive fields are masked per role. | A column permission hides a field from a role entirely; nothing masks part of a value. | M |
| Secret managers | Credentials from Vault, AWS Secrets Manager or Azure Key Vault, with rotation. | Credentials are `value_from_env`; OAuth tokens are sealed in `donat.connector_credential` under `DONAT_CREDENTIAL_KEY`. | M |
| SCIM | Users and groups provisioned from your directory with SCIM. | Users are created by sign-in, `donat auth user` and invitations (ADR api-surfaces/014). | M |
| Helm chart and Terraform module | Larger fleets deploy with Helm and Terraform. | The official image `ghcr.io/donatlabs/donat` and Docker Compose. | S–M |
| Multi-region | Self-hosted, multi-region or air-gapped. | Air-gapped holds (no telemetry, no outbound calls the deployment did not declare). Nothing specific to multi-region; rate limits are per replica (ADR operations/007). | M |
| Observability export | Traces and metrics export to OpenTelemetry, Datadog and Prometheus. | Human or JSON logs with the request span. No OTLP, no `/metrics`. | M |

## Business

| Feature | What the README says | What is true today | Effort |
|---|---|---|---|
| Cloud | We host, upgrade and back it up; our agent does the onboarding. | No hosted offering. | L |
| Enterprise | Support with SLAs and a named engineer, roadmap access. | No commercial offering. | — |
| Onboarding by agent | An agent reads your systems, interviews process owners and drafts the whole setup with tests. | An agent with the plugin skills can write metadata today, and `donat validate` and `donat test` check it. There is no packaged onboarding flow: no schema-to-draft command, no interview script, no draft report. | M |
