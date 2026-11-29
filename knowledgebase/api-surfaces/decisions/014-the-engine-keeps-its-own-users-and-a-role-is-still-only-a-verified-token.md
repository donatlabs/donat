---
type: decision
status: accepted
date: 2026-11-28
features:
  - "[[api-surfaces]]"
---

# The engine keeps its own users, and a role is still only a verified token

Supersedes [[decisions/010-donat-does-not-own-identity]],
[[platform/decisions/002-the-login-screen-is-ours-the-login-protocol-is-the-providers]],
[[platform/decisions/003-the-identity-adapter-ships-in-the-binary-and-grants-nothing]] and
[[platform/decisions/004-the-account-screens-act-as-the-person-the-identity-screens-act-as-the-deployment]].
Narrows, and does not reverse,
[[decisions/013-a-role-is-established-by-a-verified-token-or-a-hook-and-by-nothing-else]].

## Context

[[decisions/010-donat-does-not-own-identity]] refused a user store on one
premise: donat is an internal component behind a mesh, and authentication
happens in front of it. Its last paragraph named the condition under which it
should be reopened — a deployment shape where no second process can exist.

The product moved to that shape. donat is now meant to be handed to an agent
first: it ships an MCP server, and an agent pointed at a fresh deployment has
to be able to let a person in without anybody deploying, configuring and
operating an identity provider beside the engine. "Bring your own IdP, map its
claims" is two products to run before the first tool call.

What 010 bought had also grown expensive. To make the first screen of the
product look like the product, the repository had acquired a reverse proxy for
one provider's login API, a port of that provider's login protocol into the
panel (its proof of work, its passkey ceremony, its reset and terms flows), a
built-in adapter for its admin API, and a compose service whose configuration
was the least obvious file in the deployment. Each was defensible; together
they were an identity product assembled out of somebody else's.

The reference for what "its own sign-in" should contain is the LiteLLM proxy
(`github.com/BerriAI/litellm`), which solves the same problem for the same
kind of caller: a gateway that keeps its own users, lets them in by password or
through Google, Microsoft or any OIDC provider, and issues its own session. The
owner's decision is to reproduce that behaviour in Rust rather than design a
second one. What it does, read from its source, is in
[[research-sso-reference-behaviour]].

Four things in the reference do not survive contact with this repository, and
they are the reason this is a decision rather than a translation:

- **Its root of trust is a master key.** `LITELLM_MASTER_KEY` signs every UI
  session, is accepted as a password, and is itself a request credential with
  every permission. That is the shared secret
  [[decisions/013-a-role-is-established-by-a-verified-token-or-a-hook-and-by-nothing-else]]
  deleted, and the change gate rejects its local spellings mechanically.
- **Its roles are its own** (`proxy_admin`, `internal_user`, …) and the first
  of them bypasses every check. This engine has no role that is not declared in
  a deployment's metadata, and none that bypasses a permission.
- **Part of it is not ours to copy.** Everything under `litellm/enterprise/` is
  under a commercial license. The rest is MIT.
- **Its sign-in is weaker than the login this engine already had.** Read
  closely (§12.2 of the research note), it sends no `state` for two of its
  three providers, verifies no token it reads an identity or a role from,
  links accounts by a mutable display name by default, and issues a session
  even when the user row could not be written.

## Decision

**The engine keeps users, and signs them in itself.** A person is a row in
`donat.auth_user`, an engine catalog table shipped as a migration like every
other. They sign in with a password (`/auth/login`), by registering where a
deployment opens that (`/auth/signup`), by accepting an invitation
(`/auth/invitation/{id}`), or through single sign-on (`/sso/login`,
`/sso/callback`) with Google, Microsoft Entra or any OpenID Connect provider.
All of it is `crates/server/src/auth/`, turned on by `DONAT_AUTH_SESSION_KEY`.

**The engine issues its own session, and that session is verified like any
other token.** A sign-in mints a short-lived HS256 JWT for the row and writes
it to an `HttpOnly` cookie; the same token works as a bearer. Every request
still resolves its session in `gql::resolve_session`, and the token is checked
by `crate::jwt` under a configuration derived from the signing key — the same
code that verifies a token any other issuer signed. So the sentence in the
BLOCKING RULE stands unchanged: *a role is established by a verified JWT or an
authentication hook, and by nothing else.* What changed is who may have signed
the JWT.

