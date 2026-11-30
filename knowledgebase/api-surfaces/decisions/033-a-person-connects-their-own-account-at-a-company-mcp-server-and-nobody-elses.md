---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[api-surfaces]]"
---

# A person connects their own account at a company MCP server, and nobody else's

## Context

[[028-a-companys-mcp-server-is-published-tool-by-tool-and-called-with-a-credential-that-is-never-the-session]]
lets an upstream be called with each person's own OAuth2 account
(`holder: person`). Its first token is still obtained by an operator, one
person at a time, with `donat connector authorize --holder` — the rule of
[[../../declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]],
which refused any route that accepts a `code`, because such a route takes a
credential over the request path.

For a deployment-held credential that refusal is right: the account is the
deployment's, and a route that could replace it would change what the
deployment acts as. For a person-held one it costs the feature its point. A
company of two hundred people does not have an operator sit with each of them
in turn, and MCP 2026-07-28 gives a client a way to send its person to a URL
for exactly this (URL-mode elicitation): "connect your Jira account, then I
will try again."

## Decision

An upstream may declare `credential.oauth2.connect: person`. It is allowed
only with `holder: person` and the default `person` (`X-Donat-User-Id`), and
boot refuses it unless the engine signs people in itself
(`DONAT_AUTH_PUBLIC_URL`) and the declared `redirect_uri` is the engine's own
`<public URL>/connect/<upstream>/callback`; `donat validate` says the same,
so a deploy job that validates first does not ship a crash-looping engine.
Without `connect: person` nothing below exists, and 041's refusal holds as
before.

With it, the engine serves these routes, and only for those upstreams (any
other `/connect/<name>` is a 404):

- `GET /connect/<upstream>` **writes nothing**. It is the address an agent's
  client sends its person to. Signed in, the browser is sent on to the
  panel's `/agent/servers?confirm=<upstream>`, a page that names the person
  and the upstream and asks them to confirm; nobody signed in is sent to sign
  in first, and back here.
- `POST /connect/<upstream>` — that page's form — starts a connection **for
  whoever is signed in to the engine in that browser**, and only from a
  request whose `Origin` is the engine's public URL. The person and tenant are
  read from the session, the way a call reads them; nothing in the URL names
  them, so a forwarded link connects the account of whoever opens it, to
  themselves. One flow per person and upstream is pending: starting again
  replaces the earlier one in the same transaction.
