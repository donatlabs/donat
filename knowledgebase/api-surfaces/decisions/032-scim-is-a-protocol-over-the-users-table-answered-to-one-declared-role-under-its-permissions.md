---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[api-surfaces]]"
---

# SCIM is a protocol over the users table, answered to one declared role under its permissions

## Context

A company that runs its people in an identity provider (Entra ID, Okta,
Google Workspace) expects a new application to be provisioned from there.
When someone joins, the provider creates them; when they leave, it switches
them off. The standard is SCIM 2.0 (RFC 7643 for the schema, RFC 7644 for the
protocol). Without it, an operator copies joiners and leavers by hand, and a
leaver keeps their access until somebody remembers.

[[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]]
keeps people in `donat.auth_user` and forbids a management API over them.
They are a table under ordinary permissions, and the first one is created at
deploy time. SCIM is literally a user-management API. The roadmap
([[platform/research-roadmap-after-agent-features]], item 11) admits it only
in one shape: the provider's client authenticates like anybody else, and SCIM
is a protocol over the table under that role's ordinary permissions. This
ADR fixes that shape before any code.

## Decision

**SCIM is a translation, not a second authority.** `/scim/v2/*` turns each
SCIM request into one GraphQL operation on the tracked `donat.auth_user`,
and runs it through the same pipeline as every other request, under the
caller's verified session. What the provider may read, create, change or
delete is exactly what the role's `select`, `insert`, `update` and `delete`
permissions on that table say: the columns, the row filter, the presets, the
tenant. Nothing in the SCIM code decides access.

**One declared role, and nothing else.** `scim.yaml` names the role the
routes answer (`role: provisioner`). A request whose verified session is any
other role is refused with SCIM's 403, even one whose role could do the same
through GraphQL. The routes are not a second door for the panel's operator.
The provider holds an access key issued at deploy time for a service account
of that role (`donat auth key --email scim@… --name entra`). That key is a
signed session ([[decisions/023-a-program-acts-through-an-access-key-that-is-still-a-signed-session]]),
revocable, and never a shared secret. A deployment without `scim.yaml`
serves no `/scim` route at all.

**The mapping is fixed and small.**

| SCIM User | `donat.auth_user` |
|---|---|
| `id` | `user_id` |
| `userName`, `emails[primary].value` | `user_email`, lower-cased |
| `displayName`, `name.formatted` | `user_alias` |
| `active` | `not blocked` |
| `meta.created`, `meta.lastModified` | `created_at`, `updated_at` |
| `roles[].value` (read only) | `user_role` |

A person the provider creates is given `default_role` from `scim.yaml`, set
the way any insert sets a column. That is how the provider can give a role
at all, and only one the deployment declares. A password is never accepted
over SCIM: a provisioned person signs in by single sign-on or by accepting an
invitation. `active: false` blocks the row, which ends every session the
person holds; that is how a leaver's access ends, at once.

**Validate refuses what would not work.** `scim.yaml` with a role the
metadata does not declare, without `donat.auth_user` tracked, or with a role
that cannot select `user_id` and `user_email` is refused at deploy time. So
is a `default_role` nothing declares, and a role that is also the
unauthorized role. The routes are listed in `/scim/v2/ServiceProviderConfig`
as what they are: no groups, no bulk, no sort, no password change, no ETags,
and `filter` limited to `userName eq` and `id eq`. `externalId` is not kept: providers match people by `userName`.

**What the deployment must bound, and what the engine adds.** A permission
with `filter: {}` hands the provider every row, operators' included, and a
provider that can re-address an operator's row can recover its password at
the new address. So the provider's permissions are bounded to the people it
manages: the default deployment shows how, and its app test proves the
refusal. On top of the permissions, the engine:

- matches addresses case-insensitively;
- makes creations of one address take turns on a replica;
- never lets a PATCH's `emails` re-address a person (only `userName` does);
- never lets sign-up or single sign-on give the provider's role;
- journals every SCIM call.

## Alternatives

| Option | Why Not |
|--------|---------|
| SCIM routes with their own write path into `auth_user` | A management API with its own rules is what ADR 014 forbids; two places would decide who a person is |
| Accept a static bearer token from `scim.yaml` | A shared secret that names no row and cannot be revoked per provider; the engine has access keys for exactly this |
| Let any role that can write `auth_user` use SCIM | The panel's operator would gain a second protocol nobody reviewed; one role, named for the integration, is what an auditor can read |
| Groups as roles in the first slice | Group membership maps many-to-one onto a single `user_role`; it needs its own decision (which group wins) and is a later slice. Decided in [[decisions/035-a-scim-group-is-a-declared-role-and-the-group-a-person-joined-last-wins]] |
| Delete the row when the provider says `active: false` | Providers deactivate before they delete, and a blocked row keeps the person's history; `DELETE` stays a delete, under the delete permission |

## Consequences

*Amended by [[decisions/035-a-scim-group-is-a-declared-role-and-the-group-a-person-joined-last-wins]]:
groups are served, each a declared role; the "no groups" below is superseded.*

An identity provider can create, rename, deactivate and delete people with
nothing beyond a role and its permissions, and an analyst can read in one
file who it may touch. A leaver's sessions end on the provider's word. What
is not served: groups, bulk, sorting, the `password` attribute, and filters
beyond equality on three attributes. A provider that needs more is told so by
`ServiceProviderConfig` rather than half-served. The tenant is the caller's,
like every other write, so a provider's key belongs to one tenant.
