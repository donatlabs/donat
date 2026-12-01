---
name: donat-authentication
description: Use when an application needs login, users, passwords, registration, invitations or single sign-on. donat signs people in itself - a password or a provider's word, a row per person, one declared role per session - and can also verify another issuer's tokens. Get the first user, the role and the user id right.
---

# Signing people in

Every request runs as a role, and a role comes from a **verified token** or an
**authentication hook** — never from a header, never from a secret. What is
left to decide is who issues the token.

| | The engine signs people in | Somebody else's tokens |
|---|---|---|
| Configure | `DONAT_AUTH_SESSION_KEY` + `DONAT_AUTH_PUBLIC_URL` | `DONAT_GRAPHQL_JWT_SECRET`, or `DONAT_GRAPHQL_AUTH_HOOK` |
| A person is | a row in `donat.auth_user` | an account somewhere else; nothing here |
| They sign in | with a password, or through Google / Microsoft / any OpenID Connect provider | wherever the issuer says |
| Roles come from | the person's row — **always one role the metadata declares** | the token's claims, through `claims_map` |
| Pick it when | nothing else should have to run beside the engine. This is the default | a service already issues tokens for these callers: another backend, a machine client, an identity provider you already run |

They are not exclusive. A deployment can sign its people in *and* accept
another issuer's tokens: the engine recognises its own sessions by the issuer
they name, and everything else goes where it always went.

**donat never stores a password** — only a salted hash, and for single sign-on
not even that.

## The engine signs people in

```sh
DONAT_AUTH_PUBLIC_URL=https://app.example.com     # the origin a browser uses
DONAT_AUTH_SESSION_KEY=<head -c 48 /dev/urandom | base64>
```

That is a working password login. The key is what turns it on, and it only
ever signs sessions: nothing a request carries is compared against it. Apply
the engine's own migrations (`donat migrate --migrations-dir
/usr/share/donat/migrations`) — `donat.auth_user` and `donat.auth_invitation`
are among them.

### The first person

Nobody can invite anybody until somebody can sign in, and there is no HTTP
route that creates a user — that would be a management API. The first person
is created at deploy time, from where the database already is:

```sh
donat auth user --email operator@example.com --role operator    # idempotent
printf '%s\n' "$PASSWORD" | donat auth set-password --email operator@example.com
```

A password set this way is one the operator knows, so the person must change it
at their first sign-in: the session they get can only change the password until
they do. For a stand that sets its own operator's password from `.env`, add
`--no-change-required`.

or, for a person rather than a stand, a link at which they choose their own
password:

```sh
donat auth invite --email ada@example.com --role staff
# invitation: https://app.example.com/invitation/0b5c2f0e-…
```

### Everybody after that

**Users are a table.** Track `donat.auth_user` and `donat.auth_invitation` in
the metadata and grant a role permissions on them; that role can then list,
invite, change and block people through GraphQL like any other rows. There is
no user-management API and no built-in administrator.

```yaml
# metadata/databases/default/tables/donat_auth_user.yaml
table: { name: auth_user, schema: donat }
select_permissions:
  - role: operator
    permission:
      columns: [user_id, user_email, user_alias, user_role, tenant_id, blocked, created_at]
      filter: {}
insert_permissions:
  - role: operator
    permission:
      columns: [user_id, user_email, user_alias, user_role, tenant_id]
      check: {}
update_permissions:
  - role: operator
    permission:
      columns: [user_alias, user_role, tenant_id, blocked]
      filter: {}
      check: {}
