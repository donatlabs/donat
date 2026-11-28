# donat ui

The platform UI for donat deployments, built on the
[`@refinest/*`](https://www.npmjs.com/package/@refinest/core) resource
framework. One panel, several **stands** — and it ships with none of them: a
stand is configuration.

**This engine has no admin role, and this panel is not one.** It runs as an
ordinary role — whatever the deployment calls its operator, `admin` or
`support` or `operator` — declared in that deployment's own YAML metadata with
ordinary per-role permissions. Naming the role here grants nothing: everything
the panel can read or write, any other client holding that role could read or
write, and a role the deployment never declared sees nothing at all.

```
npm install
DONAT_UPSTREAM=http://localhost:8080 npm run dev    # http://localhost:5174
```

`DONAT_UPSTREAM` is a running engine; the dev server proxies `/v1`, `/auth` and
`/sso` to it, so the panel and the engine are one origin while you work.
`.env.example` lists what a build can be told (`cp .env.example .env`); none of
it is needed to start.

Deployed, the engine serves it — one container, one process, no proxy:

```
npm run build
DONAT_UI_DIR=/path/to/apps/ui/dist donat serve
```

The repository's root `docker-compose.yml` does exactly that: the engine's
image builds this panel into `/usr/share/donat/ui` and sets that variable,
so `docker compose up -d --build` gives you the whole stack on one port.

One origin is the point, and it is not tidiness. Somebody signs in by the
engine setting a session cookie, and a cookie only comes back to the origin
that set it; the engine delegates CORS to its fronting layer and would refuse a
cross-origin request anyway. Served by the engine, both are true by
construction. The `nginx.conf.template` here still works for a deployment that
wants the panel somewhere else — set `DONAT_UI_DIR` empty and proxy `/v1/`,
`/auth/` and `/sso/` to the engine — but then the origin is yours to keep
consistent: the engine's `DONAT_AUTH_PUBLIC_URL` has to be the address a
browser uses for the panel, or single sign-on comes back somewhere the session
does not reach.

## Stands

A **stand** is one deployment seen through one role. The role is part of its
identity rather than a setting inside it, because the panel *is* a role: two
roles against the same endpoint are two stands, and saying so is honest —
they show different data and can do different things.

```json
VITE_DONAT_STANDS=[
  {"id":"eu","label":"EU","graphqlUrl":"https://eu.example/v1/graphql","role":"support",
   "users":{"table":"customer","nameField":"name","emailField":"email",
            "mapping":{"updatableFields":["name","email"]}}},
  {"id":"us","label":"US","graphqlUrl":"https://us.example/v1/graphql","role":"operator"}
]
```

Omit it and the panel serves one stand: `VITE_DONAT_GRAPHQL_URL` as
`VITE_DONAT_ROLE`. Switching stands rebuilds the registry, the endpoint and the
query cache together — it is switching backends, and pretending otherwise would
leave one deployment's rows rendering under another's permissions.

## People

The screens every stand has. "Who can get in" is the platform's question rather
than any one application's, so it is answered the same way everywhere — and by
default the answer is the engine's own.

### The engine's users, and their invitations

A stand that declares no `users` block gets two screens:

| Screen | Table | What it is for |
|---|---|---|
| **Users** | `donat.auth_user` | who can sign in, as which role, in which tenant, and whether they are blocked |
| **Invitations** | `donat.auth_invitation` | the right to choose a password for one person, once |

The engine keeps both tables and has **no management API over either**. They
work here only when the deployment **tracks them in its metadata and grants the
panel's role permissions on them**, like any other table — the repository's
`deploy/metadata` is a deployment that does. A deployment that tracks neither
gets screens whose queries the engine refuses, which is the same bargain every
resource in this panel makes.

What the two screens read and write, so a permission can be written against
them (`src/stands/people.ts` is where they are declared):

| | `donat_auth_user` | `donat_auth_invitation` |
|---|---|---|
| select | `user_id`, `user_email`, `user_alias`, `user_role`, `tenant_id`, `blocked`, `created_at` | `id`, `user_id`, `purpose`, `expires_at`, `accepted_at`, `created_at` |
| insert | `user_email`, `user_alias`, `user_role`, `tenant_id` — only the ones somebody typed | `user_id` |
| update | `user_alias`, `user_role`, `tenant_id`, `blocked` | — |
| delete | by `user_id` | by `id` |

**`password_hash` is in none of them and must be in no permission.** The panel
never selects it and never writes it: a password is chosen by the person it
belongs to — at an invitation link, or on their account screen — and by nobody
else.

**Letting somebody in is two rows.** Make the person on Users (an address and a
role), then make an invitation for them on Invitations and use **Copy the
link**: it is `<this origin>/invitation/<id>`, a route of this panel where they
choose a password and are signed in. The invitation's `id` is the secret half
of that link, so whoever may read the invitations table may become anybody with
an open invitation — grant it accordingly. Somebody who will only ever sign in
through a provider needs no invitation: the row is enough, and the first single
sign-on with that address links it.

**Blocking** is the `Blocked` field of a person who exists. The engine checks a
session against its row, so a blocked person is signed out within a few seconds
rather than when their session expires; so is somebody whose role was changed.

### A deployment's own people

Where the people are rows of a table of the deployment's own, a stand says so
and gets one Users screen over that table **instead of** the two above:

| Key | What it names |
|---|---|
| `table` | the root serving them: a table, or an **action** proxying a REST API |
| `nameField`, `emailField`, `identityField` | which columns those are |
| `extraFields` | anything else worth a column, in order |
| `mapping.updatableFields` | what this role may write. **Absent means nothing** |
| `mapping.selectFields` | overrides the derived selection |

Each mirrors a permission the deployment already declares: `selectFields` must
be a subset of the role's `select_permissions.columns`, `updatableFields`
should equal its `update_permissions.columns`, and `aggregate: false` belongs
wherever the select permission does not set `allow_aggregations`. Getting one
wrong produces an engine error, never wider access.

`table` can also name an **action** of the deployment's own, with
`mapping.fields` saying which fields serve list / one / create / update /
delete and what their arguments are called.

## Talking to the engine

`src/data/donat-data-provider.ts` is the only file that knows GraphQL. donat
serves the Donat v2 API shape, so the documents are the ordinary ones —
`<table>(limit, offset, order_by, where)`, `<table>_by_pk`,
`<table>_aggregate`, `insert_<table>_one`, `update_<table>_by_pk`,
`delete_<table>_by_pk` — or, for a resource served by actions, exactly the
root fields its mapping named.

## Signing in

The engine keeps its own users and signs them in; the panel's screens are what
that looks like. Five routes are hand-written for it, and everything about them
comes from the engine at run time rather than from the build:

| Route | What it does |
|---|---|
| `/login` | asks `GET /auth/providers` what this deployment offers, and shows exactly that: an email-and-password form, one **Continue with …** button per single sign-on provider, or both |
| `/signup` | registers, where the deployment names a role for new accounts; says registration is closed where it does not |
| `/invitation/<id>` | shows whose invitation it is and lets them choose a password, which also signs them in; the same page for a recovery link, worded as choosing a new one |
| `/recover` | asks for a recovery link, where the deployment sends them (`DONAT_AUTH_RECOVERY`); says who can help where it does not |
| `/account` | inside the shell: who is signed in, changing the password, signing out — of this browser, or everywhere |

**A password** is posted to `/auth/login` and the engine answers with the
session cookie. **Single sign-on** is a link, not a request: the button goes to
the engine's `/sso/login?provider=…&redirect=…`, the engine sends the browser
to the provider, and the browser comes back already signed in — or to
`/login?error=<code>` with the reason, which the screen says in a sentence.
Every refusal has one (`src/auth/login-api.ts`), including when to try again
after too many attempts.

**Where the browser goes afterwards** is only ever a path on this origin.
`redirect` arrives in a URL anybody can write, so anything that is not a plain
path — another origin, `//host`, a backslash — is replaced by the start page,
the same rule the engine applies to the same parameter.

**The panel holds no credential of any kind.** It is authenticated the same way
every other client of this engine is — by a verified token — and the token is
not its to hold: the session is an `HttpOnly` cookie no script can read.
Requests carry `credentials: 'include'` and the browser attaches it. Nothing is
kept in `localStorage`, and a password lives in a form's state for as long as
it takes to post it.

That is the whole of `src/auth/session.ts`. What is left in it is the one
header that still matters — `X-Donat-Role`, which *selects* among the roles a
session already holds and can never add one — and what to do when the engine
says the session is gone (go to `/login`, and come back to the same page).

There is deliberately no local "am I signed in" check. The cookie is invisible
to this code by design, so only the engine can answer, and `/auth/session` is
it answering. Guessing from a refused request would be wrong the other way: a
deployment that sets an unauthorized role answers an unauthenticated request
*successfully*, as that role, and the operator would be left on an empty screen.

**A deployment whose engine serves no login** — one whose callers bring tokens
from another issuer — still works: the panel is authenticated by whatever puts
that token on the request, `/login` says plainly that there is nothing to sign
in to here, and `/account` says the session names no person.

What turns the engine's login on, which providers it offers and what a new
account's role is are the engine's settings (`DONAT_AUTH_*`, `DONAT_SSO_*`);
see
[ADR 014](../../knowledgebase/api-surfaces/decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token.md).
The panel has none of its own for any of it.

## Your account

`/account` shows the person the session names and lets them change their own
password. It acts on the caller and on nobody else: the engine takes no user id
on `/auth/password` — the account is whichever one the session cookie names —
so nothing typed there can reach another person's. Changing a password ends
every other session of the account and gives this browser a new one.

What it offers follows what the engine says about the account. Somebody who
only ever signed in through a provider has no password to change and is told
so, rather than shown a form the engine would refuse.

**Sign out everywhere** ends every session of the account — other browsers,
and every application the person allowed to act as them — and then signs this
browser out too. It is what somebody with no password to change has instead,
and what to press after connecting an application they regret.

**A forgotten password.** Where the deployment sets `DONAT_AUTH_RECOVERY`, the
sign-in screen links to `/recover`: the person gives an address, and the
screen says a link is on its way *if* an account signs in with a password
there — it cannot know, because the engine answers the same either way. The
engine records the link and sends no mail; the deployment's event trigger on
`donat.auth_invitation` delivers it, and the Invitations screen shows it
(`Why: recovery`) to a role that may read the table. Where the deployment does
not set it, there is no link on the sign-in screen and `/recover` says so:
somebody locked out is let back in by whoever manages the deployment's people,
with a new invitation for the same person.

## Connecting an application

`/connect` is where the engine sends a person whom an application asked to act
for — an agent's MCP client that was told to sign in. The engine has already
checked that the application registered itself and that its answer would go to
an address it registered; the screen is the one decision left: it says who is
asking, where the answer will be sent and which account and role the
application would act as, and offers Allow and Deny.

Allowing shares no password and not this browser's session. The application
gets a session of its own for the same account — it can do what the person can
do, under their role, until they are blocked or signed out of everything.
Somebody who is not signed in is sent to sign in first and comes back to the
same request. The page works on its own address, outside the shell, because
the person arrives from another program.

A deployment needs nothing configured for it beyond the engine's login and its
MCP surface.

## Configuration

Everything is build-time (`VITE_*`, inlined by Vite) and nothing is secret.

| Variable | Default | Meaning |
|---|---|---|
| `VITE_DONAT_GRAPHQL_URL` | `/v1/graphql` | the engine's GraphQL endpoint; relative stays on this origin |
| `VITE_DONAT_ROLE` | empty | the role to ask for with `X-Donat-Role`. Empty sends no header and the panel acts as the role the session names — which is the only one a session the engine issued carries |
| `VITE_DONAT_STANDS` | one stand | the deployments served, as JSON; see [Stands](#stands) |
| `VITE_DONAT_SESSION_PATH` | `/auth/session` | where the engine reports the caller back to itself |
| `VITE_DONAT_LOGOUT_PATH` | `/auth/logout` | where the engine ends a session |

`DONAT_UPSTREAM` is not one of them: it is the engine `npm run dev` proxies
`/v1`, `/auth` and `/sso` to (`DONAT_UPSTREAM=http://localhost:8080 npm run
dev`), and the engine the nginx image proxies to at run time.

**Upgrading from a build that sent people to an external login:**
`VITE_DONAT_LOGIN_PATH` is gone — signing in starts at this panel's own
`/login` — and so are the two variables that configured a login screen hosted
for another product, with the screens they configured. The nginx template has
one proxy rule fewer and one more: `/sso/` is new and has to reach the engine.
The settings screens that managed another product's accounts are replaced by
Users and Invitations over the engine's own tables, which a deployment has to
track and grant.

## Tests

Two suites, and they answer different questions. The unit and mount tests say
whether this code does what it means to; the end-to-end suite says whether the
panel and the engine still agree — which is where the interesting failures have
all been.

```
npm test          # unit + mount tests
npm run typecheck
```

`src/data/donat-data-provider.test.ts` asserts the shape of every document
against a mocked fetch. `src/pages/*.test.tsx` drive the sign-in, registration,
invitation and account screens against a stubbed engine, one case per refusal
the engine can answer with. `src/app.render.test.tsx` mounts the whole app over
a stubbed engine — that one catches wiring the unit tests cannot see: it is how
the group/resource name collision that sent `hrefFor` into infinite recursion
was found, and it is what pins that making a person sends only the columns
somebody typed.

### End to end

```
cd ../..                          # the repository root
make up
cd apps/ui && npm run e2e
```

Cases through a real browser against that running stack: signing in with a
password and being brought back to the page that asked, a wrong password,
signing out, the session cookie being one no script can read, registration
being closed where the deployment keeps it closed, both people screens, making
and removing a person, an invitation accepted at its link and refused the
second time, an account nobody gave a role, somebody blocked being signed out,
a password changed on the account screen being the only one that works
afterwards, signing out everywhere signing the other browser out, a forgotten
password replaced at a link asked for from the sign-in screen, and an
application being connected — refused at `/mcp`, approved on `/connect`, and
answered with the token it was handed.

Without containers, against a debug build of the engine and the Postgres the
conformance harness uses:

```
npm run build
e2e/stack.sh up            # password only, registration closed
PANEL_URL=http://localhost:5180 PANEL_PASSWORD=e2e-operator-passphrase-2026 npm run e2e
e2e/stack.sh up open       # registration open, a provider named
PANEL_URL=http://localhost:5180 PANEL_PASSWORD=e2e-operator-passphrase-2026 npx playwright test e2e/signing-in.spec.ts
e2e/stack.sh down
```

A deployment either offers registration and a provider or it does not, and the
cases about each skip on the other; the two runs together run every case.

They are here because none of it can be asserted anywhere else. A session
cookie is `HttpOnly`, an invitation is a row whose id is a link, and whether a
blocked person is really out depends on the engine checking a session against
a row. They need an engine with its own login on and a password offered, whose
metadata tracks the two people tables for the operator's role — which is what
the repository's stack is.

The operator's password is read from the repository's `.env` — the file that
stack was started from — so there is nothing to keep in step. `PANEL_URL`,
`PANEL_EMAIL`, `PANEL_PASSWORD` and `PANEL_ROLE` point the suite at a different
deployment.

`src/data/donat-data-provider.smoke.test.ts` runs the same documents against a
**live** engine and is skipped unless you give it one:

```
DONAT_SMOKE_URL=http://localhost:8080/v1/graphql \
DONAT_SMOKE_TOKEN=$TOKEN \
DONAT_SMOKE_STAND='{"role":"support","users":{"table":"customer","nameField":"name"}}' \
  npm test -- donat-data-provider.smoke
```

It runs against **your** deployment, described the same way `VITE_DONAT_STANDS`
describes one, with a token for that role.

It is the only suite that can catch a document the engine rejects — a root
field that does not exist, an argument type that does not match, a column the
role may not select.