- `GET /connect/<upstream>/callback` finishes it: the `state` must be one the
  engine issued, unused, not older than ten minutes, for this upstream, and
  for the person signed in now. The code is exchanged with the PKCE verifier
  kept, sealed, beside the state, and the token is stored for that person in
  that tenant — the row `donat connector authorize --holder` would write,
  through the same function. The browser lands on the panel's
  `/agent/servers?connected=<upstream>`, or `?connect_error=<code>` with a
  code from a closed set (or the provider's own error code, sanitized).
- `POST /connect/<upstream>/disconnect` removes the signed-in person's own
  row, and only from a request whose `Origin` is the engine's public URL. It
  first tells the provider, when it publishes a revocation endpoint —
  best-effort, bounded, and the row goes whatever the provider answers.

**Why starting is a POST from a page that names the person.** A GET that
wrote a pending flow and redirected to the provider would ride the
`SameSite=Lax` session cookie: any site could fire it at a signed-in
visitor. With a provider that skips consent for an already-approved client,
the visitor's browser would come back through the callback with a code for
whatever account is signed in at the provider — a stranger's, in a shared
browser — and that account would be bound to the visitor's calls; or a person
who disconnected on purpose would be silently reconnected. A form on the
engine's own origin, posted with that origin, is a step the person took, on a
page that said whose account and which upstream.

Between start and callback the engine keeps one row in
`donat.upstream_connect`: the state's SHA-256 (never the state), the holder,
the upstream, and the verifier sealed under `DONAT_CREDENTIAL_KEY` with an AAD
binding the state's hash and the holder. The callback reads and spends it in
one `DELETE … RETURNING` that matches the signed-in person, so somebody else
presenting the state reads nothing and spends nothing. Expired rows are
removed whenever a connection starts or finishes. Each step journals one
`donat.auth_event` row (`upstream_connect_started`, `upstream_connected`,
`upstream_connect_refused` with the reason, `upstream_disconnected`), with no
code, state or token in it. A refusal no signed-in person caused — anybody
can cause one, as often as they like — is journaled at most
`throttle::JOURNAL_LIMIT` times per client network and window, the bound the
login puts on refused sign-ins. Two completions for one person racing (two
tabs) are serialized by a transaction-scoped advisory lock on the holder's
key, so the second sees the first's row and is refused: one account per
holder holds under concurrency, not only at a terminal. `/connect/…` is the engine's path, while the
panel keeps `/connect` itself for an MCP client's sign-in page.

What the route can write is bounded the way 041 bounds the refresh: one row,
whose holder is the signed-in person, at the provider, client, scopes and
redirect the deployment declared. It cannot choose a holder, a provider or a
scope, cannot touch a deployment-held row or a connector's, and never shows a
token. A person can likewise disconnect their own row
(`POST /connect/<upstream>/disconnect`), and only theirs.

When a call is refused because the person's account is not connected and the
client declared URL-mode elicitation, the engine answers `input_required`
with one URL-mode request under `connect` (`mode: "url"`, a fresh
`elicitationId`, `url: <public URL>/connect/<upstream>`, "Connect your
account at `jira`, then I will try again."), and no `requestState`. The client
calls the tool again once the person is done; if they connected, the call is
made. A retry that declined, or accepted and is still not connected, and a
client that cannot be asked, are refused with a sentence naming the same URL.
`describe_upstreams` says, for each of the person's own accounts, whether it
is `connected` and, when it is, `connected_as` — the provider account bound,
their own id there and never a donat identity — in one statement per
credential store, and gives `connect_url` where they connect it themselves; the panel's Servers screen offers the same
actions.

**A call that waits for approval** (amended 2026-11-30 by
[[034-an-approved-call-to-a-company-mcp-server-is-sent-with-the-requesters-own-account]]):
an upstream held per person may declare `approval:`. The approved call is
sent with the account of the person who asked, never the approver's. A
requester who has not connected yet is told beside their request in
`list_my_calls` (`not_made`, naming `/connect/<upstream>` when they may
connect themselves), and the request waits again until they connect and it
is approved again.

## Why this is not the management API 041 refused

041's line is authority over the deployment reached through the request path.
A person's own token at a third party gives the engine no authority it did
not have: the person already holds that account, the role's `permissions:`
still decide which tools may be called, and the account only decides *who* the
call is made as there. What a stolen engine session could do through these
routes is bind the thief's account to the victim's calls — no more than the
stolen session already allows, and the state binding (issued to and returned
by the same signed-in person) keeps a third party from completing a flow
someone else started.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep connecting per person as an operator task | The feature does not scale past a handful of people; it is why URL mode exists |
| A route for every OAuth2 credential, connectors included | A deployment-held or connector credential is the deployment's identity; 041's reasoning stands for it |
| Name the person in the link (`?holder=…`) | A forwarded or guessed link would connect someone's account to someone else's calls |
| Accept the code over MCP (form-mode elicitation) | The token would pass through the client; MCP forbids sensitive data in form mode for this reason |
| A route that works without the engine's own login | The browser has no verified identity to bind the account to |

## Consequences

`connect: person` is the analyst's sentence "each person connects their own
Jira account" written down; without it, connecting stays an operator's task.
The engine gains two routes and a table of pending connections (state, sealed
verifier, holder, expiry), swept as they expire. The acceptance test that no
route accepts a credential keeps holding for every deployment that does not
declare `connect: person`, and a new one proves the two routes write only the
signed-in person's row.

**Extended by** [[../../declarative-saas/decisions/102-a-process-calls-an-outside-app-with-the-account-of-the-person-who-started-it]]
(2026-11-30): the same routes serve a connector instance declared
`holder: person, connect: person`, under its own name, landing on the panel's
Connections screen (`/agent/connections`) instead of Servers.
