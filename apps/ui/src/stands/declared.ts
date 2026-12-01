import { isResourceIconName } from '../layout/resource-icons';
import { defineResource } from '@refinest/field-types';
import type { StandResource, StatusTone } from './types';

/**
 * A resource a stand declares in its configuration (`VITE_DONAT_STANDS`),
 * rather than in this repository.
 *
 * The panel renders an ordinary role, and an application's tables are that
 * role's: which of them to offer, under which names, with which columns, is a
 * fact about the deployment, not about the panel. A deployment declares them
 * here as data — the same shape `usersResource` builds people from — and the
 * generic list, record and form screens (table-1, view-4, dialog-1) draw
 * them. Nothing here can widen access: the role's permissions decide what
 * the engine answers, and a column the role cannot read fails the query
 * rather than appearing.
 */
export interface DeclaredResourceConfig {
  /** Registry name and route: `organizations` → `/organizations`. */
  name: string;
  /** The table root the role queries. */
  table: string;
  label: { single: string; plural: string };
  /** The field that names a record; `id` when absent. */
  displayField?: string;
  /** Primary key column and its GraphQL type, when not `id: Int`. */
  idField?: string;
  idType?: 'bigint' | 'uuid' | 'Int' | 'String';
  /**
   * `false` when the id is unique but not the table's primary key (a
   * surrogate beside a composite key): a record is then read with a `where`
   * on it and `limit: 1`, since the engine's `_by_pk` root takes the whole key.
   */
  byPk?: false;
  /** The columns, in the order the record page shows them. */
  fields: DeclaredField[];
  /**
   * The list as cards to choose between (pricing-section-1) instead of a
   * table: `price` large, `features` listed, the record's actions as its
   * button, and the person's own choice — the first row of `current.resource`,
   * its `current.field` — marked with `current.label`.
   */
  offer?: {
    price: string;
    features: string[];
    current?: { resource: string; field: string; label: string; otherwise?: string };
    otherwise?: string;
  };
  /** The line under each record's name (an offer's card, a list's name cell). */
  subtitle?: string;
  /** The sidebar group it is listed under; `Data` when absent. */
  group?: string;
  /** The sidebar entry's icon, one of `layout/resource-icons.ts`'s names. */
  icon?: string;
  /**
   * The records everything else is about (a console's organizations): one is
   * chosen at the top of the sidebar, and the resources that point at it are
   * the sidebar's entries for that one record. At most one per stand.
   */
  context?: boolean;
  /** The list's columns; the first three fields when absent. */
  list?: string[];
  /** One sentence under the list's title. */
  description?: string;
  /** One sentence in the list's empty state. */
  emptyDescription?: string;
  /** What deleting one does, said before it is done. */
  deleteDescription?: string;
  /** The order the list opens in. */
  defaultSort?: { field: string; direction: 'asc' | 'desc' };
  /** A field read as one badge, and the tone of each value it holds. */
  status?: { field: string; label: string; tones: Record<string, StatusTone> };
  /** Fields shown as tiles at the top of the record page. */
  highlights?: string[];
  /** The columns of this resource's card on the page of a record it points at. */
  related?: string[];
  /** `false`: read only on the page of the record it points at, not in the sidebar. */
  nav?: false;
  /** The role may count these rows (`allow_aggregations`): the aggregate root. */
  aggregate?: string;
  /**
   * What the screens do not offer, because the role's permissions do not
   * allow it (a row only a command writes): no New button, no Edit, no
   * Delete. The engine would refuse them anyway; offering them is a lie.
   */
  operations?: { create?: false; edit?: false; delete?: false };
  /**
   * These records are the people a session names (`presentation.subjects`):
   * a column pointing here is drawn as a person — initials, name and the
   * `subtitle` field under it — and so is the record itself. One resource of
   * a stand, at most.
   */
  people?: { subtitle?: string };
  /**
   * Commands a record offers on its page: the stand's own GraphQL mutation,
   * with variables taken from the record's fields, a fresh id, or a fixed
   * value — said before it runs, and for a destructive one the record's
   * name typed first. Shown only while `when` holds.
   */
  actions?: DeclaredAction[];
}

