---
type: decision
status: accepted
date: 2026-07-22
features:
  - "[[api-surfaces]]"
---

# Explicit MCP publication metadata and proxy-owned network admission

> **Amended 2026-11-28.** "This decision does not add OAuth" described an engine
> that issued no tokens. It does now, and
> [[decisions/018-an-mcp-client-is-handed-a-session-a-person-approved]] makes it
> the authorization server for its own MCP endpoint. Publication metadata is
> unchanged.

## Context

The original MCP surface derived six generic CRUD tools from every tracked
table. That is useful for a local exploratory client but makes the public
agent contract broad, poorly described, and incompatible with a GraphQL
allowlist. It also rejected non-loopback `Host` and `Origin` headers, which
made ordinary reverse-proxy deployments impossible even though GraphQL uses
the same server and authentication model.

## Decision

An optional top-level `mcp.yaml` is the MCP publication and presentation
layer. When present, it is an allowlist: only named saved-query tools and
explicit table CRUD operations are listed or callable. Each entry declares
its description and allowed roles. Execution still goes through GraphQL; MCP
metadata grants neither data permission nor a bypass. Saved queries therefore
remain compatible with the global GraphQL allowlist.

When `mcp.yaml` is absent, retain the existing generic tools for backwards
compatibility. This mode is intended for local exploration and is not the
recommended remote contract.

Donat no longer performs MCP-specific loopback `Host`/`Origin` admission.
TLS termination, permitted origins/hosts, forwarding headers and rate limits
are deployment-edge concerns (normally nginx), matching `/v1/graphql`.
Authentication continues to use the existing trusted headers, JWT, or auth
hook; this decision does not add OAuth or an admin role.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep generated CRUD for all remote MCP clients | Publishes a wide, undocumented agent surface and cannot coexist usefully with the allowlist. |
| Put MCP fields beside every GraphQL metadata object | Couples an agent presentation layer to GraphQL configuration and makes curated cross-domain tools awkward. |
| Add a Donat Origin/Host allowlist | Duplicates and conflicts with reverse-proxy policy; GraphQL has no equivalent transport-only restriction. |
| Add OAuth resource-server support now | Existing header/JWT/auth-hook integrations already authenticate callers; OAuth is a separate product decision. |

## Consequences

Remote MCP operators must configure their proxy correctly. A deployment gains
a small, role-scoped, human-described tool contract while retaining the
single GraphQL permission and execution pipeline. The older generic mode
remains available only when no `mcp.yaml` is configured.

## Later, 2026-11-28: `context:` is one more publication entry

`mcp.yaml` gained a `context:` section that publishes five engine-owned,
read-only tools — `get_instructions`, `recall_queries`, `get_context`,
`describe_schema`, `list_stored_queries` — to the roles its one `permissions`
list names
([[015-engine-owned-context-tools-are-published-through-mcp-yaml]]). Nothing in
this decision moved. The file is still an allowlist: the engine owning a tool
does not publish it, the section does, with the same role semantics as every
other entry, and the tools appear in no mode without it. The generic mode that
runs when no `mcp.yaml` exists is unchanged and gets none of them. The context
tools execute no GraphQL, so they grant no data permission and are no bypass;
what they describe is bounded by the tools the same file publishes to the
caller's role.

## Later, 2026-11-29: `metrics:` is one more publication entry, and one tool that is not GraphQL

`mcp.yaml` gained a `metrics:` section that publishes three engine-owned,
read-only tools — `list_cubes`, `describe_cube`, `query_cube` — to the roles
its `permissions` list names, over the cubes `cubes.yaml` declares
([[017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]]).
The file is still an allowlist: the section publishes the tools, with the same
role semantics as every other entry, and they exist in no mode without it.

One sentence of this decision now has an exception. "Execution still goes
through GraphQL" does not hold for `query_cube`: it is the first engine-owned
tool that executes a statement, and it plans through `Planner::plan_metric`
into the IR, not through a GraphQL document, because its result keys are
computed per request and the v2 surface has no grouping. The invariant that
sentence protected is kept. `mcp.yaml` grants no data permission — who may
aggregate a table and which columns a role may read are the table's
permissions, proven for every role a cube lists before the deployment starts —
and there is no bypass: every row a number is computed over passed the same
`permission_predicate` a GraphQL read passes.

## Later, 2026-11-29: `preview:` and `approval:` are publication entries

`mcp.yaml` gained a `preview:` section, which publishes the engine's
`preview_call` to the roles its `permissions` names, and an `approval:` block
on a published tool, which holds some or all of its calls for a person and
publishes the engine's `list_my_calls` to the roles the tool is published to
and `list_pending_calls`, `approve_call` and `reject_call` to the roles its
`by` admits
([[019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]]).
The file is still an allowlist: the entries publish the tools, with the same
role semantics as every other entry, and they exist in no mode without them;
the generic mode without an `mcp.yaml` gets none. `mcp.yaml` still grants no
data permission. A preview runs as the caller under the caller's permissions
and is rolled back; an approved call runs as the person who asked, under that
person's permissions, through the same planner, and the approver's own role
only has to be able to plan it. Tool entries now deny unknown fields, so a
misspelled entry stops the load instead of publishing a tool it did not mean
to.
