---
type: decision
status: accepted
date: 2026-11-28
features:
  - "[[api-surfaces]]"
---

# An MCP client is handed a session a person approved

Follows
[[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]].
Numbers 015–017 were taken by decisions made on other branches meanwhile;
this one was written as 016 and renumbered when they met.

## Context

The engine serves MCP, and since 014 it signs people in itself. The two did
not meet. An MCP client — the thing an agent runs — cannot type a password
into a page and holds no cookie, so the only way it could act as a person was
for the person to copy a token out of a browser and paste it into the client's
configuration. `/mcp` answered an unauthenticated call with `200` and a
JSON-RPC error, which tells a client that the call failed and nothing about
what to do next.

[[decisions/007-explicit-mcp-publication-metadata]] declined OAuth support
with the words "a separate product decision", at a time when the engine issued
no tokens and so had nothing to be the authorization server *of*. That reason
is gone.

The MCP authorization specification describes what a client expects: `401`
with a pointer to protected-resource metadata (RFC 9728), an authorization
server it can discover (RFC 8414), dynamic client registration (RFC 7591), and
the authorization-code flow with PKCE. Most hosted identity providers cannot
be that server for an MCP client, because they do not let an unknown client
register itself.

## Decision

**The engine is the OAuth 2.1 authorization server for its own `/mcp`.** Where
the engine's login is on and MCP is served, `crates/server/src/auth/oauth.rs`
mounts discovery (`/.well-known/oauth-protected-resource`,
`/.well-known/oauth-authorization-server`), registration (`/oauth/register`),
authorization (`/oauth/authorize`) and the token endpoint (`/oauth/token`),
and `/mcp` answers a request nothing authenticates with `401` and a
`WWW-Authenticate` that names the first of them.

**What a client is handed is a session of the person's.** The access token is
minted by the same function as a browser session, verified by the same code,
for the one role the person's row holds, and ended by the same things. So
this adds a way to hand a session to an application and no second kind of
credential: an approved client can do exactly what the person can do, through
the permissions their role is granted, and nothing else. There are no scopes,
because a scope would be a second permission system beside the one that
already decides everything.

**A code is issued only by a person saying yes.** Registration is open — the
protocol requires it — so being registered means nothing: it is a name and a
set of addresses somebody claimed. `GET /oauth/authorize` issues nothing; it
checks the client and its address and hands the browser to the panel's
`/connect`. The code is issued by `POST /oauth/authorize`, from a screen that
shows who is asking and the whole address the answer will be sent to. Without
that screen, any page could send a signed-in person through
`/oauth/authorize` and collect a session at the far end.

**The approval is the person's browser on that screen, and nothing else.**
`POST /oauth/authorize` refuses a request that carries an `Authorization`
header at all — a bearer is what an application holds — and refuses a session
that was *handed to an application*, however it is presented. That second
rule is the one that holds: the token an application is given is a session
like any other, and sent as a cookie it would look exactly like the person's
browser. So the token endpoint signs one more claim into it, `client_id`, and
the two things only a person may do — allow an application, and end every
session of the account — take a session without it. It changes nothing about
what the session may read or write. Without it an approved application could
allow the next one, and turn one day's session into a chain with no person in
it. It takes JSON, which a page on another site cannot post
without asking, and refuses a request whose `Origin` or `Sec-Fetch-Site` says
it came from somewhere else — the same statement made twice, for a deployment
whose fronting layer adds permissive CORS. The panel's pages are served with
`frame-ancestors 'none'`, so the screen cannot be drawn under somebody's
cursor inside another page.

**Before the person has answered, the browser is sent nowhere.** The protocol
would report some refusals — a missing PKCE challenge, an unsupported response
type — by redirecting to the client's address. A client "checks out" here by
having registered itself, which anybody can do, so that would make
`/oauth/authorize` a way to send any browser to any address from this origin.
Every refusal before consent is shown in place. A request that names a
parameter twice is refused outright: the engine and the screen could each
believe a different one.

**Where a code may be sent is narrow.** `https` anywhere; plain `http` only to
the person's own machine; or an application's own scheme — a reverse-domain
name (`com.example.app:/callback`, RFC 8252 §7.1) or one of a short list of
editors that register a bare word. Not `mailto:`, `intent:` or any other
scheme the platform gives a meaning of its own; never a fragment or
credentials; at most five addresses of a thousand characters each. The address
is checked again when it is used, not only when it was registered.

**The rest is what keeps a code from being worth stealing.** PKCE (S256) is
mandatory and there are no client secrets, because a client on somebody's
machine cannot keep one. A code is sent only to an address the client
registered, compared exactly; it lives a minute, is stored as a hash, and is
deleted by the exchange that redeems it — including an exchange that fails,
so a code somebody tried and could not use is not left for a second try. A
refresh token is the same: hashed, single-use, replaced on every use, and it
re-reads the person's row each time, so one issued before the person was
blocked, given another role or signed out of everything redeems nothing.