export interface DeclaredAction {
  name: string;
  label: string;
  /** `mutation …` — the document as written; values go in as variables only. */
  mutation: string;
  variables: Record<string, { field: string } | { literal: unknown } | { fresh: 'uuid' }>;
  confirm: { title: string; description: string };
  /** Asks for the record's value of this field to be typed before it runs. */
  typeField?: string;
  destructive?: boolean;
  /** Said once it has run. */
  done: string;
  /** Offered only while this field holds one of these values. */
  when?: { field: string; in: string[] };
}

/** The variables a declared action sends for one record. */
export function actionVariables(action: DeclaredAction, record: Record<string, unknown>): Record<string, unknown> {
  return Object.fromEntries(
    Object.entries(action.variables).map(([name, source]) => [
      name,
      'field' in source ? record[source.field] : 'literal' in source ? source.literal : crypto.randomUUID(),
    ]),
  );
}

export interface DeclaredField {
  name: string;
  label: string;
  /**
   * `text` is a long one — a file, what a check printed — kept with its
   * lines; `link` an `https:` address outside the panel, opened in a new tab.
   */
  kind?: 'string' | 'text' | 'link' | 'number' | 'boolean' | 'dateTime' | 'email';
  /** Shown, never offered for typing: the deployment decides it. */
  readonly?: boolean;
  /**
   * Typed, never shown: a secret's value, a database's address. A password
   * input in the form; never selected, listed or put on the record's page,
   * because no role reads the column back.
   */
  writeOnly?: true;
  /** The engine refuses a write without it, so the form does too. */
  required?: boolean;
  /**
   * The resource this column points at, declared earlier in the same stand:
   * drawn by that record's name, with a link to it, instead of its id.
   */
  to?: string;
  /**
   * The values a text column holds, each in words: an event's
   * `release_published` read as "Published a release". A value not listed
   * is shown as it is.
   */
  options?: Record<string, string>;
}

/**
 * What is wrong with one declaration, in a sentence; `null` when nothing is.
 * `earlier` names the resources declared before it, the only ones a column
 * may point at: a relation resolves against a resource already registered.
 */
export function declaredResourceProblem(config: unknown, earlier: readonly string[] = []): string | null {
  if (config === null || typeof config !== 'object') return 'a resource is an object';
  const c = config as Partial<DeclaredResourceConfig>;
  if (typeof c.name !== 'string' || !/^[a-z][a-z0-9_]*$/.test(c.name)) {
    return `resource name ${JSON.stringify(c.name)} is not lower-case letters, digits and underscores`;
  }
  // One route per name: a second `organizations`, or one named like the
  // engine's own people screens, would take the other's address.
  if (earlier.includes(c.name)) return `${c.name}: declared twice, or named like a screen this stand already has`;
  // Field names go into the query document: GraphQL names only.
  const graphqlName = /^[A-Za-z_][A-Za-z0-9_]*$/;
  for (const name of [c.idField, c.defaultSort?.field, ...(Array.isArray(c.fields) ? c.fields.map((f) => f?.name) : [])]) {
    if (name !== undefined && (typeof name !== 'string' || !graphqlName.test(name))) {
      return `${c.name}: ${JSON.stringify(name)} is not a column name`;
    }
  }
  if (typeof c.table !== 'string' || c.table === '') return `${c.name}: no table`;
  if (!c.label || typeof c.label.single !== 'string' || typeof c.label.plural !== 'string') {
    return `${c.name}: label needs single and plural`;
  }
  if (!Array.isArray(c.fields) || c.fields.length === 0) return `${c.name}: no fields`;
  const names = new Set(c.fields.map((field) => field?.name));
  const writeOnly = new Set(c.fields.filter((field) => field?.writeOnly === true).map((field) => field.name));
  for (const wanted of [
    c.displayField,
    c.subtitle,
    ...(c.list ?? []),
    c.status?.field,
    ...(c.highlights ?? []),
    ...(c.related ?? []),
    c.offer?.price,
    ...(c.offer?.features ?? []),
  ]) {
    if (wanted !== undefined && !names.has(wanted)) return `${c.name}: ${wanted} is not one of its fields`;
  }
  // No role reads a write-only column back: a list, a title, an order or an
  // action that asked for it would be refused, or get nothing, every time.
  // (The order may name any other column, declared as a field or not.)
  for (const wanted of [
    c.displayField,
    c.subtitle,
    ...(c.list ?? []),
    c.status?.field,
    ...(c.highlights ?? []),
    ...(c.related ?? []),
    c.defaultSort?.field,
    c.offer?.price,
    ...(c.offer?.features ?? []),
    ...(c.actions ?? []).flatMap((action) => [
      action?.typeField,
      action?.when?.field,
      ...Object.values(action?.variables ?? {}).map((source) =>
        source && typeof source === 'object' && 'field' in source ? source.field : undefined,
      ),
    ]),
  ]) {
    if (wanted !== undefined && writeOnly.has(wanted)) {
      return `${c.name}: ${wanted} is written and never read, so it cannot be shown`;
    }
  }
  if (c.context !== undefined && typeof c.context !== 'boolean') {
    return `${c.name}: context is true or false`;
  }
  if (c.icon !== undefined && !isResourceIconName(c.icon)) {
    return `${c.name}: there is no icon called ${String(c.icon)}`;
  }
  if (c.offer !== undefined && (typeof c.offer.price !== 'string' || !Array.isArray(c.offer.features))) {
    return `${c.name}: an offer names its price field and its features`;
  }
  for (const field of c.fields) {
    if (field?.to !== undefined && !earlier.includes(field.to)) {
      return `${c.name}: ${field.name} points at ${field.to}, which is not declared before it`;
    }
  }
  for (const action of c.actions ?? []) {
    if (!action || typeof action.mutation !== 'string' || !/^\s*mutation\b/.test(action.mutation)) {
      return `${c.name}: action ${action?.name} is not a mutation`;
    }
    const read = [
      action.typeField,
      action.when?.field,
      ...Object.values(action.variables ?? {}).map((source) =>
        source && typeof source === 'object' && 'field' in source ? source.field : undefined,
      ),
    ];
    for (const field of read) {
      if (field !== undefined && field !== (c.idField ?? 'id') && !names.has(field)) {
        return `${c.name}: action ${action.name} reads ${field}, which is not one of its fields`;
      }
    }
  }
  return null;
}

