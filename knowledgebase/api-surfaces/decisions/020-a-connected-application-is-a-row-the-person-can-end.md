---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A connected application is a row the person can end

Follows [[decisions/018-an-mcp-client-is-handed-a-session-a-person-approved]],
which named its own gap: "there is no list of connected applications to revoke
one from; ending them is ending the person's sessions". Number 019 is reserved
by a decision on another branch.

## Context

Under 018 an approval left no row of its own. A connected application was
whatever refresh token it held last, and its sessions were ordinary signed
tokens with nothing to check them against but the person's row. So the only
ways to end one were to end them all — "sign out everywhere", a password
change, blocking the person — and an application could not sign itself out at
all: a client that wanted to log out simply forgot its token, which left the
refresh token valid for thirty days.

The behaviour reference (register entry `LITELLM-AUTH`) has the same chain of
rotating refresh tokens and an RFC 7009 revocation endpoint that ends the
chain whole. It also made one decision explicit that we had made by accident:
a replayed refresh token refuses only itself and does not end the chain,
because two windows of one desktop client share a stored token and the one
that renews second presents what the first already rotated. Ending the chain
on replay — what the OAuth security BCP suggests — would sign the person out
of every window of the client they use most.

## Decision

**An approval is a row, `donat.auth_grant`.** It names the application, the
person, the role they held, the address the code was sent to and the session
that approved. Every refresh token in its line names it, and so does every
session issued under it — a `grant_id` claim beside the `client_id` claim 018
added. Deleting the row ends the connection whole: its refresh tokens cascade,
and the sessions it issued are refused from the next request on, because a
session carrying `grant_id` is checked against the row the way every session
is checked against its person (the same few-seconds memory per replica, and
none on the replica that ended it).

**Three things end a connection.** The application, handing back its refresh
token or its access token at `POST /oauth/revoke` (RFC 7009): unknown and
foreign tokens answer `200` so the endpoint is no oracle, an unknown client
answers `401 invalid_client`, and the server metadata names the endpoint. The
person, from their account: `GET /auth/applications` lists their connections
— the name the application gave, where its answers go, when it was connected
and last renewed — and `DELETE /auth/applications/{id}` ends one; both take
the person at their own browser only, never a session an application holds.
And the person's row changing, through the trigger 018 already had.

**A replay refuses only itself.** A used refresh token is not found and
answers `invalid_grant`; the chain lives on. Only a revocation ends it.

**A connection is written only while its approval still stands.** The grant
is inserted by a statement that locks the person's row and finds it not
blocked, in the role approved, and with no sessions ended since the approving
session was issued — so a password change committed between the token
endpoint's read and its write refuses the connection, rather than being
outlived by a row its trigger ran too early to delete. A session naming an
application and no connection (the shape before this decision) is refused.
A client is handed refresh tokens only if it registered for `refresh_token`,
and uses only the grants it registered for (`unauthorized_client`).
Revocation is bounded per client address like every OAuth route.

**A connection nothing can renew is gone.** One with no live refresh token,
last used more than thirty days ago, is swept when the person's list is read
or another connection of theirs is recorded, and is never listed.

**An application's session lives an hour.** A browser keeps its day
(`DONAT_AUTH_SESSION_DURATION`); a session handed to an application defaults
to one hour (`DONAT_AUTH_APPLICATION_SESSION_DURATION`). An application
renews with its refresh token without asking anybody, so a short session costs
it nothing and makes a token copied out of it worth an hour.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep connections implicit, revoke by deleting refresh tokens | The sessions already issued would live until they expire, and there would still be nothing to list. |
| End the chain when a used refresh token is replayed | Signs the person out of every window of a desktop client that shares one stored token; the reference made the same call for the same reason. |
| Opaque access tokens looked up on every request | A second session mechanism beside the signed one; the `grant_id` claim gets revocation at the price of one cached lookup, like the person's row. |
| Let an application list or end the person's other connections | An application does not get to read or change which others its person trusts; the list is the person's, from their browser. |

## Consequences

A person can see what they connected and end one application without
signing out of everything, and a client can log out properly. The panel needs
an account section for the list (`/auth/applications`), which the engine
serves and the panel renders.

What we pay: one more table, and one more cached lookup for every request a
connected application makes. The migration drops refresh tokens issued before
it — they carry no connection — so every application connected before it
signs its person in once more.