```

- **Never grant `password_hash`, in any permission.** No screen needs it.
- **Inviting is two inserts**: a row in `auth_user` (email + role), then a row
  in `auth_invitation` (`user_id`). The invitation's `id` is the link:
  `<public url>/invitation/<id>`. So **whoever can insert into and read
  `auth_invitation` can become anybody** — not only new people: an invitation
  for an existing account sets that account's password. Grant it as carefully
  as the users table itself. (Accepting one ends the account's sessions and
  withdraws its other open invitations, so it is at least never quiet.)
- **Bound it where there are tenants.** `filter: {}` on these tables is every
  person of every tenant. In a tenanted application, scope the permission to
  the operator's own tenant the way every other table's is.
- **Whoever can write `user_role` can make anybody anything.** That is what
  managing users means; say it out loud when you grant it.
- Blocking somebody, changing their role or tenant, or deleting the row ends
  the sessions they hold within a few seconds.

### Letting people register themselves

```sh
DONAT_AUTH_SIGNUP_ROLE=customer
```

opens `POST /auth/signup` and gives every new account that one role. Ask before
turning it on: it means **anybody on the internet becomes that role**, so it is
for a role you would give a stranger. Nothing checks that a registrant owns the
address they typed, so nothing can restrict registration to a domain either —
and an account somebody registered themselves is never linked to a single
sign-on by its address, nor adopted by `donat auth user`.

### Password rules

By default a password needs a minimum length (`DONAT_AUTH_PASSWORD_MIN_LENGTH`,
8) and nothing else — a long passphrase is what is worth allowing. When a
business says "passwords must have a capital letter and a number", that is
`DONAT_AUTH_PASSWORD_REQUIRE=uppercase,digit` (any of `uppercase`,
`lowercase`, `digit`, `special`). "No passwords that have leaked" is
`DONAT_AUTH_PASSWORD_BREACH_CHECK=true`: every password chosen is screened
against a public breach list, of which only the first five characters of its
hash leave the engine, and a password found breached at sign-in must be
changed. Screening fails open — if the list cannot be reached, nobody is
refused. Do not turn either on without the business asking.

### Somebody forgot their password

Without anything declared, somebody locked out is let back in the way they
were let in: **a new invitation** for their row. Accepting it chooses a new
password and ends every session they held.

To let people do it themselves:

```sh
DONAT_AUTH_RECOVERY=true
```

opens `POST /auth/recovery` and puts "Forgot your password?" on the sign-in
screen. The engine answers the same whatever the address is, and where an
account signs in with a password at it, **records a link and sends nothing**:
a row in `donat.auth_invitation` with `purpose = 'recovery'`, good for an
hour, accepted at the same `/invitation/<id>` an invitation is. Asking does
not sign anybody out; choosing the new password does. One account is recorded
at most one link every five minutes and five a day, whoever asks.

**Delivering the link is a declaration, not a service of the engine's.** The
row carries everything the message needs — `id` (the link is
`<public url>/invitation/<id>`), `email` (the address it is for, written by
the table itself), `purpose`, `expires_at` — so an event trigger on the table
hands it to whatever sends the deployment's mail:

```yaml
# metadata/databases/default/tables/donat_auth_invitation.yaml
event_triggers:
  - name: deliver_link
    definition:
      enable_manual: false
      insert: { columns: "*" }
    retry_conf: { num_retries: 3, interval_sec: 10, timeout_sec: 30 }
    webhook: "{{MAIL_WEBHOOK_URL}}"