/** Build the registry entry the screens draw from one declaration. */
export function declaredResource(config: DeclaredResourceConfig): StandResource {
  const idField = config.idField ?? 'id';
  const displayField = config.displayField ?? idField;
  const writable = config.fields.filter((field) => !field.readonly).map((field) => field.name);
  const status = config.status;
  // The badge says a value in the words its field declares, as the field's
  // own cell and tile do: `awaiting_payment` is "Awaiting payment" everywhere.
  const words = (status && config.fields.find((field) => field.name === status.field)?.options) ?? {};
  const statusWords = (value: string): string => (Object.hasOwn(words, value) ? words[value] : value);
  return {
    name: config.name,
    ...(config.nav === false ? { nav: false as const } : config.group ? { nav: config.group } : {}),
    ...(config.icon ? { icon: config.icon } : {}),
    ...(config.context ? { context: true } : {}),
    mapping: {
      table: config.table,
      // A key that is not `id` is selected twice, as `people.ts` does: the
      // framework's lists and its batched relation reads find a row by
      // `row.id` whatever the resource calls its key.
      selectFields: [
        ...(idField !== 'id' ? [`id: ${idField}`] : []),
        ...Array.from(
          new Set([idField, ...config.fields.filter((field) => !field.writeOnly).map((field) => field.name)]),
        ),
      ],
      updatableFields: writable,
      orderByField: config.defaultSort?.field ?? idField,
      ...(config.idType ? { pkType: config.idType } : {}),
      ...(idField !== 'id' ? { pkField: idField } : {}),
      ...(config.byPk === false ? { byPkRoot: false as const } : {}),
      aggregate: config.aggregate ?? false,
    },
    presentation: {
      title: displayField,
      ...(config.subtitle ? { subtitle: config.subtitle } : {}),
      ...(config.offer ? { layout: 'offers' as const, offer: config.offer } : {}),
      ...(config.description ? { description: config.description } : {}),
      ...(config.emptyDescription ? { emptyDescription: config.emptyDescription } : {}),
      ...(config.deleteDescription ? { deleteDescription: config.deleteDescription } : {}),
      ...(config.defaultSort ? { defaultSort: config.defaultSort } : {}),
      ...(config.highlights ? { highlights: config.highlights } : {}),
      ...(config.related ? { related: { columns: config.related } } : {}),
      ...(config.people
        ? { subjects: true, avatar: true, ...(config.people.subtitle ? { subtitle: config.people.subtitle } : {}) }
        : {}),
      ...(status
        ? {
            status: {
              label: status.label,
              covers: [status.field],
              of: (record: Record<string, unknown>) => {
                const value = String(record[status.field] ?? '');
                const tone = Object.hasOwn(status.tones, value) ? status.tones[value] : 'neutral';
                return { label: value ? statusWords(value) : '—', tone };
              },
              options: Object.entries(status.tones).map(([value, tone]) => ({
                label: statusWords(value),
                tone,
                where: () => ({ field: status.field, op: 'eq', value }),
              })),
            },
          }
        : {}),
    },
    definition: defineResource(config.name, declaredDefinitionOptions(config) as never),
  };
}

