---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[declarative-saas]]"
---

# A process calls an outside app with the account of the person who started it

## Context

[[041-a-credential-the-engine-writes-is-still-not-an-admin-api]] gave a
connector instance one OAuth2 credential, authorised by an operator, and put
per-end-user tokens out of scope "until it has its own permission story". That
story was written for one surface:
[[../../api-surfaces/decisions/028-a-companys-mcp-server-is-published-tool-by-tool-and-called-with-a-credential-that-is-never-the-session]]
(`holder: person`),
[[../../api-surfaces/decisions/033-a-person-connects-their-own-account-at-a-company-mcp-server-and-nobody-elses]]
(each person connects their own account at `/connect/<upstream>`) and
[[../../api-surfaces/decisions/034-an-approved-call-to-a-company-mcp-server-is-sent-with-the-requesters-own-account]]
(an approved call is the requester's). A connector instance — what a process
`request` state calls — still held one account. "Each person files the
deal in the CRM with their own account" could be said to an MCP server and not
to a process.

A process is not a live call. It runs later, on a worker, after the request that
started it has ended; it may take several steps, run command states as a fixed
role, and be started by a trigger rather than by anybody. So "whose account"
needs an answer that holds for all of that.

## Decision

**Declaration.** A connector instance's `config.oauth2` takes the upstream's
three fields, with the upstream's meaning and the upstream's refusals, checked by
the same function (`check_holder`):

- `holder: deployment | person` — default `deployment`, which is 041 unchanged.
- `person:` — the session variable naming the person, default
  `X-Donat-User-Id`. Never a role variable, never `tenancy.yaml`'s variable.
- `connect: operator | person` — `person` only with `holder: person` and the
  default person.

The boot refuses `connect: person` without the engine's own login, or with a
`redirect_uri` that is not `<public URL>/connect/<instance>/callback`;
`donat validate` says the same. Upstream and connector instance names were
already unique against each other, and stay so: `/connect/<name>` and
`donat connector authorize --instance <name>` mean one thing.

**Whose account: the person who started the process.** When a declared caller
role starts a process (a role in its `permissions:`), the closed caller session
the instance keeps (`process_instances.caller_session_json`, migration
`V20260731023031`) now also keeps the person variable of every person-held
instance a `request` state calls — when the starting session names one. The
variable is *optional* in that contract: present or absent, never required, so a
start that names nobody still starts. The request state's activity reads the
person from that kept session and the tenant beside it, spelled through the
tenant registry, by the one function every caller of a person's credential uses
(`credentials::person::person_holder`, which the MCP gateway's `person_holder`
now calls too). It is never a later actor and never a command state's role.
`run_as` changes who a command state writes as; it does not change whose account
the request is made with.

**Nobody started it.** A process has no person when:

- a trigger's `invoke` started it. Its session is built from a row and names
  nobody who acted, so the engine marks it (`x-donat-invoked-by`);
- a signed REST endpoint started it. Its session variables are fixed in
  metadata; it is marked the same way;
- a process's own command state started it. The planner knows it is planning a
  process command;
- the starting session named none, or the starting role was not one of the
  process's caller roles.

In the first three cases the person variable may still be in the kept session
— a `run_as: caller` command, an owner or an idempotency scope needs it, and a
binding put a row's value there — so the kept session also keeps the mark, and
the activity worker reads no person from a session that carries it. Keeping the
person variable out instead would break the command that needs it.

The request then fails before the send is authorized, class `authentication`,
code `credential_no_person`, and the journaled error says:

``no person started this process, so there is no account at `crm` ``

The process's `on_error` routes it like any credential failure. It is terminal
for the attempt: no retry policy can make a person appear.

**Not connected.** A person whose row is missing, marked unusable, not
refreshable, or refused (`credential_missing`, `credential_unusable`,
`credential_not_refreshable`, `invalid_grant`) fails the same way, nothing sent:

``"`bob`'s account at `crm` is not connected; connect it at <public URL>/connect/crm"``

or, without `connect: person`,
``…; an operator connects it with `donat connector authorize --instance crm --holder bob [--tenant t]` ``.
A 401 is refreshed once and replayed once, a 403 is not refreshed — the seam of
[[043-the-credential-seam-refuses-before-it-sends]], through
`with_authorization_as`.

The sentence is written over the static `safe_message` of the connector failure
by the activity worker, and only while the failure is the one it describes. It
is built from metadata names, the engine's public URL and the person the kept
session named — never from anything a provider said — so the SDK's rule that a
safe message is the workspace's own words still holds.

**Self-connect.** `/connect/<name>` (`GET` asks, `POST` starts, `callback`,
`disconnect`, exactly as 033) serves a connector instance declared
`holder: person, connect: person`. Its rows are kept under the instance's
module, the pending verifier's seal binds that module, and the browser lands on
the panel's new Connections screen (`/agent/connections?confirm=…`,
`?connected=…`, `?connect_error=…`) instead of Servers. A deployment-held
instance, or one connected by an operator, has no route: 041's refusal of a route
that accepts a code holds for it unchanged.

**CLI.** `donat connector authorize --instance <i> --holder <p> [--tenant <t>]`,
`credentials list` and `credentials revoke --holder` work for a connector
instance as for an upstream; `list` counts no person-held instance as missing.
`donat tenancy erase` already removed every `holder <> ''` row of the tenant,
whatever its connector.

**Describing.** `describe_my_connections` (an engine tool, reserved like
`describe_upstreams`) is published to a role in the `permissions:` of a process
that calls a person-held instance — the only roles whose starts keep a person —
in a deployment that publishes through `mcp.yaml`, as every engine tool is. It
lists, for the caller only, each such instance with `connected`, `connected_as`
(the provider account, never a donat identity), `connect_url` when they may
connect it themselves, and `used_by` (the processes). The panel's Connections
screen is that tool rendered.

**What `validate` refuses.** A trigger whose `invoke` command — directly, or as
an action's `then` — starts a process with a request to a person-held instance
can never make that request. `donat validate` names it. `migrate` and the engine
accept it, so a deployment that skipped validation still refuses every such
request at run time, as above; the conformance suite proves that path.

## Alternatives

| Option | Why Not |
|--------|---------|
| The account of whoever acts last (the approver, a later signal) | The request would be made as somebody who did not start the work — what 034 refused for an approved call |
| The account of the command state's `run_as` role | A role is shared by everyone acting in it; that is the deployment's account with extra steps |
| A new `caller_person` column on the instance | Duplicates the kept caller session, which already carries the closed set of variables a process may read, and would need its own write path in the command planner |
| Require the person variable at start | Refuses a start the process could have routed; an analyst wants `on_error` to say why, not a GraphQL error at the command |
| Let a trigger's row name the person | A row is data anybody who can write it chose; the engine would act as a person who did nothing |
| Refuse the invoke case at load | `migrate` validates too, and the run-time refusal is the guarantee; `validate` is where a deploy job asks first |
| Publish `describe_my_connections` to every signed-in person | Lists accounts to roles that never start a process using them |

## Consequences

"Each salesperson's deals go into the CRM as themselves" is `holder: person`
on the CRM instance and the salespeople's role on the process. A process
started by nobody, or by someone who has not connected, stops at its request
with a sentence the person can act on. The caller-session contract of a process
gained an optional part, and the persisted-session check accepts it. Not done:
the URL-mode elicitation an MCP call gets when the person is not connected has no
process counterpart — the process has already ended at `on_error`; the person is
told by the sentence and by the Connections screen, and starts again.
Conformance: `connector_person_accounts`.
