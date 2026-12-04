# donat Knowledge Base

> Living documentation for design explorations and decisions that are not yet
> (or not only) code. Engine internals and milestones live in PLAN.md, and the
> conformance contract is the `crates/conformance` suite itself; this base
> holds ideas, research, and ADRs.

## Domains

### [[embedded-sdk/_index|Embedded SDK & Native Hooks]]
Embedding the engine into host-language applications (Go, Node.js) with
native-function hooks (`pre_insert` / `post_insert` / post-commit) instead of
Donat-style webhooks. 6 design notes, 1 research report, 5 decisions.
**Status: idea, deferred until core conformance is done.**

### [[api-surfaces/_index|API Surfaces — REST & MCP]]
Serving the per-role data plane over Donat v2 RESTified endpoints
(`rest_endpoints` → saved GraphQL queries) and an MCP server (streamable HTTP,
generic CRUD tools). Both translate to GraphQL and reuse the execution
pipeline. 1 design note, 2 decisions. **Status: in progress (June 2026).**

### [[operations/_index|Operations — deploying and running the engine]]
The engine as a process: what bounds a request, how it reaches its database,
how it drains on `SIGTERM`, and what an operator may inspect without a
permission bypass. 5 decisions. **Status: in progress (August 2026).**

### [[engineering/_index|Engineering — how the engine is developed]]
The process rather than the product: what the repository tells an agent before
it acts and what it refuses afterwards. Why loop and graph engineering were
read and not adopted, and the change gate, the nightly advisory check and the
"lowest rung" rule that came out of it. 1 decision.
**Status: started August 2026.**

### [[platform/research-what-a-platform-needs|Platform direction]]
What separates an engine you deploy from a platform a business is built on,
written after a week of the engine being used to build one. 1 research note,
1 decision — the admin panel, which is an ordinary role rendered outside the
engine rather than a surface the engine grows (`apps/ui`). Also
[[platform/decisions/006-the-builder-plugin-is-one-agent-plugin-with-native-manifests-beside-it|006]]:
the builder plugin is one Agent Plugin 1.0.0 package, with the client-native
manifests kept beside it and no `mcp.json`.
[[platform/decisions/007-people-are-invited-in-one-step-and-their-state-is-read-with-them|007]]:
people are invited in one dialog that shows the link, their state and last
sign-in are read through two relationships, and a reset link is an invitation.
[[platform/decisions/008-a-list-declares-what-it-opens-on-and-where-its-records-are-read|008]]:
a list's default order and view, faceted filters, period, inspector and
related card are presentation settings, a resource read only on its parent's
page is `nav: false`, and a link into a list writes the list's own filter.
[[platform/decisions/009-an-organization-is-a-deployment-and-the-engine-does-not-know-it-is-hosted|009]]:
the hosted service — an organization (above a tenant) is one unchanged
deployment of the stock engine; nothing in the engine names it; the engine
owes a host that serves untrusted declarations a short list of refusals
(env prefix, pool ceiling, loader containment, `lock_timeout`, bundle mode),
each a test here. The service itself is the private `donatlabs/cloud`.
[[platform/decisions/010-configuration-is-a-product-declarations-are-releases-applied-outside-the-request-path|010]]:
configuration becomes a product — declarations are a draft and releases in
the engine's own database, edited by the roles a release names as editors
(panel, MCP); a table's shape is declared and migrations are derived; only a
separate applier makes a release current, and serving swaps without a
restart. Accepted; design in `specs/022`.
[[platform/decisions/011-a-release-is-checked-against-the-live-database-not-a-scratch-copy|011]]:
the applier checks a release on the live database: every refusal is planned
first, only additive steps precede the check, and data changes roll back.
There is no scratch copy, which would need `CREATEDB` and `pg_dump`; the gap
is running a release's tests before it is applied.
**Status: draft, August 2026; 009 proposed November 2026; 010 and 011 accepted December 2026.**

### [[platform/research-multitenancy-elsewhere|Multitenancy elsewhere]]
What Hasura, Supabase/PostgREST and Nile do about tenants, written to check the
premise of [[declarative-saas/decisions/097-a-tenant-is-a-compiler-layer-not-a-filter-somebody-remembered]]
rather than assert it. Two things worth taking: per-tenant resource limits,
which nothing here bounds, and RLS as a second fence for the tenant alone.
1 research note. **Status: draft, August 2026.**

### [[platform/research-wrenai-deep-read|WrenAI, read for what an agent needs]]
What WrenAI does to make an agent understand a business — knowledge files, a
schema rendered for a prompt, example recall, a governed agent service — read
at one commit to decide what is ported. The ideas ranked, a port map with
source lines and destinations, and what does not transfer because its agents
write SQL and ours call published tools. What was ported is in
[[declarative-saas/reference-porting-register]].
1 research note. **Status: draft, November 2026.**

### [[platform/research-roadmap-after-agent-features|After the agent features]]
What is still missing once knowledge, memory, metrics, login and supervised
actions are on main: skills served per role over MCP, the protocol revision
that needs, an Agent Plugin package, and what an enterprise platform team asks
of a self-hosted AI gateway (per-call journal, masking, secret stores,
telemetry, Helm, an MCP gateway, SCIM), with which reference files may be read
under which licence. 1 research note. **Status: draft, November 2026.**

## Cross-cutting

- [[security-audit|Security & dependency audit]] — SQL-gen injection review, ranked findings (internal-microservice threat model), library assessment (2026-06-13)
- [research-metadata-architecture.json](research-metadata-architecture.json) — deep-research: declarative/GitOps metadata loading vs runtime admin API; recommends completing filesystem-boot + production-disabling the admin/run_sql surface (2026-06-13)

## Templates

- [[_templates/feature-dossier|Feature Dossier Template]]
- [[_templates/decision|Decision (ADR) Template]]
