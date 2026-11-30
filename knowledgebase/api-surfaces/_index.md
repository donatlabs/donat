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
- [[decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]]
  — why the tools that tell an agent what the business is are published by a
  `context:` section of `mcp.yaml` and exist in no mode without it, why a
  knowledge file loads or the deployment does not, why the schema description
  covers the published surface and never the role's whole schema, and where
  the translated behaviour is recorded
- [[decisions/016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]]
  — why an agent's memory is an engine-owned table and one block of
  `mcp.yaml`, why a stored pair is keyed by role, subject and tenant with no
  shared tier, why it is proven when stored and again on every read, and why
  it reaches anyone but its writer only through a dump and a pull request
- [[decisions/017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]]
  — why a number an agent can ask for is a cube declared in `cubes.yaml` and
  published by a `metrics:` section of `mcp.yaml`, why a measure is typed and
  never SQL, why a role must be able to select every column a cube reaches,
  why each role says whether a number counts its own rows or everybody's, and
  why `query_cube` is planned into the IR instead of written as GraphQL
- [[decisions/018-an-mcp-client-is-handed-a-session-a-person-approved]] — why
  the engine is the OAuth 2.1 authorization server for its own `/mcp`, why the
  token is the person's ordinary session with no scopes, and why a code is
  issued only from a consent screen
- [[decisions/019-a-supervised-call-waits-for-a-second-person-and-runs-once-as-the-person-who-asked]]
  — why `approval:` on a published tool holds a call for a second person and
  is not a permission, why `when` is a named rule over typed arguments, why an
  approved call runs once as the person who asked from the session the engine
  kept and why that keeps ADR 013, why exactly once is a claim and the write in
  one transaction, why `preview:` is a section of its own and what a preview
  cannot undo, and the statement carve-outs it takes
- [[decisions/020-a-connected-application-is-a-row-the-person-can-end]] —
  why an approval is a row every token of an application names, why ending
  it ends the sessions already issued at once, why a replayed refresh token
  refuses only itself, and why an application's session lives an hour
- [[decisions/021-a-password-somebody-else-knows-is-changed-before-it-is-used]]
  — why an operator-set or breached password yields a session that can only
  change it, why composition rules and breach screening are a deployment's
  choice and off by default, and why screening fails open
- [[decisions/022-a-device-without-a-browser-is-connected-with-a-code]] — why
  a client with no browser is connected through RFC 8628 with a code typed on
  another device, and why its polling is not counted as guessing
- [[decisions/023-a-program-acts-through-an-access-key-that-is-still-a-signed-session]]
  — why an access key for a program is a session the engine signed with a
  revocable row rather than an opaque secret, why it is never the person, and
  why service-account keys are issued at deploy time
- [[decisions/024-named-clients-and-a-journal-of-sign-ins]] — why a
  deployment may admit only MCP clients answered at addresses it names, and
  why sign-ins, connections and keys are journaled in a table under ordinary
  permissions rather than an audit API
- [[decisions/025-every-call-leaves-one-row-and-the-journal-is-read-through-tools-a-deployment-names]]
- [[decisions/026-mcp-is-served-in-two-eras-and-a-request-says-which]]
- [[decisions/027-a-skill-is-a-reviewed-file-served-to-the-roles-it-names-and-every-tool-it-names-is-theirs]]
- [[decisions/028-a-companys-mcp-server-is-published-tool-by-tool-and-called-with-a-credential-that-is-never-the-session]]
- [[decisions/029-a-masked-column-is-computed-in-the-database-and-is-never-a-filter]]
- [[decisions/033-a-person-connects-their-own-account-at-a-company-mcp-server-and-nobody-elses]]
- [[decisions/034-an-approved-call-to-a-company-mcp-server-is-sent-with-the-requesters-own-account]]
  — why an approved call to a company MCP server is sent with the
  requester's own account and never the approver's, why the holder is read
  from the kept session rather than a new column, and why a requester who has
  not connected leaves the call waiting rather than failed
- [[decisions/032-scim-is-a-protocol-over-the-users-table-answered-to-one-declared-role-under-its-permissions]]
  — why `journal:` in `mcp.yaml` keeps one row per GraphQL, REST and MCP call
  in `donat.call_log` and publishes `list_calls`, `call_totals` and
  `describe_journal`, why a row comes only from the verified session and keeps
  no argument or result, why the writer is a bounded queue flushed by a
  drainable loop and not the call's own transaction, why `own` and `shared`
  are declared, and why totals are one statement with no rollups
- [[decisions/035-a-scim-group-is-a-declared-role-and-the-group-a-person-joined-last-wins]]
  — why a SCIM group is a role `scim.yaml` declares, why a person is in at
  most one and the last change wins, and why leaving gives `default_role`
- [[decisions/036-an-agent-reports-a-question-it-could-not-answer-and-the-engine-keeps-it-for-the-owners]]
  — why `context.unanswered` gives an agent `report_unanswered` and keeps the
  report for the session's person in `donat.unanswered_question`, why the
  agent gives only the question, one of four reasons and published tool
  names, why readers read their whole tenant through `list_unanswered` and
  `unanswered_totals` and not a cube, and how retention, erasure and tenancy
  follow the journal
- [[research-sso-reference-behaviour]] — the reference sign-in read from
  source, including the list of where it is weak

## Cross-cutting

- **No admin role.** Both surfaces require an explicit role
  (`X-Donat-Role`/JWT) exactly like GraphQL; a roleless trusted request is
  denied. Neither surface introduces a permission bypass or runtime admin
  API. See the BLOCKING RULE in `CLAUDE.md`.
