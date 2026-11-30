---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[platform]]"
---

# A list declares what it opens on, and where its records are read

## Context

The panel's people screens are the generic resource screens with a
`presentation` beside each resource (ADR platform/005, amendment of
2026-11-29; ADR platform/007). Adopting a gateway dashboard's composition for
them — studied for what its pages show and how they open, not for its look —
asked for things the generic list and record could not yet be told: open the
users newest first, open the invitations on the ones still waiting, filter
people by the roles they already have, narrow the sign-in journal to a period
and read an entry beside the feed, list a person's access keys on their page.

Two rules bound the answer. A screen never finds out what a resource is from
its name (ADR platform/005): the generic list and record (`resource-list.tsx`,
`resource-show.tsx`) never spell `users`, `keys` or `journal`, and the shell
names them only to pick a sidebar icon. A screen about one thing may name where it links — the
Provisioning screen's group count names the Users list and its `user_role`
column — because that link is the screen's own subject, not a guess at what a
resource is. And the agent and settings screens, built at the same time,
link into these lists and into one another, so a list's address is a
contract other screens write.

## Decision

**Each behaviour is a declaration in the resource's `presentation`
(`stands/types.ts`), and the generic screens read it.** The people resources
(`stands/people.ts`) are its only users today:

| Setting | What it says | Why it is declared |
|---|---|---|
| `facets: [{ field, options: 'distinct', none }]` | A faceted filter whose options are the values the rows already hold, read once with `distinct_on`, plus "No role" for none | A role has no fixed set the panel could know (no roles surface, ADR 007); the page that happens to be loaded is not the set either |
| `defaultSort` | The order the list opens in when its address names none, shown on the column like a sort somebody picked | Somebody just invited sits where the person who invited them looks |
| `defaultView: { filters, empty }` | The filters it opens with, Reset returns to, "Show all" leaves, and what is said when nothing matches them | The invitations screen is asked "who still has a link out"; an accepted one is history |
| `searchLabel` | The search box's words when it searches more than one field | The journal is searched by the person or by the address typed |
| `timeRange` | A moment field the toolbar narrows to today, 24 hours, 7 or 30 days, its name in the address | "What happened last night" is one pick, the same control as Calls' |
| `inspect` | Open a record in the inspector beside the list under this URL parameter, not on a page of its own | Events are read in passing, one after another (with `j` / `k`) |
| `related: { columns, note }` | What a record page's card of these records shows, and one sentence it says once | A person's keys say once that the person issues them |
| `ended` | A record that has ended, drawn muted wherever it is listed | A revoked key stays visible for 30 days, muted |
| field `meta: { expiry: true }` | A moment said as an expiry in words ("Expires in 3 days"), the exact time in its tooltip | Whether a link still works is the fact, not its timestamp |
| `nav: false` (on the resource) | Listed in no sidebar group and never landed on; its list is reached from the record card's "View all", filtered to that record | A person's access keys are read on that person's page; a fourth Access screen of everybody's keys is not what the spec asked for |

**A list's address is the contract a link writes, in the list's own form.**
A link from another screen writes the filter the way the list's control
writes it, so the list opens with the control showing it, not only with the
rows narrowed: Provisioning's group count opens Users with
`user_role in [<role>]`, the Role facet's own node (`withFacet`), never a
second `eq` spelling. The agent screens name their parameters as the engine's
arguments (`?tool=`, `?subject=`, `?cube=`) and link into Calls through one
`callsLink`. Each link has a test that follows it and reads what the screen it
lands on asked the engine (`panel/deep-links.test.tsx`,
`panel/access-screens.test.tsx`).

**What the panel reads is still a deployment's declaration.** The keys list
reads `donat.auth_key` through `deploy/metadata`'s `donat_auth_key.yaml`
(select-only for `operator`, the row holds no secret), and the journal is
searched by person through an object relationship `user` on
`donat_auth_event.yaml`; each has the refusal test beside it.

## Alternatives

| Option | Why Not |
|--------|---------|
| Branch on the resource name in the list and the shell (`if (name === 'keys')`) | Breaks ADR 005's rule; the next application with a table read only from its parent would need code |
| Drop the keys resource and draw a person's keys in a people-only component | Loses the generic related card, its "View all" and paging, and the same record page every other relation gets |
| A `presentation.hidden` that also removes the route | The card's "View all" leads to the list filtered to one person; that list must stay reachable |
| Let a link write any filter that narrows the rows (`eq`) | The list then shows no facet picked, so the person cannot see or undo why the rows are few |

## Consequences

The generic list gains eight presentation settings and the resource one value
of `nav`, each with a test in `panel/access-screens.test.tsx` or
`app.render.test.tsx`, and none naming a resource. A stand that declares none
of them gets the list it got before. A link into a list is only as good as
its agreement with that list's control, which is why each link has a test that
lands; changing a control's node shape (`in` to something else) breaks the
links' tests, not silently the links.
