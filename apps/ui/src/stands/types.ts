import { defineResource } from '@refinest/field-types';
import type { ResourceMapping } from '../data/donat-data-provider';

/**
 * A **stand** is one donat deployment seen through one role.
 *
 * The role is part of the identity of a stand, not a setting inside it,
 * because this engine has no admin role: the panel *is* a role, and what it
 * can see is exactly that role's per-role permissions. Two roles against the
 * same endpoint are two stands, and that is the honest description — they show
 * different data and can do different things.
 */
export interface Stand {
  /** Stable key; used in storage and as the app runtime's remount key. */
  id: string;
  label: string;
  /** Where this deployment serves GraphQL. Relative stays same-origin. */
  graphqlUrl: string;
  /** The role every request from this stand asserts. */
  role: string;
  /**
   * Sidebar groups this stand's resources join by name. Registered before the
   * resources, so every `group:` reference resolves against one that exists —
   * an unresolved reference rejects the whole app definition at startup.
   *
   * A group name shares a namespace with the resource names: a group called
   * `orders` beside a resource of that name sends `hrefFor` into infinite
   * recursion, because it resolves the group first and then to its own first
   * child forever.
   */
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  groups?: any[];
  /** What the panel offers for this stand. */
  resources: StandResource[];
}

/**
 * A condition on a list, in the framework's filter shape: a field compared
 * with a value, or several of them joined. What a status option or a link to
 * a filtered list asks the engine for.
 */
export type ListFilter =
  | { field: string; op: string; value?: unknown }
  | { and: ListFilter[] }
  | { or: ListFilter[] }
  | { not: ListFilter };

/** One state a person can filter a list by: its badge, and the condition that finds it. */
export interface StatusOption {
  label: string;
  tone: StatusTone;
  /**
   * The rows in this state. `now` is the moment the option was picked, for a
   * state that depends on the clock ("Expired": not accepted, and its
   * `expires_at` before now).
   */
  where: (now: Date) => ListFilter;
}

/**
 * How a record of a resource is presented: what names it, what sits under
 * the name, its state at a glance, and the few facts worth a tile. Read by the
 * list (first column, status column) and the record page (header, tiles).
 *
 * A declaration, like the resource definition beside it: the screens never
 * branch on a resource's name. Everything is optional — a resource that
 * declares none is listed and shown by its display field alone.
 */
