---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A company's MCP server is published tool by tool, and called with a credential that is never the session

## Context

A business already runs MCP servers: an issue tracker, a wiki, a vendor's
docs. An employee's agent reaching each one separately has a separate
sign-in, no roles, no journal and no approvals. donat already gives an agent
one place, with all of those, for the business's own data and actions.

## Decision

**Declaration.** `mcp.yaml`'s `upstreams:` names an MCP server by address
(https, or http for a loopback host) and publishes chosen tools of it, under
the deployment's own names, to the roles it names. It is spec 021, first
slice.

**Pinned, never live.** The engine never asks an upstream what its tools
are while it serves:
- `donat mcp pin --upstream <name>` lists them once, with the deployment's
  credential, and writes what each published tool says to
  `mcp_upstreams/<name>.yaml`. The deployment reviews and commits that file.
- The engine serves exactly that description and schema.
- A description is text a model obeys, so every word served was in a pull
  request.
- `donat mcp pin --check` reports drift.
- A pinned or declared text with a hidden character is refused at load.

**A call.** The engine is the MCP client: `initialize`,
`notifications/initialized`, `tools/call`.
- **Credential:** what the deployment declared, `none` or a header from the
  environment. Never the caller's session, cookie or role headers.
- **The answer:** reduced to its text items, after a line that marks them
  untrusted, plus its structured content. Links, images and embedded
  resources are dropped, and nothing in an answer is ever fetched.
- **Bounds:** the upstream's timeout, result size and concurrency per replica.
  Redirects are refused and proxies ignored.
- **Faults:** each is one sentence that says whether anything was sent,
  journalled as refused or as an error.

**Everything else applies unchanged:** the call journal, the per-role rate
ceiling and tenancy, because the call is an ordinary `tools/call`.

## Alternatives

- **A live tool list, or one cached with a TTL:** an upstream could change
  what every agent is told without review, and `tools/list` would fan out
  per request.
- **Forwarding the caller's session to the upstream:** hands donat's
  credential to a third party.
- **Relaying the whole answer:** a resource link is a URL some client would
  fetch.

## Consequences

**Not yet in this slice** (spec 021 §3, §6, §8):
- ~~per-person OAuth credentials (`holder: person`)~~ — added 2026-11-30,
  below;
- ~~`approval:` on an upstream tool~~ — added 2026-11-30: `approval: { by }`
  (no `when`; an upstream tool has no typed arguments a rule could read). A
  call is kept, not sent. Approval is two transactions, because no rollback
  undoes an HTTP call: the request is proven again (still published to the
  role that asked), marked `dispatched` and committed; then it is sent once
  with the deployment's credential and recorded `executed` or `failed`. A
  fault that provably sent nothing — before the call (no permit, no credential,
  the handshake failed) or no connection for it — puts it back to waiting; a
  refusal by the server (an error result, 401/403, 429) marks it failed; any
  other fault after the call was sent (a timeout, a broken-off exchange, a
  5xx, an answer that is not MCP), or a crash between the two transactions,
  leaves it `dispatched`, never sent again. An answer too large to keep is
  recorded executed, its result omitted. Sending and recording run on a task
  of their own, so a request dropped mid-call still records the outcome. **Exactly once becomes at most once** for these tools.
  The approver need not be published the tool: the call is the requester's,
  never the approver's. Where only upstream tools are supervised, requests
  are kept in the tenanted source or the only Postgres source.
  ~~An upstream called with an OAuth2 account takes no `approval` yet~~ —
  **amended by**
  [[034-an-approved-call-to-a-company-mcp-server-is-sent-with-the-requesters-own-account]]
  (2026-11-30): an approved call to an OAuth2 upstream is sent with the
  requester's own account (`holder: person`), found from the session the
  request was kept with, or the deployment's (`holder: deployment`). It is
  never sent with the approver's account. A requester whose account is not
  connected, or is refused with a 401 after a refresh, has nothing made, and
  the request waits again, saying why;
- ~~the engine tool `describe_upstreams`, and a panel screen built on it~~ —
  added 2026-11-29: listed to a role given an upstream tool, answered from the
  pinned catalogue with no call to any server, and shown on the panel's
  Agent → Servers screen.

**Sessions.** A call opens a fresh MCP session each time, with no session
cache yet.

**OAuth2 credentials (added 2026-11-30).** `credential: { oauth2: { holder:
deployment | person, … } }` carries the fields of a connector instance's
`config.oauth2`, and reuses everything built for it
([[../../declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]]):
the token lives in `donat.connector_credential` under connector `mcp` and
instance = the upstream's name, is obtained only by `donat connector
authorize` at deploy time, and is refreshed on use through the one refresh
path, with one replay after a `401`.
- **`holder: deployment`** is one account; the engine does not start while it
  has no stored row.
- **`holder: person`** is the account of the person the verified session
  names (`person:`, default `X-Donat-User-Id`) in their tenant, kept in the
  new `holder` and `holder_tenant` columns. This is the permission story ADR
  041 asked of per-end-user tokens: the holder only chooses which upstream
  account a call is made as, for a call that person made; which tools a role
  may call is `permissions:` alone. A `person:` that names a role or the
  tenancy variable is refused at load. A person who has not connected is
  told so, and nothing is sent; nobody has to have connected for the
  deployment to start. An operator authorizes with `--holder <person>
  [--tenant <t>]` while the person signs in at the printed URL; there is
  still no route that accepts a code.
- **The seal binds the holder.** A deployment's row keeps the exact AAD every
  row had before, so stored rows still open; a person's row appends
  `holder_tenant | holder`, so a token lifted into another person's row does
  not open.
- **Where the token is kept:** `credential.oauth2.source`, else the tenanted
  source, else `default` — the tenanted source because `donat tenancy erase`
  removes a tenant's people's rows there in the same transaction.
- `donat connector credentials list` prints each holder, `revoke --holder`
  removes one person's row, and `donat mcp pin` lists an OAuth2 upstream with
  a stored token (`--holder` for a per-person one).

- **A 401 and a 403 are different answers.** A 401 means the token was not
  accepted: it is refreshed once and the call replayed once, and a replay
  refused again is answered as a refused account — the request was sent, so
  the answer never says nothing was. A 403 means the account was accepted and
  may not make this call: it is answered as that refusal, sent once, never
  refreshed or replayed. "Nothing was sent" is said only of a failure before
  any request left. Concurrent 401s on one token refresh it once: under the
  row lock, a row already rotated past the refused token is used as it is.
- **The boot refuses** a per-person upstream tool published to
  `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` (an anonymous caller is nobody who could
  have connected), and — like `donat validate` — a credential source whose
  `donat.connector_credential` lacks the holder columns, naming `donat
  migrate`. In a tenanted deployment a session that names no tenant is
  nobody's account at a per-person upstream.

~~Still open: `describe_upstreams` says whose account a tool uses but not yet
whether the caller has connected; a self-service "connect my account" page
stays out, as ADR 041 decided.~~ — **amended by**
[[033-a-person-connects-their-own-account-at-a-company-mcp-server-and-nobody-elses]]
(2026-11-30): `connect: person` lets each person connect their own account
at `/connect/<upstream>`, an agent's client is asked to send them there in URL
mode, and `describe_upstreams` says `connected` and `connect_url`.
