---
type: research
status: in-progress
date: 2026-11-29
---

# What comes after the agent features

The agent features are on main: knowledge (#68), memory (#69), metrics (#71),
the engine's own login and MCP OAuth (#72), supervised actions (#73) and their
panel screens (#74–#77). This note collects what is still missing, from two
directions. One is how agent harnesses now distribute skills. The other is
what an enterprise platform team asks of a self-hosted AI gateway, read from
LiteLLM, the reference [[api-surfaces/decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]]
already follows for login. Companion to [[research-wrenai-deep-read]] and
[[research-what-a-platform-needs]].

Every item ships with its panel screens, including a read-only view of what the
deployment declares for it, each built from a block of the "Donat" design
system ([[platform/decisions/005-the-panel-looks-like-the-design-system-and-its-screens-are-ours]]).

Every item still obeys the blocking rules: no admin role, a role only from a
verified token, configuration at deploy time, one statement per operation.
Where an item seems to need a management API, the note says how it avoids one.

## Status (2026-11-30)

Every item has shipped at least its first slice. What each one is, and what is
left of it:

| Item | Shipped | Left |
|---|---|---|
| 1. MCP 2026-07-28 | #88: both eras served, a request says which | — |
| 2. Skills per role | #90: a playbook is a skill, served to the roles it names | — |
| 3. Agent Plugin | #85: the builder plugin installs as one Agent Plugin | — |
| 4. Journal and counts | #83, #84: every call journalled, counted per person, team and tool, on the Calls and Numbers screens; an agent reports a question it could not answer and a reader lists and counts them on the Unanswered screen ([[api-surfaces/decisions/036-an-agent-reports-a-question-it-could-not-answer-and-the-engine-keeps-it-for-the-owners]]) | — |
| 5. Elicitation | #96: the person confirms a supervised call and says why; #103: the person is asked for an argument their agent left out; URL mode sends a person to connect their own account (item 10) | — |
| 6. Masking | #93: masked columns computed in the database; #102: free-text PII redacted by Presidio through declared connectors (`examples/support-notes`) | — |
| 7. Secrets | #91, #100, #101: Vault, AWS, Azure and Google references read at start-up; rotation without a restart: `DONAT_SECRETS_REFRESH_SECONDS` reads them again in a drainable loop, and a credential read where it is used takes the value last read ([[operations/decisions/014-a-secret-reference-may-be-read-again-and-a-credential-is-read-where-it-is-used]]) | — |
| 8. Telemetry | #89: metrics on a port of their own, scraped by Prometheus, Datadog and an OpenTelemetry Collector; metrics and request spans pushed over OTLP/HTTP JSON ([[operations/decisions/013-what-the-engine-counts-and-traces-is-pushed-to-a-collector-it-is-told-of]]); `traceparent` sent on to MCP upstreams, action handlers and remote schemas (`DONAT_OTLP_PROPAGATE`, the ADR's amendment) | — |
| 9. Helm and Terraform | #81 | — |
| 10. Company MCP servers | #92: published tool by tool, pinned; #98: the Servers screen; #104: a call may wait for approval, sent at most once; #105: each person's own OAuth2 account (`holder: person`); a person connects their own account (`connect: person`, [[api-surfaces/decisions/033-a-person-connects-their-own-account-at-a-company-mcp-server-and-nobody-elses]]); an approved call is sent with the requester's own account ([[api-surfaces/decisions/034-an-approved-call-to-a-company-mcp-server-is-sent-with-the-requesters-own-account]]) | — |
| 11. SCIM, signed images | #87: signed images and an SBOM; #97: SCIM users as one declared role; SCIM groups as declared roles, the last change wins ([[api-surfaces/decisions/035-a-scim-group-is-a-declared-role-and-the-group-a-person-joined-last-wins]]) | — |
| 12. Facts | #94: an agent remembers facts for its person, a newer one closes the older | — |

`plans/004-advertised-not-built.md` keeps the features the README and the site
describe that are still not built.

## Where LiteLLM's code may be read

Read at `BerriAI/litellm` `6d8c2e009e512c0932b6577f0fa4dcbaff4528be`
(2026-11-29). The root `LICENSE` puts everything under `litellm/enterprise/`
under the BerriAI Enterprise license, which permits production use only under a
commercial agreement. Everything else is MIT, "Copyright (c) 2023 Berri AI".
So `litellm/enterprise/` (`enterprise_hooks`, `litellm_enterprise`,
`enterprise_ui`, `cloudformation_stack`) is **not read**, as for the SSO port.

Some MIT files gate a feature at run time behind `premium_user`. The licence
does not depend on that switch, so these files are MIT and may be ported. Each
port still records its file, hash and adaptation in
[[declarative-saas/reference-porting-register]] and its notice in
`THIRD_PARTY_NOTICES.md`. No code names LiteLLM.

| Item | LiteLLM source (MIT unless noted) | Run-time gate |
|---|---|---|
| Per-call audit, spend by team | `litellm/proxy/management_helpers/audit_logs.py` | `premium_user` |
| Masking | `litellm/proxy/guardrails/guardrail_hooks/presidio.py`, `tool_permission.py`, `mcp_security/` | none |
| Secret stores, rotation | `litellm/secret_managers/` (AWS, Azure Key Vault, HashiCorp Vault, Google) | `cyberark_secret_manager.py` only |
| Telemetry export | `litellm/integrations/prometheus.py`, `opentelemetry.py`, `datadog/` | none |
| Helm | `litellm/deploy/helm/litellm/` (Terraform modules have their own workflows) | none |
| MCP gateway | `litellm/proxy/_experimental/mcp_server/`, guardrail hooks `mcp_end_user_permission/`, `mcp_jwt_signer/` | none |
| SCIM | `litellm/proxy/management_endpoints/scim/scim_v2.py` | `_premium_user_check` |

## The items, in order

### 1. MCP at protocol revision 2026-07-28

`crates/server/src/mcp.rs` speaks `2025-06-18`; `2025-11-25` and `2026-07-28`
have shipped since. Two things below need the newer revision. The Skills
extension is written against it. Its elicitation no longer uses a
server-initiated request: the server answers `InputRequiredResult`, and the
client answers by retrying the call. This comes first, because 2 and 5 cannot
start without it.

### 2. Skills served per role over MCP

The official extension `io.modelcontextprotocol/skills` (SEP-2640, Final; the
extension is Beta, spec in `modelcontextprotocol/ext-skills`) serves
`SKILL.md` plus supporting files through `skills/list` and `skills/get`. One
vendor ships its agent skills this way already (2026-11-26): a client that
connects gets the tools and the playbooks for them in one connection.

For donat this is the missing layer between rules and tools: a playbook ("how
to process a return") an employee's agent follows. It fits the knowledge model
of [[api-surfaces/decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]]:
- a skill is a file beside the metadata (`knowledge/skills/<name>/SKILL.md`);
- `validate` refuses a skill that names a tool the role is not published;
- `/mcp` serves each role its own skills.

Versioning and review come from git, as for every other declaration.

### 3. The builder plugin as an Agent Plugin

Agent Plugins 1.0.0 (August 2026; proposed by Vercel, refined with OpenAI,
GitHub, Microsoft, AWS and Anysphere, Google a core maintainer) packages
skills and MCP servers in one directory: `plugin.json`, `skills/`, `mcp.json`.
It builds on Agent Skills (agentskills.io, now under the Agentic AI
Foundation). `plugins/donat` ships two packagings today (`.claude-plugin`,
`.codex-plugin`). One standard package reaches every client that reads it.
Landed as [[platform/decisions/006-the-builder-plugin-is-one-agent-plugin-with-native-manifests-beside-it]].

### 4. Every call journalled, and counted per person, team and tool

A platform team asks this first. The engine's log is for the operator
([[operations/decisions/005-the-deploy-gate-and-the-log-are-for-the-operator]]);
there is no record a business reader can query. The shape that keeps every
rule: one row per call in an engine table (`donat.call_log`: who, role,
tenant, tool or operation, outcome, duration, rows), written in the same
transaction as the call where it writes. It is read like
`donat.approval_request`: through tools published per role and redacted by
that role's select permission, never through a bypass. Totals per person,
team and tool are a cube over it ([[api-surfaces/decisions/017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]]),
so the panel's Numbers screen shows them with no new screen.

### 5. Elicitation for approvals and clarification

On 2026-07-28, a supervised call can answer `InputRequiredResult` instead of
only "waits as request …". A tool can also return "needs clarification" as a
status the client must relay, not guess (WrenAI idea 6). Credentials for a
connector go through URL-mode elicitation, never in-band.

### 6. Masking, not only hiding

A column is selectable or not; nothing between. The declared form: a per-role
mask on a select column (`mask: last4`, `mask: email_domain`, `mask: hash`),
applied in `sqlgen` so the value never leaves Postgres unmasked. Free-text PII
(a note field) is the other half: Presidio's analyzer and anonymizer are an
HTTP service (MIT, Microsoft), called by a declared connector the way
`presidio.py` calls them, never by code in the application.

### 7. Secrets from a store, and rotation

Credentials resolve from `value_from_env` today. The `secret_managers` modules
show the provider calls and the caching. The declared form: `value_from:
{ vault: … | aws_secrets_manager: … | azure_key_vault: … }`, resolved by
`validate` and at boot ([[operations/decisions/005-the-deploy-gate-and-the-log-are-for-the-operator]]
already resolves every credential at the gate). Rotation is a drainable loop
that re-reads them ([[operations/decisions/001-bounded-and-drainable-by-default]]).

### 8. Telemetry out: OpenTelemetry, Prometheus, Datadog

The engine emits `tracing` logs only. Add a `/metrics` endpoint on the
operator port and an OTLP exporter. Request, statement, process and call-log
counters use the names and labels `prometheus.py` and `opentelemetry.py`
settled on. Datadog reads both.

### 9. Helm chart and Terraform module

Docker only today. A chart has a `migrate` job before the deployment, readiness
from [[operations/decisions/003-a-replica-announces-its-own-readiness]],
`SIGTERM` drain, and secrets from item 7. The MIT chart is the reference for
values and layout.

### 10. A company's existing MCP servers through donat

"One place" for the employee: donat publishes tools of upstream MCP servers in
`mcp.yaml`, per role, under the same journal, approvals and credentials per
person (connectors already hold OAuth credentials per subject). The gateway
and its MCP permission hooks are MIT. It is the largest item: a proxy path in
`/mcp`, so it comes after the journal and approvals can cover it.

### 11. SCIM, signed images

SCIM must not become the management API ADR 014 forbids. The admissible shape
is the same one users already have: an IdP's SCIM client authenticates with a
verified token for a declared role, and the SCIM endpoints are a protocol over
`donat.auth_user` under that role's ordinary permissions. It needs its own ADR
before code. Signed images and an SBOM are release CI (cosign, syft), no engine
change. Done for images in
[[operations/decisions/010-a-released-image-is-signed-by-the-workflow-that-built-it]]. SCIM remains.

### 12. Facts an agent remembers (later)

Memory stores question → call pairs ([[api-surfaces/decisions/016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]]). Facts
("this customer pays by transfer") with a validity interval, where a
contradicting fact closes the old one, is Graphiti's model (Apache-2.0). Rows
under permissions, written by the client's agent through a tool; no model
inside the engine.

## Not taken

- Customer logos and SOC 2 claims: nothing to show yet.
- Latency benchmarks: `benchmarks/perf` exists, numbers are unpublished.
- LiteLLM's model routing and spend per token: donat routes no model.
- Searching company documents (the Onyx and Omni territory): that is a product
  decision, not a port.