```

The same trigger delivers invitations (`purpose = 'invitation'`), so nobody
copies a link by hand. **Turn `DONAT_AUTH_RECOVERY` on only together with
that trigger**: without one, the screen promises a message that never comes.
A role that may read `auth_invitation` sees the recovery links too — that is
the fallback, and one more reason the table is granted as carefully as it is.

Only a row that already has a password gets a recovery link. Somebody who
signs in through a provider recovers at the provider, and is not handed a
second way in by whoever can read their mail.

### Single sign-on

Name a provider and people can sign in through it:

```sh
# Google
DONAT_SSO_GOOGLE_CLIENT_ID=…   DONAT_SSO_GOOGLE_CLIENT_SECRET=…
# Microsoft Entra
DONAT_SSO_MICROSOFT_CLIENT_ID=…   DONAT_SSO_MICROSOFT_CLIENT_SECRET=…   DONAT_SSO_MICROSOFT_TENANT=<tenant id>
# Anything that speaks OpenID Connect (Okta, Keycloak, Auth0, …)
DONAT_SSO_GENERIC_CLIENT_ID=…   DONAT_SSO_GENERIC_CLIENT_SECRET=…
DONAT_SSO_GENERIC_AUTHORIZATION_ENDPOINT=https://idp.example.com/authorize
DONAT_SSO_GENERIC_TOKEN_ENDPOINT=https://idp.example.com/token
DONAT_SSO_GENERIC_USERINFO_ENDPOINT=https://idp.example.com/userinfo
DONAT_SSO_GENERIC_DISPLAY_NAME=Okta        # the button's label
DONAT_SSO_GENERIC_USER_ROLE_ATTRIBUTE=role # only if the provider names a role
```

A provider's endpoints must be `https` (plain `http` is accepted for
`localhost` only): what it says about who signed in is believed because of the
connection it arrives over.

Register `<DONAT_AUTH_PUBLIC_URL>/sso/callback` with each provider as the
redirect URI. Several providers can be on at once. With any provider named, the
password login turns **off** unless you say `DONAT_AUTH_PASSWORD=true`.

What happens when somebody comes back from a provider, in order:

1. **Who is it.** The provider's stable identifier — `sub`, or the directory
   object id for Microsoft. No identifier, no sign-in. An identity is the
   provider *and* the identifier: the same id from two providers is two people.
2. **May they sign in at all.** `DONAT_SSO_ALLOWED_EMAIL_DOMAINS=example.com`
   admits only those domains, and refuses somebody the provider sends no
   address for or says it has not verified. `DONAT_SSO_REQUIRED_GROUP=staff`
   admits only that group's members. Google must say it verified the address.
3. **Which row.** The row already linked to that identity; else an unlinked
   row whose `user_id` is that identifier; else an unlinked row with the same
   email — which is how an invited person's first single sign-on finds their
   row. An account that already signs in **with a password** is linked by
   email only when the provider says it verified the address. Nobody found →
   a new row.
4. **Which role.** The first that applies, and only if the metadata declares
   it: a group mapping, the provider's role claim (when
   `…_USER_ROLE_ATTRIBUTE` names one), the role somebody assigned to the row
   here, `DONAT_SSO_DEFAULT_ROLE`. **No role → refused, nothing written.**
   A role the provider gave lasts as long as the provider gives it: taken out
   of the group, the person loses the group's role at their next sign-in.
5. **A session**, like any other sign-in.

Mapping a provider's groups onto your roles — the first role, in the order
written, with a matching group wins:

```sh
DONAT_SSO_ROLE_MAPPINGS='{"group_claim":"groups","roles":{"support":["helpdesk"],"staff":["everyone"]}}'
```

For Microsoft the groups are the directory's group ids, looked up for you; an
application role in the id token (`roles`) is read as the role claim.

**`DONAT_SSO_DEFAULT_ROLE` is what everybody who can get through the provider
becomes.** With a public provider and no domain restriction that is anybody
with an account there. Leave it unset unless that is what you mean.

### People from the company's identity provider: SCIM

"New hires should appear on their own, and leavers lose access the day they
leave" is SCIM 2.0, and it is one file plus permissions, never a sync job:

```yaml
# scim.yaml
role: provisioner      # the role the provider's access key is issued for
default_role: employee # optional: the role a person it creates is given
```

Then grant `provisioner` permissions on `donat.auth_user` like any table's:
select `user_id, user_email, user_alias, user_role, blocked, created_at,
updated_at` with `allow_aggregations: true`, insert and update
`user_email, user_alias, blocked` (plus `user_role` on insert when
`default_role` is set), and delete if the provider may remove people. **Bound every one of
those permissions to the people the provider manages** — for example
`filter: { _or: [ { user_role: { _is_null: true } }, { user_role: { _nin:
[operator, provisioner] } } ] }` — never `filter: {}`: a provider that can
re-address an operator's row can recover its password at the new address
and become an operator. Write the `_test.yaml` that proves it cannot reach
an operator's row, write `user_role` (unless it maps groups, below), or read `password_hash`. The provider is given `https://<host>/scim/v2` and a key
from `donat auth user --email scim@… --role provisioner` then `donat auth key
--email scim@… --name <provider>`.

**Map the directory's groups to roles in `scim.yaml`** when "people in
Engineering get engineer access" is the requirement — never a sync job, and
never a group table:

```yaml
default_role: employee   # what a person who leaves their group goes back to
groups:
  - { name: Engineering, role: engineer }   # name: what the provider shows
  - { name: Support, role: support }        # role: a role you declared
```

A person has one role, so they are in at most one declared group: joining
one sets `user_role` to its role (moving them out of any other), leaving it
sets `default_role`, and the group they joined last wins. Declare groups
that do not overlap. For this, `provisioner`'s update permission must
include `user_role`, and its `check` must admit each group's role and the
`default_role` while still refusing `operator` and `provisioner` — the
bounded filter above, used as the `check`, does both. Give its select
permission no `limit`: a group's members are everybody with its role. Write the `_test.yaml`
that proves `provisioner` cannot set `user_role` to `operator`. `validate`
refuses a group whose role is undeclared, repeated, the provider's own, the
default one, or one the update permission could not set.