**Which verifier a token goes to is decided by the token.** A token that names
this deployment as its issuer is the engine's own to verify, before the
authentication hook and before `DONAT_GRAPHQL_JWT_SECRET`; anything else goes
where it always went. So the engine's login coexists with an outside issuer's
tokens and with a hook, and the order they are evaluated in decides nothing. A
token that claims to be ours and is not — forged, expired, ended — is refused
there; it never falls through to become an anonymous request.

**A session ends when its row stops agreeing with it.** The engine holds the
row a session was issued for, so on every request it checks that the row still
exists, is not blocked, still holds the role and tenant the session names, and
has not had its sessions ended since (a password change moves that moment
forward). The answer is remembered for a few seconds per replica, which is how
long a block takes to bite.

**What is not reproduced, and stays refused:**

- **No master key.** Sessions are signed with a key that is only ever a
  signing key: it is never compared against anything a request carries, it is
  not a password, and holding it over HTTP grants nothing because there is no
  header to present it in.
- **No built-in role and no bypass.** The role a session is issued for is
  always one the deployment's metadata declares, read from the snapshot
  serving at the moment of the sign-in. A provider's role claim, or its groups
  through a declared mapping, is taken only when it names one of them; a name
  nothing declares is skipped, never trusted. A sign-in that resolves to no
  role is refused and writes nothing. A session carries exactly one role, so
  there is nothing for `X-Donat-Role` to select.
- **No management API.** Listing, inviting, changing and blocking people is
  not a new surface: `donat.auth_user` and `donat.auth_invitation` are tables,
  and whoever may read or write them is an ordinary per-role permission
  ([[platform/decisions/001-the-admin-panel-is-a-role-rendered-not-a-surface-the-engine-grows]]).
  The first person, whom nobody can invite, is created by the deploy-time
  `donat auth user` / `invite` / `set-password` commands — the same bargain as
  `donat connector authorize`
  ([[declarative-saas/decisions/041-a-credential-the-engine-writes-is-still-not-an-admin-api]]):
  whoever already holds the database, and no request.
- **No license gate, and nothing from `litellm/enterprise/`.** The five-user
  SSO limit is a commercial control of theirs, not behaviour; the MIT sources
  are the only ones read.

What is taken from the reference is its **behaviour**: which facts a
deployment configures, how a provider's answer becomes an identity, admission
by email domain and group, the order a user row is looked for in and when an
invited row is linked, how a role or group claim becomes a role, invitations as
a row whose id is the link, a salted password hash, throttled failures. The
names are this engine's own, and no source file, identifier, comment or error
message names the reference. Nothing was copied or translated from its files,
so it is recorded the way every behaviour reference is — entry `LITELLM-SSO`
in `knowledgebase/declarative-saas/reference-porting-register.md`.

**Where the reference is weak, this engine keeps its own rule.** Each of these
is a deliberate difference, held by a test:

| The reference | This engine |
|---|---|
| `state` absent for two providers, optional for the third; PKCE opt-in and silently dropped on a cache miss | `state` and PKCE S256 on every run, for every provider, with no switch |
| The user id defaults to `preferred_username`, then falls back to the concatenated name, then to the email | The id is `sub` (the directory object id for Microsoft) unless a deployment names another claim, and an answer without it identifies nobody |
| Allowed email domains are skipped when the provider sends no address; entries compared verbatim | With a restriction configured, no address is a refusal; entries are trimmed and lower-cased |
| A lookup or insert failure is logged and a session is issued anyway | A sign-in that could not be recorded did not happen: no row, no session |
| A row matched by `user_id` is used even when it is linked to a different provider identity | A linked row answers only for the identity it is linked to |
| An account is linked by email whenever the provider does not say the address is unverified | The same for an invitation nobody has taken up. An account that already signs in with a password is linked only when the provider positively says it verified the address, and a row whose own address nobody verified (a self-registered one) is never linked — nor adopted by `donat auth user` |
| A provider identity is its id; two providers issuing one id are one user | An identity is the provider and the id (`sso_provider`, `sso_user_id`) |
| A role the provider gave is written to the user and stays after the provider stops giving it | The row remembers what the provider last resolved (`sso_role`); a role equal to it is the provider's and goes when the provider stops saying it, while a role somebody assigned here stands |
| A role claim named `role` is read by default | A generic provider's role claim is read only when a deployment names it |
| Provider endpoints may be plain HTTP | `https`, or `http` on this machine only: the transport is the reason an unverified id token is believed |
| Allowed domains admit an address the provider says is unverified | With a restriction, an address the provider disowns is refused, for every provider |
| Any of its role names is accepted from the provider | Only a role the metadata declares; anything else is skipped |
| A directory lookup that fails counts as "no groups" | A sign-in whose role or admission depends on groups is refused when they cannot be read |
| The session cookie is readable by scripts and carries an API key | `HttpOnly`, and the token grants nothing beyond the one role it names |
| A session lives until it expires | A session ends when its row is blocked, changed or deleted — an open subscription with it |
| Accepting an invitation sets a password and nothing else | It also ends the account's sessions and withdraws its other open invitations |
| Ten failures on an address lock the account for everybody | Attempts are counted per address *and client*, with wider limits per address and per client, so the owner is not the one stopped; counted on admission, so parallel guesses do not slip through |
| The env password is the master key | There is no built-in account; the first person is a row |

**The provider-token login is removed.** `DONAT_OIDC`, `/auth/login` and
`/auth/callback` as a relying party that carried a provider's token to the
cookie, the `/auth/v1` proxy, the built-in identity admin fields and the
panel's port of the provider's protocol are gone, with the compose service
they existed for. What remains for a deployment that has an issuer of its own
is what was always there: `DONAT_GRAPHQL_JWT_SECRET` and the authentication
hook. A browser signing in *through* such a provider is single sign-on now —
the provider vouches, the engine issues.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep 010: an OAuth facade in front of an external provider, no users here | It was the recommendation before the product moved, and it still needs a second product running before the first sign-in. It also leaves roles wherever the provider keeps them, which is exactly what a deployment handed to an agent cannot configure from a sentence. |
| Keep both logins and let a deployment choose | Two ways to write the same cookie, and the question "which one signed this session" answered by configuration order. The old one's only remaining purpose was roles that live in a provider's token, which single sign-on with a role claim now covers. |
| Port the master key as it is | It is a request credential that outranks every permission. Re-introducing it would undo 013 to save one environment variable. |
| Port the reference's role names and map them onto ours | A second vocabulary of roles beside the metadata's, one of which means "everything". The engine already has a role model; sign-in has to land in it. |
| Several roles per person, selected by `X-Donat-Role` | It is what an outside token can carry, and it is one more thing a row has to get right. One role keeps "what may this person do" a single column an operator can read; a person who needs two is two rows or one inherited role. Revisit if that proves wrong in use. |
| A user-management HTTP API (`/user/new`, `/user/block`, …) | The shape the no-admin-role rule exists to prevent: an endpoint whose caller must be trusted with everybody. A table under a permission says who that is in the place every other permission is written. |
| Argon2 or scrypt for passwords | A new dependency for a hash the library this engine already links can do acceptably. PBKDF2-HMAC-SHA256 at 600 000 iterations is OWASP's stated floor; the stored value carries its scheme and count, so moving to a memory-hard function later is a new scheme beside the old, not a migration. |
| Ask the database on every request, with no cache | A block that bites instantly, for one more query per request. A few seconds is a fair price; the number is one constant. |
| Sessions as rows, looked up by an opaque id | Then every request needs the row to learn the role at all, and a token cannot be verified by the code that verifies everybody else's. A signed token plus a liveness check gets revocation without a second session mechanism. |
| Embed a ready identity server in the binary | Rejected in 010 for reasons that have not changed: unpublished server crates, a second web framework, a permanent fork. |

## Consequences

A fresh deployment lets a person in with nothing else running: two variables,
one migration, one command for the first user. Users are rows, so everything
this engine already does to rows — permissions, tenancy, the panel — applies
to them without a new mechanism. The panel lost three thousand lines of
somebody else's protocol, and the default deployment lost a service.

