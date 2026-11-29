---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A deployment may admit only named clients, and keeps a journal of sign-ins

Extends [[decisions/018-an-mcp-client-is-handed-a-session-a-person-approved]],
[[decisions/020-a-connected-application-is-a-row-the-person-can-end]],
[[decisions/022-a-device-without-a-browser-is-connected-with-a-code]] and
[[decisions/023-a-program-acts-through-an-access-key-that-is-still-a-signed-session]].
Both follow behaviour of the reference in register entry `LITELLM-AUTH` (a
client allowlist on its MCP gateway; an audit log); no code was translated.

## Context

Dynamic registration is open to anybody — the MCP authorization flow needs it
— and 018 made that safe because registering grants nothing. Some deployments
still want to say "our people connect Claude Code and Cursor, nothing else",
so that a look-alike client never gets as far as a consent screen a hurried
person clicks through. And nothing recorded who signed in, who failed, who
connected what or issued which key: the only trace was the server log, which
a deployment's operators cannot query and its permissions cannot scope.

## Decision

**`DONAT_AUTH_ALLOWED_CLIENTS` names the clients a deployment admits.** Each
entry is the start of an address a client may be answered at, or the word
`device` for code sign-in. Addresses are compared part by part — scheme and
host exactly, port where named, path at a `/` boundary after normalisation —
so `https://claude.ai` admits no `claude.ai.evil.com`. Unset, registration is
open as before. Set, it is checked at registration and again at every use
(the authorization endpoint, the consent screen's description and decision,
device authorization, the device page, and the token endpoint for a code, a
device poll and a refresh alike), so a client registered before the list
existed is refused afterwards, in place, and stops renewing. A connection
that already exists is not deleted by changing the list, but it cannot renew:
the session it holds lives out its hour, and then it is over.

**`donat.auth_event` is a journal of sign-ins, a table under ordinary
permissions.** The engine appends one row per sign-in, failed sign-in (with
the address typed and why), restricted sign-in, password change, sign-out
everywhere, recovery link actually recorded, invitation accepted, connection
made, ended or revoked, device approved or denied, key issued, rotated or
revoked — never per request or per token refresh, and never a password,
token, code or key. Writes are best-effort and off the request's path: a
journal that cannot be written fails nothing. What anybody can cause is
journaled a bounded number of times: a sign-in refused for its credentials at
most twenty times a window per client network, and a throttled attempt once a
window per address typed and client, at most ten per network — where a
network is an IPv4 address or an IPv6 /64, because an IPv6 client picks any
address of its /64 — since a journal that wrote a row per refusal would hand
anybody a way to fill a table. What was typed into the address field is kept
only if it is shaped like an address; anything else (a password typed in the
wrong field) is recorded as "not an address". A deployment reads it the way
it reads anything: the default stack tracks it read-only for `operator`, with
a test beside it proving nobody else sees it.

## Alternatives

| Option | Why Not |
|--------|---------|
| Allowlist by client name | Anybody registers any name; the address a code is sent to is the only thing a client cannot fake. |
| Allowlist checked only at registration | A list added later would not reach clients already registered. |
| Journal in the server log only | Not queryable by a deployment and not scoped by permissions. |
| An audit API | A management API by another name; a tracked table already has filters, permissions and the panel. |
| Write the journal in the request's transaction | A journal outage would fail sign-ins; the request is what matters. |

## Consequences

A deployment can restrict MCP clients with one variable and answer "who signed
in, from where, and what did they connect" with a query its operator role may
run.

What we pay: the journal grows without a sweep (a deployment that needs a
retention declares one); self-registration, the deploy-time commands and
refused single sign-ons are not journaled yet; and a client allowlist changed
after the fact ends a connection already made only when its session next
expires, up to an hour later.