export interface Presentation {
  /** One sentence under the list's title: what these records are. */
  description?: string;
  /** One sentence in the create dialog: what making one does. */
  createDescription?: string;
  /**
   * One sentence in the list's empty state: where these records come from
   * ("The engine writes an entry at every sign-in"). Said for a resource
   * nobody here creates as much as for one they do.
   */
  emptyDescription?: string;
  /**
   * What deleting one does, in a sentence or two, said in the confirmation
   * before it ("They can no longer sign in, and every session they hold
   * ends."). The screens add that it cannot be undone.
   */
  deleteDescription?: string;
  /**
   * Deleting one asks the person to type its name first: for records whose
   * loss somebody feels — a person's account.
   */
  typeToDelete?: boolean;
  /**
   * How the list is laid out: `table` (table-1, the default), or `activity`
   * (list-2) — a feed grouped by day, for records that are events in time
   * and are read rather than worked on. `activity` needs `at`.
   */
  layout?: 'table' | 'activity' | 'offers';
  /**
   * With `layout: 'offers'` (pricing-section-1): each record is a card
   * somebody chooses between — a plan — with its title, the `subtitle` line,
   * `price` large, `features` as a checked list (a number is said with its
   * label, a yes/no only when yes) and the record's actions as its button.
   * `current` names where the person's own choice is read — the first row
   * of `resource`, its `field` — and marks that card with `label` instead of
   * offering it again (`current.otherwise` when there is no such row yet: a
   * new account is on Free). `otherwise` is said on a card with no action.
   */
  offer?: {
    price: string;
    features: string[];
    current?: { resource: string; field: string; label: string; otherwise?: string };
    otherwise?: string;
  };
  /** With `layout: 'activity'`: the field holding when each record happened. */
  at?: string;
  /**
   * Something made once and shown once, right after the record is created —
   * settings-8's "Copy your new key now": the record's page is not where the
   * person needs to be next, the value is (an invitation's link).
   */
  created?: {
    title: string;
    description: string;
    /** What the value is, for the copy button: "invitation link". */
    label: string;
    value: (record: Record<string, unknown>) => string;
  };
  /** The field that names a record; falls back to the display field. */
  title?: string;
  /** A second line under the name (an email under a person's name). */
  subtitle?: string;
  /** Initials in a round avatar, for records that are people. */
  avatar?: boolean;
  /**
   * These records are the people a session names: a token's subject is a
   * record's id here. The agent screens draw a subject through this resource
   * (name and address) instead of as a bare id. One resource of a stand, at
   * most, declares it.
   */
  subjects?: boolean;
  /** The record's state as one badge. `tone` picks the badge's look. */
  status?: {
    /** The column's heading. */
    label: string;
    /**
     * Fields the status already says (a person's "Blocked" is their status).
     * Neither their list columns nor their rows in a record's details are
     * drawn, so no screen says it twice beside the badge; they stay
     * filterable, and editable in the form.
     */
    covers?: string[];
    of: (record: Record<string, unknown>) => { label: string; tone: StatusTone };
    /**
     * The states a person can filter the list by: table-1's Status facet.
     * Omitted, the status is shown and not filtered by.
     */
    options?: StatusOption[];
  };
  /** Fields shown as summary tiles at the top of the record page. */
  highlights?: string[];
  /**
   * Fields worked out from related rows (see `ResourceMapping.derive`): shown
   * like any other, but the engine has no column to order the list by them.
   */
  unsortable?: string[];
  /**
   * A dialog of the stand's own in place of the generic create form, for a
   * resource where making a record is more than one row — inviting a person
   * makes them and their invitation together. `label` names the list's
   * button ("Invite"); `dialog` is the name it was registered under
   * (`registerCreateDialog`), and it opens at the same `/<resource>/create`
   * address the generic one does.
   */
  create?: { label: string; dialog: string };
  /**
   * Facets whose options are the values the rows already hold — table-1's
   * faceted filter over a column with no fixed set (a person's role). The
   * options are read once, `distinct_on` the column; `none` names the rows
   * with no value ("No role") and is offered only when there are some.
   */
  facets?: Array<{ field: string; options: 'distinct'; none?: string }>;
  /**
   * The order the list opens in when its address names none — the newest
   * person first. Shown on its column's header like a sort somebody picked.
   */
  defaultSort?: { field: string; direction: 'asc' | 'desc' };
  /**
   * The filters the list opens with when its address names none, search
   * included: the question the screen is mostly asked ("which links are
   * still out?"). Reset comes back here; "Show all" leaves it. `empty` is
   * said when nothing matches them.
   */
  defaultView?: { filters: (now: Date) => ListFilter[]; empty: string };
  /** The search box's own words, when it searches more than one field. */
  searchLabel?: string;
  /**
   * A field holding a moment the list can be narrowed to — today, the last
   * 24 hours, 7 or 30 days — from the toolbar (workspace-2's period select).
   */
  timeRange?: string;
  /**
   * Open a record in agent-8's inspector beside the list, under this URL
   * parameter, instead of on its own page: for records read in passing,
   * one after another (an event in a journal).
   */
  inspect?: string;
  /**
   * What a record page's card of these records shows, when they are listed
   * on the page of the record they point at: which columns (by default the
   * first three), and one sentence it says once.
   */
  related?: { columns?: string[]; note?: string };
  /** A record that has ended (a revoked key): drawn muted wherever it is listed. */
  ended?: (record: Record<string, unknown>) => boolean;
}

/**
 * How a state reads: `positive` (a check), `waiting` (a clock), `negative`
 * (destructive), `neutral` (ended or off, a dash) and `info` (an event worth
 * naming, no judgement and no icon).
 */
export type StatusTone = 'positive' | 'neutral' | 'waiting' | 'negative' | 'info';

/** One registry resource together with how it reaches the engine. */
export interface StandResource {
  definition: any;
  name: string;
  /**
   * The sidebar group the resource is listed under. Absent is `Data`, where
   * an application's own tables go; the engine's people go under `Access`.
   * `false` lists it in no group and never lands on it: its records are read
   * where they belong — a tab and a card on the record they point at (a
   * person's access keys on their page) — and its list is still reached from
   * that card's "View all", filtered to that record.
   */
  nav?: string | false;
  /** The sidebar entry's icon, by name (`layout/resource-icons.ts`); a table when absent. */
  icon?: string;
  /**
   * The records the rest of the stand is about (a console's organizations).
   * One of them is chosen at the top of the sidebar, its own entries under it
   * — its overview and every resource that points at it, each a tab of its
   * page — and the list itself is not a sidebar entry. The first one so
   * marked counts.
   */
  context?: boolean;
  mapping: ResourceMapping;
  presentation?: Presentation;
}

