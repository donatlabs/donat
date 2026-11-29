---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A device without a browser is connected with a code

Extends [[decisions/018-an-mcp-client-is-handed-a-session-a-person-approved]]
and [[decisions/020-a-connected-application-is-a-row-the-person-can-end]]. The
user code and its handling are PORT-2026-022, from the reference in register
entry `LITELLM-AUTH`.

## Context

018's flow needs a browser on the same machine as the client: the code comes
back to an address the client listens on. An agent on a server, a command-line
tool over SSH, a CI runner have no such browser, and the only way to give one
a session was to copy a token by hand.

## Decision

**The device authorization grant, RFC 8628.** A client registered for
`urn:ietf:params:oauth:grant-type:device_code` — which may then have no
redirect address at all, and can never use `/oauth/authorize` — asks
`POST /oauth/device_authorization` for a pair: a device code it keeps (stored
only as a hash) and a user code it shows, `XXXX-XXXX` from an alphabet without
look-alikes. The person opens the panel's `/device` on any device where they
are signed in, sees which application asks, and allows or denies
(`GET`/`POST /oauth/device`, the person at their own browser only, exactly as
the consent screen). The client polls the token endpoint and is told
`authorization_pending`, `slow_down`, `access_denied` or `expired_token`
until it gets what the consent screen would have given it: a connection, a
refresh token and an application session. The code lives ten minutes and is
used once; starting is limited per address, guessing user codes is limited per
address, and an honest device's polling is not counted as guessing.

## Alternatives

| Option | Why Not |
|--------|---------|
| The reference's own start/poll endpoints | MCP clients and command-line tools already speak RFC 8628; a private protocol would need a private client. |
| Personal tokens pasted into the client | That is what this replaces for interactive use; unattended programs get access keys (a separate decision). |
| Let the same consent screen accept a typed code | The consent screen is reached by a redirect carrying the request; a device has no redirect to carry. |

## Consequences

An agent anywhere can be connected by its person in a few seconds, and the
connection is the same row, with the same ending, as any other. The panel needs
the `/device` page.

What we pay: one more table and a polling client per pending sign-in; a
device-only client is a registration with no address to check, which is why it
is refused at the authorization endpoint and only gets codes a signed-in person
approved.