What the engine does, none of which you declare: `active: false` blocks the
row and ends the person's sessions at once, and so does a group change that
gives them another role; passwords are never set over SCIM; a provider never
creates, renames or deletes a group, and bulk is not served; only `provisioner` is answered, even if
another role can write the same table; no sign-up or single sign-on ever
gives `provisioner`; every SCIM call is journalled. `validate` refuses a role that cannot
read a User or count them, and a `default_role` it cannot give.

### What a session is

One person, **one role**, for `DONAT_AUTH_SESSION_DURATION` (default `24h`).
It arrives as an `HttpOnly` cookie for a browser and works as a bearer for
everything else.

- **`X-Donat-Role` has nothing to select.** A person who needs two roles is two
  rows — or one role that inherits both.
- **`X-Donat-User-Id` is the row's `user_id`.** For somebody who registered or
  arrived through a provider that is an opaque generated or provider-assigned
  string. A row filter comparing it against a business id
  (`customer.customer_id`) matches nothing. Either key your own tables on
  `donat.auth_user.user_id`, or create the row with the id your tables already
  use: `donat auth user --user-id customer-1 …`, or `user_id` in the insert.
- **A tenant is the row's `tenant_id`**, carried under the variable
  `tenancy.yaml` names. See `donat-multitenancy`.
- **Behind a reverse proxy, say which header carries the client's address**:
  `DONAT_AUTH_CLIENT_IP_HEADER=X-Forwarded-For` (the last address in it is
  used). Failed sign-ins are counted per account *and client*; without this
  every client is the proxy, and ten wrong passwords from anybody slow
  everybody down.

### The routes

| Route | For |
|---|---|
| `GET /auth/providers` | what a login page should offer: password, registration, which providers |
| `POST /auth/login` `{email, password}` | sign in |
| `POST /auth/signup` `{email, password, name?}` | register, when open |
| `GET` / `POST /auth/invitation/{id}` | show an invitation or recovery link / accept it with `{password, name?}` |
| `POST /auth/recovery` `{email}` | ask for a recovery link, when `DONAT_AUTH_RECOVERY` is on; always `204` |
| `POST /auth/password` `{current_password, new_password}` | change the caller's own password; ends their other sessions |
| `GET /auth/session` | who this request is |
| `GET` / `POST /auth/logout` | sign out of this browser |
| `POST /auth/logout/everywhere` | end every session of the caller's account — every browser, every connected application, every access key |
| `GET /auth/applications`, `DELETE /auth/applications/{id}` | the applications the caller connected / end one |
| `POST`, `GET /auth/keys`, `DELETE /auth/keys/{id}`, `POST /auth/keys/{id}/rotate` | the caller's own access keys (value shown once) |
| `GET /sso/login?provider=…&redirect=/path` | start single sign-on |

A screen over these already exists: `apps/ui` — see `donat-platform-ui`. Do not
build a login form by hand before checking it.

### An agent signing in: MCP clients

Where the login is on and MCP is served, an MCP client pointed at `/mcp` signs
a person in **by itself**. There is nothing to configure and no token to paste:

1. The client calls `/mcp` and is answered `401` with where to look.
2. It discovers the engine as its authorization server, registers itself, and
   opens a browser at `/oauth/authorize`.
3. The person signs in (password or single sign-on) and sees who is asking and
   where the answer goes — `/connect` in the panel — and allows it.
4. The client exchanges the code it gets back for a token.

That token **is a session of the person's**: the same one role, the same
permissions, ended by the same things (blocked, role changed, password
changed). So:

- **There are no scopes.** An approved agent can do what the person can do. To
  give an agent less, sign it in as an account whose role is granted less —
  that is a role and its permissions, declared like any other.
- **Each connection can be ended on its own.** The person sees their connected
  applications (`GET /auth/applications`) and ends one
  (`DELETE /auth/applications/{id}`); an application signs itself out at
  `POST /oauth/revoke`. Either way its sessions stop on the next request.
  "Sign out everywhere", a changed password or blocking the row still end all
  of them at once. An application's session lives an hour
  (`DONAT_AUTH_APPLICATION_SESSION_DURATION`) and renews itself.
