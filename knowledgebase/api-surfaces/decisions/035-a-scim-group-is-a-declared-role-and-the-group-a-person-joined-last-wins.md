---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[api-surfaces]]"
---

# A SCIM group is a declared role, and the group a person joined last wins

Amends [[decisions/032-scim-is-a-protocol-over-the-users-table-answered-to-one-declared-role-under-its-permissions]].

## Context

ADR 032 served SCIM Users and left groups out: "Group membership maps
many-to-one onto a single `user_role`; it needs its own decision (which group
wins)". A company decides what people may do by putting them in directory
groups ("Engineering", "Support"), and its identity provider pushes those
groups and their members over SCIM. Without groups, an operator copies those
decisions into `user_role` by hand, and a person moved between teams keeps
their old access until somebody notices.

A person here has exactly one role
([[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]]
keeps it one column on purpose). A directory lets a person be in many groups.
Something has to give.

## Decision

**A group is a declared role.** `scim.yaml` lists the groups a provider may
fill, each the display name the provider shows and the role it means:

```yaml
role: provisioner
default_role: employee
groups:
  - { name: Engineering, role: engineer }
  - { name: Support, role: support }
```

The group's SCIM `id` is its role's name: stable, readable, and the same in
every provider. Its members are the people whose `user_role` is that role,
as the provider's select permission lets it see them. A provider never
creates, renames or deletes a group: `POST /Groups` and `DELETE /Groups/{id}`
answer SCIM's 403, a different `displayName` answers 400 `mutability`, and
`ServiceProviderConfig` says so in an extension
(`urn:donat:params:scim:schemas:extension:2.0:ServiceProviderConfig`), with
the declared groups' names and roles. Without `groups:`, no `/Groups` route is
served, as before.

**A person is in at most one declared group, and the last change wins.**

- Joining a group sets `user_role` to its role, which takes the person out of
  any other declared group.
- Leaving the group they are in sets `user_role` to `default_role` (to no
  role when none is declared).
- Leaving a group they are not in changes nothing, so a provider that sends
  "removed from Engineering" after "added to Support" leaves the person in
  Support.

A directory that keeps somebody in two declared groups therefore sees them in
the one it changed last. The deployment avoids the question by declaring
groups that do not overlap, or by an inherited role for the people who need
both; the engine does not rank groups. A ranking would be a second place that
decides a person's role, and an analyst could no longer read it from one
column.

**Every change is a GraphQL update under the provider's session.** A PATCH
(`add`, `remove`, `replace` of `members`, with or without a path, as Entra
ID, Okta and Google send them) or a PUT is turned into the set of people who
join and the set who leave. Both are written by one mutation of at most two
updates on `donat.auth_user`, planned like any request under the provider's
session and run in a transaction the SCIM route holds. So the role's update
permission decides everything: its row filter (a provider never reaches an
operator), its columns (it must hold `user_role`), and its check (it may only
give the roles the check admits). A person the provider cannot see is refused
with 400 `invalidValue` before anything is written. The transaction commits
only when each update returns every person it was meant for: one the update
filter leaves out (a tenant, a session variable, anything narrower than the
select filter) makes the whole change a 403 that names them, and nothing is
written. A provider is never told a removal happened that did not. A refusal
from GraphQL becomes SCIM's error the same way.

A Group lists at most 10,000 members; past that the answer is 400 `tooMany`,
asking for `excludedAttributes=members`, never a list cut short, because a
replacement computed from a short list would leave whoever is past the cut in
the group. Lists filter by `displayName eq`, `id eq` and `members eq`, alone
or joined by `and` (Entra ID asks `id eq "…" and members eq "…"`). A User
gains a read-only `groups` attribute. Each call is journalled like any other
SCIM call.

**Validate refuses a group that could not work.** Beyond ADR 032's checks,
`scim.yaml` is refused when a group:

- gives a role the metadata does not declare;
- shares its role or its name (case-insensitively) with another group;
- gives `scim.role` itself, or `default_role` (nobody could leave it);
- gives a role the provider's update permission could not set, because it
  lacks `user_role`, presets another value, or its check refuses the role;
- gives a role the provider's update or select filter hides (nobody could
  leave it, or its members could not be listed).

It is also refused when the fallback (`default_role`, or no role) is a value
the update permission could not set or the select filter hides (a leaver
must still be seen), and when the provider's select permission carries a
`limit` (a group's members are everybody with its role). A group whose role is
`DONAT_GRAPHQL_UNAUTHORIZED_ROLE` stops the boot. The check reads the
permission's expressions for `user_role` alone; an expression that depends on
anything else (a tenant, a session variable) is left to the request.

**A role change ends the person's sessions, at once on the replica that made
it.** ADR 014 already ends a session whose row no longer holds its role. A
replica reuses what it read about a row for a few seconds; the SCIM routes
now drop that for every person they change (a block over `/Users` included),
so the person's next request is refused and they sign in again under the new
role.

## Alternatives

| Option | Why Not |
|--------|---------|
| Rank groups (`priority:`), the highest wins | A second rule beside `user_role` that decides a role; the person's membership elsewhere would have to be stored to recompute it, which is a group table the engine does not have |
| Several roles per person | ADR 014 rejected it; one role is what an operator and an analyst read |
| Let the provider create groups, each a new role | A role exists because permissions are declared for it; a group without them could do nothing, and with them it is a deploy-time change |
| A group table of the engine's own | A second authority over who may do what, written by an integration; the users table under permissions already says it |
| Group id as a UUID derived from the role | Opaque for no gain: the role's name is already stable, and a reader of a provider's log recognises it |
| Keep the groups out of `ServiceProviderConfig` | The panel, answered to an ordinary role, has no other way to learn the declaration short of a new endpoint; the names are the deployment's vocabulary, not anybody's data |
| Keep what the update reached and answer 403 for the rest | A provider retries a change already half applied, and believes a removal that did not happen; SCIM's PATCH is all or nothing (RFC 7644 §3.5.2) |
| The panel reads groups from `/scim/v2/Groups` | The routes answer the provider's role only (ADR 032); the panel reads the declaration from the public discovery document and the counts through GraphQL under its own role |

## Consequences

A company's directory groups decide what its people may do here, with one
file and the permission that already bounds the provider. A team move in the
directory is a role change here, and the old session ends with it. What is
not served: groups the provider invents, nested groups, a person in two
declared groups at once, and filters beyond equalities on `displayName`, `id`
and `members` joined by `and`. A
directory that needs overlapping groups is told, by the behaviour this ADR
names, that the last change wins.

The declared groups' display names and the role names they give are public:
`ServiceProviderConfig` is answered without a session (RFC 7644 §4 makes the
discovery documents readable before authentication, and providers read them
so), and its extension lists them. That is a deliberate disclosure of the
deployment's role names to anybody who can reach `/scim/v2`, accepted
because a role grants nothing without a verified session and the panel needs
the list to show it. It never lists who is in a group: membership is
answered only to the provider's role. A deployment that cannot accept role
names being visible keeps `/scim/v2` off the public network.