What we pay:

- **The threat model in `security-audit.md` is no longer accurate.** The
  engine now accepts passwords and mints tokens, so it owns what 010 listed as
  the cost of doing so. What exists: a salted, iterated hash; identical,
  constant-time-shaped answers for every failed login; throttling per address
  and per peer; sessions that end with their row; "sign out everywhere"; and
  a recovery link for a forgotten password (below). What does not, by
  decision rather than by omission: a second factor, passkeys, lockout that
  survives a restart, signing-key rotation without signing everybody out. The
  behaviour this login was modelled on has no second factor either; a
  deployment that needs one signs people in through a provider that has it,
  and switches the password off (`DONAT_AUTH_PASSWORD=false`). Adding one here
  is its own decision, with its own enrolment, recovery and lock-out story.
- **Recovery is recorded, not sent.** `DONAT_AUTH_RECOVERY=true` opens
  `POST /auth/recovery`, which answers `204` whatever the address is and, for
  a row that signs in with a password, records an invitation with
  `purpose = 'recovery'` that lasts an hour. The engine has no mailer and does
  not grow one: the row — which carries the address, written by the table's
  own trigger — is the event, and the deployment's event trigger on
  `donat.auth_invitation` delivers it. Off by default, because an engine that
  recorded links nobody sends would be promising mail that never comes.
  Anybody can ask about anybody's address, so what a stranger can do with
  that is bounded where every replica agrees, in the table: asking changes
  nothing about the account (only accepting a link ends its sessions); nothing
  is recorded within five minutes of the last link, nor past five in a day;
  and a later request never withdraws a link already sent. The answer is
  given before anything is looked up, so it takes as long, and fails as
  rarely, for an account as for nobody. A link is good only while the row
  still has the address it was made for. With recovery on, *reading*
  `donat.auth_invitation` is enough to take any account with a password —
  anybody can cause the link to be made — which is one more reason that table
  is granted to nobody a deployment would not trust with all of its users.
  Without recovery, somebody locked out is sent a new invitation by whoever
  manages people, which is the same right by another hand.
- **The throttle and the liveness cache are per replica and in memory.** Ten
  replicas admit ten times the guesses, and a block takes a few seconds to
  reach each. Both are bounded and stated; neither is a lockout. Behind a
  reverse proxy the throttle needs `DONAT_AUTH_CLIENT_IP_HEADER` to tell
  clients apart at all.
- **Signing out forgets a cookie, not a token.** A session copied out as a
  bearer — or forwarded to an action's handler by `forward_client_headers` —
  is honoured until it expires or its row changes. Ending it everywhere is
  `POST /auth/logout/everywhere` ("Sign out everywhere" on the account
  screen), which moves `sessions_valid_after` for the caller's own row — from
  the person at their own browser only: not a bearer, not a session an
  application was handed (018), not a page on another site — or a password
  change.
- **Registration tells a stranger whether an address has an account**
  (`email_taken`), which the login is careful not to. Without email
  verification there is nothing else to answer, and an open registration is
  already a statement that accounts are not secret.
- **A block is per row.** Somebody blocked under one provider who signs in
  through a second is a new row, under whatever a new row gets. A deployment
  that grants a default role and runs several providers should know that.
- **Open registration cannot prove an address.** A self-registered row is
  marked unverified and is never linked to a single sign-on by address, which
  closes the account-capture this would otherwise open — and means such a
  person who later signs in through a provider is a second row.
- **Whoever may write `user_role`, or insert into `auth_invitation` and read
  it, holds every account.** That was true of the provider's admin API too;
  here it is an ordinary permission, which makes it easy to grant too widely.
  The skill and the shipped metadata say so in the place the grant is written,
  and the tests beside those tables hold what they refuse.
- **A second source of truth for behaviour.** "What the reference does" is
  part of this engine's contract for sign-in. A deliberate difference is in
  the table above and has a test.
- **Three accepted decisions are superseded at once**, and a deployment
  configured for the removed login does not start: `DONAT_OIDC*` is no longer
  read. That is a breaking change, made before a release that promised
  otherwise.