- **It needs the panel** — consent is a page — and the challenge is only sent
  when nothing else could answer the request: a deployment that serves MCP to
  `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` answers an unauthenticated client as that
  role, and one with an authentication hook leaves the request to the hook.
- **Behind a proxy, set `DONAT_AUTH_CLIENT_IP_HEADER`**, and have the proxy
  *write* that header rather than pass a client's own through: registration
  and the token endpoint are open to anybody and counted per client address.
- **An agent with no browser** (on a server, over SSH, in CI) signs in with a
  code (RFC 8628): it registers for the device grant — and for
  `refresh_token` too, or it is handed no refresh token — and shows
  `XXXX-XXXX`. The engine serves the whole flow; the screen the person types
  the code into is the panel's `/device` page, which `apps/ui` provides. A
  panel of your own has to provide it, or the person approves from a browser
  where they are signed in, with `POST /oauth/device` and
  `{"user_code": "XXXX-XXXX", "approve": true}`.
- **A program with no person in front of it** uses an access key: a person
  issues one for themselves on their account (`POST /auth/keys`), or an
  operator issues one for a service account at deploy time
  (`donat auth user --email ci@… --role ci_reader`, then
  `donat auth key --email ci@… --name nightly`). A key is a session the engine
  signed for that row's one role, with an expiry (1–365 days), rotation with a
  grace period, and revocation; it ends when its person's sessions end. Give
  the service account a role granted exactly what the job needs. A deploy
  script that runs on every deploy passes `--if-missing` (a live key of that
  name is left alone: no `key:` line on stdout, a notice on stderr) or `--replace` (the live key is
  revoked and a new one printed); without either, a second run is refused.
  `donat auth set-password` ends the row's sessions, keys and connections too,
  and a stand that runs it on every `docker compose up` does that to its
  operator at every start — so issue keys for a separate service-account row,
  never for the operator a stand re-passwords.
- **To admit only named clients**, set `DONAT_AUTH_ALLOWED_CLIENTS` to the
  redirect-address prefixes you trust (and `device` for code sign-in);
  registration and every later use check it — the consent screen, the device
  page, and the token endpoint, so a client the list stops naming can no
  longer renew or collect a code either.
- A client that cannot do any of this still works the old way: send a session
  as `Authorization: Bearer`.

## Somebody else's tokens

For callers that already hold a token from another issuer, the engine verifies
it and turns the claims into session variables. One environment variable,
`DONAT_GRAPHQL_JWT_SECRET`, holding JSON:

```json
{
  "jwk_url":  "https://YOUR_TENANT.eu.auth0.com/.well-known/jwks.json",
  "issuer":   "https://YOUR_TENANT.eu.auth0.com/",
  "audience": "https://api.yourapp.com",
  "claims_map": {
    "x-donat-allowed-roles": { "path": "$['https://yourapp.com/roles']" },
    "x-donat-default-role":  { "path": "$['https://yourapp.com/roles'][0]" },
    "x-donat-user-id":       { "path": "$['https://yourapp.com/customer_id']", "default": "" }
  }
}
```

The engine refreshes the key set in the background, honouring the endpoint's
`Cache-Control`, so an issuer rotating its signing key needs no redeploy. A
static-key form (`type` + `key`) also exists for a symmetric secret; prefer
`jwk_url` — a shared secret that both issues and verifies tokens has no
rotation story. `allowed_skew` (seconds) forgives clock drift. `audience` must
match what the issuer stamps.

An **authentication hook** (`DONAT_GRAPHQL_AUTH_HOOK`) is the other way: the
engine forwards the request's headers to a service of yours and takes the
session variables it answers with. It is sent every header, on `/v1/graphql`,
REST and `/mcp` alike — including what a proxy adds (`X-Forwarded-User`,
`X-Auth-Request-Email`, `X-Forwarded-Client-Cert`). A hook that believes one
of those is only as safe as the guarantee that every request came through
the proxy that sets it and strips the caller's own: keep the engine
unreachable except through that proxy, or have the hook check a credential
instead of a name.

A request nothing authenticated runs as `DONAT_GRAPHQL_UNAUTHORIZED_ROLE`, or
is refused when none is set. A deployment that configures no way to answer at
all refuses to boot.

### claims_map, and the trap in it