**What somebody approved ends when their sessions do**, and that is held two
ways because either alone leaks. A grant carries `session_issued_at` — the
issue time of the session that approved it — from the code to every refresh
token that descends from it, and the token endpoint holds it against the
row's `sessions_valid_after` on every exchange: a grant is exactly as alive as
the session that gave it. The time the *row* was written would not do: an
exchange already under way writes its successor a moment after "sign out
everywhere", and that successor is a new row that descends from an ended
session. And a trigger on `donat.auth_user` deletes the row's codes and
refresh tokens in the transaction that blocks it, changes its role or tenant,
or moves `sessions_valid_after` — a password change, an accepted invitation
or recovery link, "sign out everywhere". It is a trigger because the row has
several writers (the sign-in routes, the deploy-time commands, whatever role a
deployment granted an update), and a rule each of them must remember is a rule
one of them forgets.

**Existing answers do not move.** The challenge is sent only where the
engine's login is on, and in exactly two cases: the request presents a
session *this engine issued* that is no longer honoured (`error="invalid_token"`),
or it presents nothing at all and nothing else is configured that could
answer it — no unauthorized role and no authentication hook. A hook is
entitled to recognise a caller by whatever it likes, so a deployment that has
one is never challenged for a request the hook might have answered, and no
hook is called to decide. A deployment whose callers bring another issuer's
tokens keeps the `200` + JSON-RPC error its fixtures assert, and one that
serves MCP to the unauthorized role keeps answering as that role.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep pasting a token into the client's configuration | It works, and it is what a deployment without the login still does. It is also a session copied by hand into a file, with no moment at which the person agreed to anything and nothing to revoke but the person. |
| Proxy the flow to an outside provider (the reference's approach) | It needs the outside provider, which 014 removed the need for, and it cannot work with a provider that does not allow dynamic registration. The engine is the issuer now; a proxy would be forwarding to itself. |
| Issue a different kind of token for applications — narrower, scoped | A scope is a second answer to "what may this caller do", beside the per-role permissions. The honest narrow token is a narrower *role*, and a person who wants an agent to do less signs it in as an account that holds one. |
| Auto-approve a registered client for a signed-in person | Registration is open, so that is "any website may collect any signed-in person's session". The consent screen is the whole defence. |
| Render the consent screen in the engine | The engine renders no pages; the panel does, on the same origin. A deployment without the panel has no login page either, and for it the pasted token remains. |
| Client secrets, or pre-registered clients only | An MCP client is installed by a person on their machine and has never heard of this deployment. Pre-registration is an operator task for every client anybody uses; a secret in a desktop app is not one. |
| Keep codes and clients in memory | A code is redeemed by a second request, which may reach another replica. |
| Answer `401` whenever a request is unauthenticated, in every deployment | It would change responses the conformance fixtures assert for deployments that have no authorization server to point at. |

## Consequences

An agent's client pointed at a deployment's `/mcp` signs a person in by
itself: it is refused, finds the server, registers, opens a browser, and the
person — signing in with a password or through single sign-on — allows it.
From the first sentence of the product direction, this is the part that was
missing.

What we pay:

- **Three more tables, and an endpoint anybody can write to.** Registration
  is throttled per client address (a hundred a quarter of an hour) and
  bounded in size — a 16 KB body, five addresses of a thousand characters, a
  two-hundred-character name, so a row is at most a few kilobytes — but
  registered clients are never swept, and a row says nothing about trust.
- **The throttle believes the address it is given.** Behind a proxy that is
  `DONAT_AUTH_CLIENT_IP_HEADER`: the last address on the last line of that
  header. A proxy that passes a client's own copy of the header through, or a
  second proxy that appends after the trusted one, makes every count
  meaningless — the header has to be written by the hop the engine trusts.
- **An approved application is as powerful as the person.** There is no
  per-application limit and no list of connected applications to revoke one
  from. Ending them is ending the person's sessions — "sign out everywhere"
  on the account screen (`POST /auth/logout/everywhere`), a password change —
  or blocking the row; all of them end every application at once. The access
  token already issued is refused as soon as a replica looks at the row
  again, which is at once on the replica that made the change and within the
  five seconds any other remembers a row for. A deployment that wants an
  agent to hold less gives it an account with a narrower role.
- **A person can be talked into approving.** The screen shows the address the
  answer goes to and says the name is only a claim; it cannot make anybody
  read it. This is the same risk every consent screen carries.
- **The flow needs the panel.** Consent is a page, and the engine serves none
  of its own.
- **No CORS.** The engine delegates it to whatever fronts it, as everywhere
  else; a browser-based MCP client on another origin needs that layer to allow
  the discovery, registration and token routes.
