---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[platform]]"
---

# The panel looks like the design system, and its screens are ours

## Context

`apps/ui` rendered every screen through `@refinest/ui-shadcn`: a compiled kit
of shadcn primitives (Radix-based) plus whole screens — a resource list with
filters and saved views, a record page with tabs, a form engine, field
renderers. The panel's look was whatever that kit shipped, its tokens were
copied by hand into `styles.css`, and its components were compiled, so no
design decision could reach them except a colour variable.

Two things changed. The kit's author stopped maintaining it, so it is a
dependency with no future. And the product now has a design system — "Donat",
kept in DS Manager (shadcndesign.com) as a shadcn `base-nova` system: tokens,
fonts, radius, component styles, and application blocks (sign-in, settings,
tables, description lists, forms, empty states). The ask was that the panel
follow it in its components and its patterns, not only its colours.

The kit's sources were recoverable from its published sourcemaps (132 files,
about 27 000 lines), so porting it was an option.

## Decision

**The design system is the source of every visual decision.** It is installed
into `apps/ui` with the shadcn CLI from its published registry
(`components.json`, `src/components/ui/*`, the theme in `src/styles.css`);
those files are the system's and are changed in DS Manager and reinstalled,
not edited here. The panel's own code uses only those components and tokens.

**The screens are written for this panel, on the system's patterns, in
`src/panel/`.** List (the table block: search, bordered table with a muted
header, row menu, rows-per-page pager), record (the description-list block),
form (the form block: a card of labelled `Field`s with description and error,
actions in the footer), empty/error/loading states (the empty block), the shell
(the system's `Sidebar`), and the screens outside the shell (the sign-in block).

**The headless half of refinest stays** — `@refinest/core`, `react`,
`field-types`, `context`: the registry the stands declare resources in, URL
list state, data hooks, actions. It has no look, its version is pinned, and
the data provider (`src/data/donat-data-provider.ts`) is written against it.
Only `@refinest/ui-shadcn` goes.

What a form sends is decided in one place (`src/panel/resource-form.tsx`):
create sends only what was typed; edit sends every field the role may update,
an emptied one as `null`; a create-only field is shown read-only on edit
rather than offered and silently dropped.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep the kit, map the system's tokens onto it | Colours and radius only. Component styles, the system's patterns and its blocks never reach compiled components, and the kit is abandoned. |
| Port the kit's recovered sources and restyle them | 22 000 lines in the transitive closure, most for features this panel does not use (saved views, wizards, a docs panel, rich text, files). Restyling would leave two vocabularies side by side and keep a fork of a dead project alive here. |
| Install the system's components next to the kit | Two Buttons, two Inputs: the screens built by the kit would keep its look, so the panel would be less consistent than before. |
| Drop refinest entirely | Re-implements the registry, URL state and data hooks for no visible gain. Possible later; nothing in `src/panel` depends on more than its hooks. |

## Consequences

The panel looks like the product, in light and dark, and a change made in DS
Manager reaches every screen with one reinstall. The screens are ~1 500 lines
of code we read and own instead of a compiled dependency.

What we pay: the screens cover the field kinds stands declare today (string,
email, number, boolean, date-time, relation) and the list features the panel
uses (search, sort, paging, row actions). A stand that needs a new kind — an
enum, a file — needs it added in `src/panel/`, where the kit would have had
one. The installed system also brings its whole component set and their
dependencies (charts, code highlighting) whether or not a screen uses them;
the bundler drops what is not imported, the lockfile does not.

The registry URL that installs the system names the DS Manager account, and
this repository is public, so the account is not committed: `components.json`
names the registry `@citrus` with `${DONAT_DS_ACCOUNT}` in its URL, which the
shadcn CLI expands from the environment. A machine that works on the panel
sets `DONAT_DS_ACCOUNT` once (shell profile and Claude Code's user `env`);
without it `shadcn add @citrus/<block>` fails instead of reaching anything.
The `ds-manager` MCP server's `install_commands` still gives the full command.

## Amendment, 2026-11-29: blocks are the reference, and a stand declares how a record is presented

Each screen now follows a named DS Manager block (CLAUDE.md, "The Design
System Is the Reference"; `src/design-system.test.ts` refuses a screen that
names none): lists the table block (table-1) with its whole toolbar — search,
faceted filters, reset, a View menu for columns, row selection with a bulk
bar, a status column; records the record view block (view-4) — header, line
tabs with one tab per resource pointing at the record, summary cards, a
details column; the account the account block (account-1).

What those blocks show that a resource definition does not say — what names a
record, the line under it, whether it is a person with an avatar, its state as
a badge, which fields deserve a tile — is declared per resource as a
`presentation` next to its definition (`stands/types.ts`), never inferred
from a resource's name in a screen. A status may `cover` a field (a person's
"Blocked"), so the list does not say it twice and the field stays filterable.

Not taken from the blocks: facet counts (the engine's users table has
aggregates off, so a count would be a second query per facet), and bulk
actions beyond delete (no stand declares one yet).

## Amendment, 2026-11-30: one primitive per pattern, and gates that only shrink

Three reviews of the screens found the same thing drawn several ways: three
pagers, two table frames, five date formats, five empty states, four card
heads, ids cut to eight characters in code, and a header Refresh that reached
none of the agent or settings screens. Each pattern now has one primitive in
`src/panel/`, built from the block it names, and the screens are rebuilt on
them:

| Pattern | Primitive | Block |
|---|---|---|
| Page frame and header (centred `max-w-6xl`, badge beside the title) | `Page`, `PageHeader`, `Section` (`page.tsx`) | section-header-3, table-header-2 |
| Card head | `SectionCard` (`page.tsx`) | settings-11 |
| List / breakdown | `DataTable`, `BreakdownTable`, `ShareBar` (`table.tsx`) | table-1, workspace-2 |
| Paging, time window | `Pager`, `useCursorPages`, `useStepBackWhenEmpty` (`pager.tsx`); `RangeSelect`, `useTimeWindow` (`time-window.tsx`) | table-1, workspace-2 |
| Moments and numbers | `formatWhen`, `formatNumber` (`format.ts`), `<When>` (`when.tsx`) | table-1 |
| Ids, secrets, people | `IdValue`, `SecretValue`, `CopyableValue`, `CopyField` — a value made once, to copy (`ids.tsx`), `PersonCell` (`person.tsx`) | settings-11, table-1, dialog-1 |
| States | `StatusBadge` (icon override, `info` tone), `YesNoBadge` (`presentation.tsx`); `EmptyState` with `items` / `filtered` (`states.tsx`) | table-1, empty-section-2 |
| Confirming, detail | `ConfirmDialog` (`confirm.tsx`), `Inspector` (`inspector.tsx`) | dialog-1, agent-8 |
| Refresh | `useRefreshable` (`refresh.tsx`): every loader registers, the shell's button calls them and spins while any loads | app-shell-4 |
| A notice a group of screens says under its header ("calls wait for your approval") | `PageNotice` (`page.tsx`), provided once where the group is mounted (`AgentGate`) | workspace-1 |
| Read-only, said where the thing is drawn | `DeclaredIn` (`declared.tsx`): a lock and the file or environment that declares it, how it changes in the tooltip | section-header-3, settings-11 |
| Filters a list takes, in the URL | `useUrlFilters`, `FiltersSheet`, `FilterChips`, `FilterLink`, `filteredHref` (`filters.tsx`): one URL parameter per engine argument, so a link from another screen lands filtered | table-header-1, table-1 |
| Figures over time | `StackedBars` (legend toggles, a click drills down), `Sparkline`, `utcDays` (`stacked-bars.tsx`): Calls' Totals, Unanswered, Numbers, the overview and a person's calls draw the one chart | workspace-2, card-10 |
| A person's calls on their page | `SubjectCalls`, `SubjectCallsTile` (`subject-calls.tsx`): drawn only where the role reads every call (`useSharedJournal`) | workspace-2, table-1, view-4 |
| A value made once, to copy | `CopyField` (`ids.tsx`): the invitation and sign-in link dialogs. The account page's new-key dialog keeps a field of its own that reports the copy back, because its Done asks first while nothing was copied | dialog-1, settings-8 |
| Connecting an AI client | `CLIENTS`, `clientSnippets`, `ClientSnippetBlock` (`client-snippets.tsx`): one client list and one format per client, in two modes — signing in (Settings › Assistants) and an access key just issued (the account's new-key dialog, which adds `curl`) | settings-11 |
| Copying with words ("Copy link") | `CopyButton` with `text` (`ids.tsx`): the same button as the bare icon beside a value; Numbers' and the agent screens' copy-link buttons | section-header-3, dialog-1 |
| Reading one item after another | `useStepThrough` (`inspector.tsx`): `j` / `k` beside an open inspector — the sign-in journal and the approvals inbox, which steps over a call just decided | agent-8 |

Words two screens say alike live in a module that is not a screen, since no
module but the routes imports an agent screen (`src/design-system.test.ts`):
how a call ended, how long it took and on which UTC day (`CALL_STATUS`,
`OUTCOME_SERIES`, `averageTime`, `utcDay` in `call-outcomes.ts`), whether the
role reads everybody's calls, so that a link to one person's calls is drawn
only where it lands on them (`useSharedJournal`, the same file), why a
question went unanswered (`REASONS`, `REASON_SERIES` in
`unanswered-reasons.ts`), and the one address of the Calls screen narrowed to
a tool, a person or a window (`callsLink` in `agent.tsx`), which the overview,
Unanswered, Servers, Provisioning, Knowledge, Memory, Approvals and a person's
page all link through.

Whose records a session's subject names is declared, like the rest of a
record's presentation (`presentation.subjects` on the people resource),
never found by a resource's name.

The rules that keep it so are in `src/design-system.test.ts`: no id or date
cut in code, no fixed locale, no agent screen importing another, `min-h-svh`
only in the frame outside the shell, `role="alert"` only in `FormError` and
`ErrorState`, a ruled card head only through `SectionCard`, and each agent
screen titled with its nav label. A rule written while screens still broke it
lists them, with a count, as an allowlist the rebuild empties; the comparison
is exact, so a fixed screen must leave the list in the same change.

## Amendment, 2026-12-01: a list of things to choose between is cards, and a stand groups its screens

A hosted console showed its plans as a table — the list block, with a
"Bought here" column — when what the person does there is choose one. A
declared resource may now say `offer` (`stands/declared.ts`): its list is
the pricing block (pricing-section-1) — each record a card with its name,
the `subtitle` line, its price large, its `features` as a checked list (a
number with its label, a yes/no only when yes), and its declared actions as
the card's button. `offer.current` names where the person's own choice is
read (the first row of another declared resource, with `otherwise` for a
person who has no row yet) and marks that card instead of offering it.
Nothing about plans is named in the panel: the console declares it in
`stands.json`, and the role's permissions decide every row and action as
they do for the table.

Not taken from the block: the monthly/annual switch (a plan here has one
price) and the coloured name of the highlighted plan (lime on white is not
legible; the border and the badge say it).

A declared resource may also name its sidebar `group`; the shell already
groups by first appearance, so a console of eighteen tables reads as
Organizations, Releases and Billing instead of one "Data" list.

A declared resource may also name its `icon`, from a closed set the panel
draws (`layout/resource-icons.ts`; an unknown name refuses the declaration).
It marks the sidebar entry and the record page's header, where every record
had carried the same database glyph. With `nav: false` on the resources
that only make sense inside one record — and the record page already giving
each a tab — a stand's sidebar can be a handful of entries rather than one
per table: the hosted console's is Organizations, with everything about an
organization as its tabs.
