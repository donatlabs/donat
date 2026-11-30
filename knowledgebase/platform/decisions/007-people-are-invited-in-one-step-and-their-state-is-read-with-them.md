---
type: decision
status: accepted
date: 2026-11-30
features:
  - "[[platform]]"
---

# People are invited in one step, and their state is read with them

## Context

The panel's people screens were the generic resource screens over
`donat.auth_user` and `donat.auth_invitation`. Letting somebody in took
four steps: make the person, make an invitation for them on another screen,
open it, copy its link. The list said Active or Blocked and nothing else, so
it could not tell somebody who had never got in from somebody who signs in
daily. Resetting a password and blocking somebody were fields in an edit form.

The dashboards people compare an engine's panel with — an AI gateway's admin
UI was the reference — do this in one step: an Invite button, an address and
a role, then the link with a copy button. They list each person's state and
put a password reset, a block and a copy of the id in the row menu. That is
the experience adopted here. The engine stays as it is: people are still a
table under the operator's ordinary permissions (ADR api-surfaces/014), and
there is no management API.

## Decision

**One Invite dialog makes the person and their invitation, and shows the
link.** The dialog block's "Invite people" dialog (dialog-1): address, name,
role, then the link with Copy and how long it works. The engine has no nested
inserts, so both are inserts in one GraphQL document, which the engine runs
as one transaction — a refused invitation leaves nobody half-made
(`donat_auth_invitation_test.yaml` holds the engine to that). The person's
`user_id` is a fresh UUID chosen by the panel, which the operator's insert
permission already allows, in the same shape the table's default produces.

The table holds an address once only among people with a password, so the
engine does not refuse a second invitation for an address that is already
here — it would make a second person, and a later single sign-on could land
on either. The dialog looks the address up first (case-insensitively, as the
table's own index compares) and offers that person's page instead. That
lookup and the insert are two requests, so two operators inviting one
address in the same second can still make two rows; closing that is a
constraint over every row, which the table deliberately does not have.

**The roles offered are the roles people here already have.** The panel
cannot read which roles a deployment declares; a roles surface would be new
engine API. So the dialog offers the existing roles, most common first, with
how many people have each, and "Another role…" to type one. The engine signs
somebody in only for a declared role, which the field's description says.

**A person's state is read in the same request as the person.** Two
relationships on `donat_auth_user` — `invitations` (foreign key) and `events`
(manually mapped, because the journal keeps an event after its person is
deleted) — give each row its newest open invitation and its newest sign-in.
A relationship grants nothing: the provisioner, which may read people but
neither far table, is offered neither field. From those the list says
Invited, Invitation expired, Active or Blocked, and shows the last sign-in.
Accepting an invitation counts as getting in. Only an operator's links
(`purpose: invitation`) make somebody Invited, and the newest one that still
works is the one shown.

The people screens now **require** these relationships: the panel selects
them on every read, and the engine refuses a document naming a field the
role is not offered. The panel ships in the same image as the default
deployment's metadata, so the two move together; a stand whose role reads
people but neither far table, or metadata older than these relationships,
gets a people screen that does not load.

**A new sign-in link is an invitation, not a recovery link.** An operator
makes invitations; a recovery link is one the person asks for themselves, and
the operator is deliberately not granted `purpose` (the invitation tests say
so). The accept page already handles the case, and the link's dialog says
that the current password keeps working until it is used.

**Blocking is confirmed, and waits behind "…".** A record's header shows its
pinned actions as buttons — the link — and the others behind a menu, so the
title is not squeezed. The confirmation says what stops working and that it
can be undone.

The panel gained three generic hooks for this, none naming a resource: a
mapping's `derive` (values worked out from related rows, merged into each
row), a presentation's `create` (a dialog registered by name in place of the
generic create form) and `unsortable` (derived columns the engine cannot
order by), plus dialogs an action opens by name (`registerModal`). A resource
names its sidebar group with `nav`; the engine's people are under Access.

## Alternatives

| Option | Why Not |
|--------|---------|
| A nested insert (`object: { user: { data } }`) | The engine does not offer nested inserts; adding them for one dialog is engine work with its own conformance surface. Two root fields in one document are already atomic. |
| Two requests, person then invitation | A failure between them leaves a person with no link and a dialog that cannot say what happened. |
| Granting the operator `purpose` so the panel makes recovery links | Reverses a deliberate permission: a recovery link is the person's own request, and is journalled as such. |
| A roles endpoint so the dialog can describe each role | New engine surface for the panel; recorded as the next step (a read-only roles and permissions screen, settings-10) rather than done here. |
| Status from a separate count query per person | N requests per page; the relationships answer in the one statement the list already sends. |

## Consequences

Inviting is one dialog; the list shows who is still waiting and who has
never got in; a reset link and a block are in the row menu and on the
person's page. The Invite dialog replaces the generic create form, so a role
that may insert people but not invitations makes nobody from the panel, and
a tenant is set on the person's edit form rather than when inviting. The last
sign-in is the journal's: somebody who only uses access keys, or last signed
in before the journal existed, shows none. The default deployment's metadata grows two relationships and
three tests beside them. The role list is only as good as the people already
there — a deployment's first person of a new role is typed — until the
engine can say which roles it declares.

## Drawn with the panel's shared pieces

Merged with the screen-consistency pass (ADR platform/005), the people
screens keep this behaviour and draw it with the panel's primitives:

- A link made once — the Invite dialog's, a new sign-in link's, a new
  invitation's from the generic form (`presentation.created`) — is one
  `CopyField`: dialog-1's copy-link row with `CopyButton`, and how long it
  works through `When`.
- Blocking and unblocking are `ConfirmDialog`; a refusal is said inside it.
- The four states are also the list's Status facet. Each is a condition over
  the same two relationships (`op: some` in a list filter, a relationship in
  the engine's bool expression), and a test runs the conditions and the badge
  over the same people so they cannot drift apart.
- "Copy user ID" is every list's and record's own menu item, named by the key
  field's label, so the stand does not declare it a second time; a record's
  header has one "…" holding the unpinned actions, Copy ID and Delete.
- The Access group obeys what the role may read like every other sidebar
  group: a role that reads none of its tables sees no Access group.
