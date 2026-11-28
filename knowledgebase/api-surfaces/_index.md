# API Surfaces — REST & MCP

> The engine serves the same per-role data plane over additional transports
> beyond GraphQL: Donat v2-style **RESTified endpoints** and a **Model
> Context Protocol (MCP)** server. Both reuse the existing
> GraphQL execution pipeline rather than re-implementing permissions or SQL.

**Status: in progress (June 2026).** Branched from the post-rename `main`
(see multi-backend R5 — all transports touch `crates/server`; they land as
separate branches and merge independently).

## Design Notes

- [[design]] — the two surfaces, the translate-to-GraphQL reuse strategy,
  request/response shapes, auth, and the conformance approach

## Decisions

- [[decisions/001-translate-to-graphql-over-direct-ir]] — REST and MCP build
  a GraphQL operation and run it through `execute_full`, instead of
  constructing IR directly
- [[decisions/002-mcp-generic-crud-tools-streamable-http]] — MCP exposes a
  small set of generic CRUD tools over streamable HTTP, not per-table tools
  and not stdio
- [[decisions/005-allowlist-and-jsonrpc-notification-semantics]] — why the
  query allowlist applies to REST/MCP without bypass, why `id`-less JSON-RPC
  requests are no-op notifications, and why a `:param`-match method mismatch
  is a correct `405`
- [[decisions/006-hasura-session-variable-compatibility]] — why `x-hasura-*`
  is accepted as a session-variable compatibility namespace without adding
  Hasura admin-secret or permission-bypass semantics
- [[decisions/007-explicit-mcp-publication-metadata]] — why `mcp.yaml` is an
  explicit role-scoped publication layer and network admission belongs to the
  reverse proxy
- [[decisions/008-defer-mcp-schema-resources]] — why schema-resource metadata
  fails validation until discovery and read dispatch are implemented together
- [[decisions/009-defer-mcp-action-output-relationships]] — why action tools
  reject output relationships until MCP has a role-scoped target selection
- [[decisions/010-donat-does-not-own-identity]] — *superseded by 014.* Why the
  engine shipped no authentication of its own and the petshop example runs Rauthy instead, and
  why an external IdP is not an admin-role bypass
- [[decisions/011-share-rendered-schema-documents-across-slots]] — why a
  compiled snapshot shares, serializes and indexes what it keeps, halving the
  engine's resident memory without changing a served response
- [[decisions/012-a-wide-selection-is-an-ordinary-query]] — why an object of
  more than fifty fields is built from an ordered row set instead of one
  `json_build_object`, and why field order ruled `jsonb` out
- [[decisions/013-a-role-is-established-by-a-verified-token-or-a-hook-and-by-nothing-else]]
  — why the admin secret was deleted and why a deployment that can answer
  nobody refuses to boot. *Its relying-party login was replaced by 014.*
- [[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]]
  — why 010 was reversed: the engine keeps users, signs them in by password
  or single sign-on and issues its own session; why that session is verified
  like any other token and ends with its row; why the provider-token login
  and everything built around it were removed; and which parts of the
  reference behaviour were deliberately not reproduced
- [[decisions/016-an-mcp-client-is-handed-a-session-a-person-approved]] — why
  the engine is the OAuth 2.1 authorization server for its own `/mcp`, why the
  token is the person's ordinary session with no scopes, and why a code is
  issued only from a consent screen
- [[research-sso-reference-behaviour]] — the reference sign-in read from
  source, including the list of where it is weak

## Cross-cutting

- **No admin role.** Both surfaces require an explicit role
  (`X-Donat-Role`/JWT) exactly like GraphQL; a roleless trusted request is
  denied. Neither surface introduces a permission bypass or runtime admin
  API. See the BLOCKING RULE in `CLAUDE.md`.