/**
 * How one deployment's people are reached.
 *
 * Every deployment has them and every deployment spells them differently: a
 * `customer` table here, an `account` there, and — where the people live
 * behind somebody else's API — an action proxying that API into GraphQL (see
 * `ResourceFields`). The panel renders one Users screen from this declaration
 * whichever it is, because "who can get in" is the platform's question, not
 * any one application's.
 *
 * A stand that declares none of this shows the engine's own users instead —
 * see `people.ts`.
 */
export interface StandUsers {
  /** Table root, or the `table` name a field-served resource reports as. */
  table: string;
  /** Column carrying the person's display name. */
  nameField: string;
  /** Column carrying the address they sign in with. */
  emailField?: string;
  /** Column carrying the identity the deployment knows them by. */
  identityField?: string;
  /** Anything else worth a column, in the order it should appear. */
  extraFields?: Array<{
    name: string;
    label: string;
    kind?: 'string' | 'number' | 'dateTime' | 'boolean' | 'nameList' | 'secret';
    /** The engine refuses a write without it, so the form should too. */
    required?: boolean;
    /**
     * The deployment decides it; showing it is useful, offering to type it is
     * a lie. Orthogonal to `kind`, because a read-only field still has a type —
     * declaring a number as a string is how a form starts refusing to save
     * with no message at all.
     */
    readonly?: boolean;
  }>;
  mapping: Omit<ResourceMapping, 'table'>;
}

/**
 * Build the Users resource for a stand.
 *
 * Deliberately identical across stands: same registry name, same route, same
 * columns in the same order. An operator moving between deployments should be
 * looking at the same screen, and the differences should live in the
 * declaration rather than in what they have to learn.
 */
export function usersResource(users: StandUsers): StandResource {
  const { nameField, emailField, identityField, extraFields = [] } = users;
  return {
    name: 'users',
    mapping: { ...users.mapping, table: users.table },
    presentation: {
      title: nameField,
      ...(emailField ? { subtitle: emailField } : {}),
      avatar: true,
      typeToDelete: true,
    },
    definition: defineResource('users', {
      basePath: '/users',
      label: { single: 'User', plural: 'Users' },
      displayField: nameField,
      fields: (f) => {
        const fields: Record<string, unknown> = {
          id: f.string({ system: true, label: 'ID', meta: { kind: 'id' } }),
          [nameField]: f.string({ label: 'Name' }),
        };
        // An email, declared as one: the form then refuses `dawdaw` here
        // rather than sending it for the engine to refuse.
        if (emailField) fields[emailField] = f.email({ label: 'Email', required: true });
        if (identityField && identityField !== 'id') {
          fields[identityField] = f.string({ system: true, label: 'Identity' });
        }
        for (const extra of extraFields) {
          // A field the deployment decides is shown and never sent: `system`
          // keeps it out of the way, and `write: 'never'` keeps it out of the
          // form's own validation — an empty number input is not a number, and
          // a create form full of fields nobody types is how a save fails with
          // no message against anything.
          const system = extra.readonly ?? false;
          const readOnly = system ? ({ write: 'never' } as const) : ({} as const);
          fields[extra.name] =
            extra.kind === 'dateTime'
              ? f.dateTime({ system: true, label: extra.label })
              : extra.kind === 'number'
                ? f.number({ system, ...readOnly, label: extra.label })
                : extra.kind === 'boolean'
                  ? f.boolean({ system, ...readOnly, label: extra.label })
                  : extra.kind === 'nameList'
                    ? // A list of names, edited as one comma-separated line and
                      // sent as a list — see `ResourceMapping.listFields`.
                      f.string({ system, label: extra.label })
                    : extra.kind === 'secret'
                      ? // Never read back, only written. Left blank it changes
                        // nothing.
                        f.string({ label: extra.label })
                      : f.string({
                          system,
                          ...readOnly,
                          label: extra.label,
                          required: extra.required ?? false,
                        });
        }
        return fields as never;
      },
      views: {
        list: {
          columns: [
            nameField,
            ...(emailField ? [emailField] : []),
            ...extraFields.map((extra) => extra.name),
          ],
          requiredColumns: [nameField],
        },
      },
    }),
  };
}
