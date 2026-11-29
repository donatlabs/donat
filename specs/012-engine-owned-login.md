# 012 — The engine's own login: users, password, single sign-on, sessions

Status: implemented on branch `feature/mcp-first`. Decision:
`knowledgebase/api-surfaces/decisions/014-*`. Reference behaviour:
`knowledgebase/api-surfaces/research-sso-reference-behaviour.md`.

Goal (owner, 2026-11-28): finish single sign-on and the engine's own login,
including the panel's screens, and remove the previous login machinery (the
external identity provider integration and the provider-token login).

## Target state

One module, `crates/server/src/auth/`, owns sign-in. The engine keeps users in
`donat.auth_user`, lets them in by password or single sign-on, and issues its
own session (HS256 JWT in an `HttpOnly` cookie, also accepted as a bearer).

What stays untouched: `DONAT_GRAPHQL_JWT_SECRET` (an outside issuer's tokens),
`DONAT_GRAPHQL_AUTH_HOOK`, `DONAT_GRAPHQL_UNAUTHORIZED_ROLE`. They coexist with
the engine's login: a token whose `iss` is this deployment is verified as the
engine's own; anything else goes to the hook / outside-issuer path as before.

What is removed: `DONAT_OIDC*` and `/auth/login` + `/auth/callback` (provider
token into the cookie), `/auth/v1/*` proxy (`idp_proxy.rs`), the built-in
identity admin fields (`idp_admin.rs`, `idp_admin.yaml`), the panel's
provider-protocol screens (`apps/ui/src/idp`, `pages/idp-*`, `pages/account`),
the Rauthy service in the compose files and its bootstrap.

## Configuration

| Variable | Meaning |
|---|---|
| `DONAT_AUTH_PUBLIC_URL` | origin a browser uses; issuer of sessions; `<url>/sso/callback` is the redirect URI |
| `DONAT_AUTH_SESSION_KEY` | ≥32 bytes; signs sessions; **setting it is what turns the login on** |
| `DONAT_AUTH_SESSION_DURATION` | `24h` default; `60s`..`30d` |
| `DONAT_AUTH_PASSWORD` | `true`/`false`; password login. Default: on when no SSO provider is configured, off otherwise |
| `DONAT_AUTH_PASSWORD_MIN_LENGTH` | default 8 |
| `DONAT_AUTH_SIGNUP_ROLE` | set → `/auth/signup` is open and new accounts get this role |
| `DONAT_AUTH_CLIENT_IP_HEADER` | header a trusted proxy writes the client address to (last value used); attempts are throttled per client |
| `DONAT_SSO_ALLOWED_EMAIL_DOMAINS` | comma list; single sign-on only — a typed address at signup proves nothing |
| `DONAT_SSO_DEFAULT_ROLE` | role for an SSO user nothing else names a role for |
| `DONAT_SSO_ROLE_MAPPINGS` | JSON `{group_claim, default_role?, roles:{role:[groups]}}` |
| `DONAT_SSO_REQUIRED_GROUP` | only members of this group (read from `group_claim`) may sign in |
| `DONAT_SSO_GENERIC_*` | `CLIENT_ID`, `CLIENT_SECRET`, `AUTHORIZATION_ENDPOINT`, `TOKEN_ENDPOINT`, `USERINFO_ENDPOINT` (https, or http on localhost), `SCOPE`, `INCLUDE_CLIENT_ID`, `DISPLAY_NAME` (button label), `USER_{ID,EMAIL,DISPLAY_NAME,FIRST_NAME,LAST_NAME}_ATTRIBUTE`, `USER_ROLE_ATTRIBUTE` (opt-in) |
| `DONAT_SSO_GOOGLE_*` | `CLIENT_ID`, `CLIENT_SECRET` (+ endpoint overrides for a stand) |
| `DONAT_SSO_MICROSOFT_*` | `CLIENT_ID`, `CLIENT_SECRET`, `TENANT` (+ endpoint overrides) |

Several providers may be configured at once; the login page shows a button for
each.

## HTTP surface

| Route | |
|---|---|
| `GET /auth/providers` | `{password, signup, sso:[{id,name}]}` — what a login page offers |
| `POST /auth/login` | `{email, password}` → 204 + session cookie; 401 otherwise; 429 when throttled |
| `POST /auth/signup` | `{email, password, name?}` → 204 + cookie; 404 when signup is off |
| `GET /auth/invitation/{id}` | `{email}` for an open invitation; 404 otherwise |
| `POST /auth/invitation/{id}` | `{password, name?}` → sets the password, accepts, signs in |
| `POST /auth/password` | `{current_password, new_password}` for the signed-in user; ends other sessions |
| `GET /auth/session` | who this request is (unchanged shape: `authenticated`, `role`, `roles`, `tenant`) + `user` for an engine session |
| `GET|POST /auth/logout` | clears the cookie |
| `POST /auth/logout/everywhere` | ends every session of the caller's row — the person at their own browser only: no bearer, no session handed to an application, same origin |
| `POST /auth/recovery` `{email}` | when `DONAT_AUTH_RECOVERY=true`: always `204`, answered before anything is looked up; records a `purpose='recovery'` invitation (1 hour) for a row with a password, at most one per five minutes and five a day |
| `GET /sso/login?provider=&redirect=` | starts a run (state + PKCE, always) |
| `GET /sso/callback` | provider → user row → session |

JSON POST routes require `Content-Type: application/json`.

## Data

`donat.auth_user`: `user_id` pk, (`sso_provider`, `sso_user_id`) unique, `sso_role`, `user_email`,
`user_alias`, `user_role`, `tenant_id`, `password_hash`, `email_verified`
(false for a self-registered row: never linked to an SSO identity by email),
`blocked`, `sessions_valid_after`, `metadata`, timestamps. A refused single
sign-on sends the browser to the panel's `/login?error=<code>`.

`donat.auth_invitation`: `id` uuid pk, `user_id` fk, `purpose`
(`invitation` | `recovery`), `email` (the row's address, written by a trigger
so the row is the whole message for whatever delivers it), `expires_at`,
`accepted_at`, `created_at`. The engine sends no mail: a deployment's event
trigger on this table delivers the link.

Neither has a management API. A deployment tracks them and grants a role
permissions, or uses the deploy-time CLI:

- `donat auth user --email … --role … [--user-id …] [--tenant …]` → creates or finds the row (idempotent)
- `donat auth invite --email … --role … [--user-id …] [--tenant …]` → the same, plus a one-time invitation link
- `donat auth set-password --email …` (password on stdin)

## Sessions

Claims: `iss` (public URL), `sub` (user_id), `iat`, `exp`, `email`, and under
`https://donat.io/jwt/claims`: allowed roles `[role]`, default role, user id,
and the tenancy variable when the row has a tenant.

Every request carrying an engine session is checked against the row (cached a
few seconds): the row exists, is not blocked, still holds the role (and
tenant) the session names, and `iat >= sessions_valid_after`. Otherwise the
token is refused like any invalid token.

## Passwords

PBKDF2-HMAC-SHA256 via `ring`, 600 000 iterations, 16-byte salt, stored as
`pbkdf2-sha256$<iterations>$<salt b64>$<hash b64>`. Failed logins are
throttled per address and per peer in memory (10 in 15 minutes).

## Slices

1. [x] Generic OIDC SSO → user row → session (`sso_login` conformance).
2. [x] `auth` module: configuration, several providers, sessions verified by
   issuer with a liveness check, tenant on the row.
3. [x] Password login, signup, invitations, change password, throttle, CLI
   (`auth_login` conformance).
4. [x] Google and Microsoft providers; roles from the access token; required
   group.
5. [x] Removed `oidc.rs` login, `idp_proxy`, `idp_admin`; `DONAT_OIDC*` refused
   at boot by name.
6. [x] Panel: login, signup, invitation, account, people screens; provider
   screens removed.
7. [x] Compose files, petshop example, skills, ADRs, CLAUDE.md.
8. [x] Full verification + one independent review of the whole range.

## MCP clients (ADR api-surfaces/018)

Where the login is on and MCP is served, the engine is the OAuth 2.1
authorization server for `/mcp` (`crates/server/src/auth/oauth.rs`):

| Route | |
|---|---|
| `POST /mcp` with no session | `401` + `WWW-Authenticate: Bearer resource_metadata="…"` |
| `GET /.well-known/oauth-protected-resource[/mcp]` | RFC 9728 |
| `GET /.well-known/oauth-authorization-server` | RFC 8414 |
| `POST /oauth/register` | RFC 7591, public clients, open, throttled |
| `GET /oauth/authorize` | checks client + redirect, hands the browser to the panel's `/connect`; issues nothing and never redirects to a client |
| `GET /oauth/client` | who is asking and the whole address the answer goes to, for the consent screen |
| `POST /oauth/authorize` | the person's answer (the person at their own browser: no bearer, no session handed to an application — those carry a signed `client_id` claim; JSON; same origin) → `{redirect_to}` |
| `POST /oauth/token` | `authorization_code` (+PKCE S256) or `refresh_token` → the person's session |

Tables: `donat.auth_client`, `donat.auth_code`, `donat.auth_refresh_token`
(codes and refresh tokens stored hashed, single-use). A grant carries
`session_issued_at`, the issue time of the session that approved it, down its
whole line of refresh tokens, and redeems nothing once that session has been
ended; a trigger on `donat.auth_user` also deletes a row's codes and refresh
tokens when it is blocked, changes role or tenant, or has its sessions ended.

9. [x] MCP authorization server, consent screen, second independent review
   (redirects before consent, cookie-only approval, grants ended with
   sessions, body and address bounds) with a regression case per finding.
10. [x] Sign out everywhere; password recovery recorded by the engine and
    delivered by a declared event trigger; panel `/recover`.
11. [x] Third independent review (an application's session presented as a
    cookie; a grant written after sessions ended; a forged sign-out; recovery
    as a mailbox flood and as an account oracle) with a regression case per
    finding.

## Not in this work

- A second factor and passkeys. This is a boundary, not a gap: the behaviour
  this login follows has neither, and a deployment that needs one signs
  people in through a provider that has it and turns the password off.
- Sending mail. Recovery and invitation links are rows; delivery is the
  deployment's event trigger.
- Several roles per person; scopes or per-application revocation for MCP
  clients; signing-key rotation without signing everybody out.