`claims_map` is a pure lookup — each session variable is a JSON path into the
token, or a literal. Paths support dotted and bracket forms: `$.roles`,
`$.custom.customer_id`, `$['https://yourapp.com/roles'][0]`. The bracket form
is what you need for an issuer that namespaces custom claims with a URI-like
prefix — a dotted path cannot express a key containing slashes.

> **A requested role is checked against the token's role set. A default role is
> not.**

So a *literal* `x-donat-default-role` hands that role to **every valid token**,
including one whose claims never granted it.

```json
"x-donat-default-role": "staff"                          // ← every token is staff
"x-donat-default-role": { "path": "$.roles[0]" }         // ← read from the token
```

Always map the default role out of the token. `X-Donat-Role` then only picks
between several roles one token carries, and asking for a role the token does
not carry is denied.

Map the **business id**, not `sub`, to `x-donat-user-id` — row filters compare
it against a column on your own table. A tenant, where there are tenants, is
one more entry in the map.

## Talking about it to a non-technical partner

> People sign in right here — with an email and a password, or with the
> Google or Microsoft account they already have. The system keeps a list of
> who they are and the one thing each of them is: a shopper, staff, support.
> It never keeps anybody's password, only a scrambled check of it.
>
> Three things I'll need from you: what kinds of people there are; whether
> they sign in with a company account or an email and password; and whether
> anybody can create an account for themselves, or only people you invite.

"Anybody can register" means `DONAT_AUTH_SIGNUP_ROLE`; "only people we invite"
is the default and needs nothing. "What if somebody forgets their password?"
is a fourth question only if the answer is "they sort it out themselves" —
that is `DONAT_AUTH_RECOVERY` plus the trigger that delivers the link, and it
needs something that sends mail. Otherwise whoever manages people sends them a
new invitation.

## Checklist

1. `DONAT_AUTH_PUBLIC_URL` is the origin the browser really uses; its scheme
   decides whether the cookies are `Secure`.
2. The engine's migrations are applied, so `donat.auth_user` exists.
3. Somebody can sign in: `donat auth user` + `set-password`, or `invite`.
4. Every role a row, a mapping, a role claim, `DONAT_SSO_DEFAULT_ROLE` or
   `DONAT_AUTH_SIGNUP_ROLE` can produce is a role the metadata declares — an
   undeclared name is refused at sign-in.
5. `DONAT_AUTH_SIGNUP_ROLE` and `DONAT_SSO_DEFAULT_ROLE` are unset, or are
   roles a stranger may hold.
6. `password_hash` is in no permission; `auth_invitation` is granted only to
   roles trusted with every account. `DONAT_AUTH_RECOVERY` is on only where an
   event trigger on `auth_invitation` delivers the link.
7. Row filters compare `X-Donat-User-Id` against `donat.auth_user.user_id`, or
   the rows were created with the application's own ids.
8. For each single sign-on provider, `<public url>/sso/callback` is registered
   and its endpoints are `https`. Behind a proxy,
   `DONAT_AUTH_CLIENT_IP_HEADER` is set.
9. With another issuer's tokens: `issuer` and `audience` set, and
   `x-donat-default-role` **mapped from the token**, never a literal.
10. Verified by signing in: the right rows for one person, **nothing** for
    another person's rows, and a denial when asking for a role the session
    does not carry.

## Files to read

- [`examples/petshop/docker-compose.yml`](https://github.com/donatlabs/donat/blob/main/examples/petshop/docker-compose.yml)
  — the login's two settings, and the `people` service that creates the demo's
  accounts with the ids its row filters compare against
- [`deploy/metadata/databases/default/tables/`](https://github.com/donatlabs/donat/tree/main/deploy/metadata/databases/default/tables)
  — the two people tables tracked for an `operator` role, with what each
  permission lets that role do
- [`examples/petshop/README.md`](https://github.com/donatlabs/donat/blob/main/examples/petshop/README.md)
  — "How the login works": sign in, and see four people land on four different
  permission sets
- [`crates/conformance/tests/it/auth_login.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/auth_login.rs),
  [`sso_login.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/sso_login.rs)
  — the engine's own login as CI asserts it: invitations, registration,
  sessions that end with their row, every single sign-on provider
- [`crates/conformance/tests/it/jwt.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/jwt.rs),
  [`jwk.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/jwk.rs),
  [`jwt_claims_map.rs`](https://github.com/donatlabs/donat/blob/main/crates/conformance/tests/it/jwt_claims_map.rs)
  — the verification contract for another issuer's tokens