/**
 * What `defineResource` is given for one declaration — kept apart so a test
 * can read the options (`defineResource` hands back a plugin, not them).
 */
export function declaredDefinitionOptions(config: DeclaredResourceConfig) {
  const idField = config.idField ?? 'id';
  const displayField = config.displayField ?? idField;
  const columns =
    config.list ??
    config.fields
      .filter((field) => !field.writeOnly)
      .slice(0, 3)
      .map((field) => field.name);
  return {
    basePath: `/${config.name}`,
    label: config.label,
    displayField,
    data: { idField },
    ...(config.operations ? { operations: config.operations } : {}),
    ...(config.actions?.length
      ? {
          // eslint-disable-next-line @typescript-eslint/no-explicit-any
          actions: (r: any) => ({
            item: (config.actions ?? []).map((action) =>
              r.action.handler(
                action.name,
                ({ record }: { record: Record<string, unknown> }) => ({
                  modal: {
                    component: 'run-command',
                    props: {
                      title: action.confirm.title,
                      description: action.confirm.description,
                      actionLabel: action.label,
                      mutation: action.mutation,
                      variables: actionVariables(action, record),
                      confirmText: action.typeField ? String(record[action.typeField] ?? '') : undefined,
                      destructive: action.destructive ?? false,
                      done: action.done,
                    },
                  },
                }),
                {
                  label: action.label,
                  showIn: ['show'],
                  visible: ({ record }: { record: Record<string, unknown> }) =>
                    !action.when || action.when.in.includes(String(record[action.when.field] ?? '')),
                },
              ),
            ),
          }),
        }
      : {}),
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    fields: (f: any) => {
      const fields: Record<string, unknown> = {};
      if (!config.fields.some((field) => field.name === idField)) {
        fields[idField] = f.string({ system: true, label: 'ID', meta: { kind: 'id' } });
      }
      for (const field of config.fields) {
        // A field the deployment decides is shown and never sent: `system`
        // keeps it out of the way, `write: 'never'` out of the form's checks.
        const system = field.readonly ?? false;
        const readOnly = system ? ({ write: 'never' } as const) : ({} as const);
        const common = {
          system,
          ...readOnly,
          label: field.label,
          required: field.required ?? false,
          ...(field.options ? { meta: { options: field.options } } : {}),
        };
        fields[field.name] = field.to
          ? f.relation({ to: field.to, system, label: field.label, required: field.required ?? false })
          : // Written and never read: a password input whatever kind it was
            // given, so a number or an address is not shown as it is typed.
            field.writeOnly
            ? f.string({
                ...common,
                meta: { ...(field.options ? { options: field.options } : {}), kind: 'secret', writeOnly: true },
              })
            : field.kind === 'dateTime'
            ? f.dateTime({ system: true, label: field.label })
            : field.kind === 'number'
              ? f.number(common)
              : field.kind === 'boolean'
                ? f.boolean({ system, ...readOnly, label: field.label })
                : field.kind === 'email'
                  ? f.email(common)
                  : field.kind === 'text'
                    ? f.textarea(common)
                    : field.kind === 'link'
                      ? f.string({ ...common, meta: { ...(field.options ? { options: field.options } : {}), kind: 'link' } })
                      : f.string(common);
      }
      return fields as never;
    },
    views: { list: { columns, requiredColumns: [columns[0]] } },
  };
}
