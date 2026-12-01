import { OffersBody } from './offers';
import { useEffect, useRef, useState, type ReactElement } from 'react';
import { Link, useLocation, useNavigate, useSearchParams } from 'react-router';
import { useQuery } from '@tanstack/react-query';
import { hrefFor, type ResourceDef } from '@refinest/core';
import {
  serializeResourceState,
  useApp,
  useRelatedRecord,
  useResourceList,
  useResourceUrlState,
  useVisibilityCtx,
  type RowRecord,
} from '@refinest/react';
import {
  ArrowDownIcon,
  ArrowUpDownIcon,
  ArrowUpIcon,
  CheckIcon,
  CircleAlertIcon,
  ClockIcon,
  DotIcon,
  EllipsisIcon,
  MinusIcon,
  PlusCircleIcon,
  PlusIcon,
  ScrollTextIcon,
  SearchIcon,
  Settings2Icon,
  Trash2Icon,
  XIcon,
  type LucideIcon,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import {
  DropdownMenu,
  DropdownMenuCheckboxItem,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { InputGroup, InputGroupAddon, InputGroupInput } from '@/components/ui/input-group';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import { useAuth } from '../auth/auth-context';
import { useStand } from '../stands/stand-context';
import { useChosenContextId } from '../layout/context-choice';
import type { ListFilter, Presentation, StatusOption, StatusTone } from '../stands/types';
import {
  ActionMenuItem,
  CopyIdMenuItem,
  copyIdLabel,
  DeleteMenuItem,
  DeleteRecordsDialog,
  itemActions,
  type Doomed,
} from './actions';
import { FieldValue } from './field-value';
import { formatNumber, formatWhen, toDate } from './format';
import { FactList, Inspector, InspectorLayout, useInspectorItem, useStepThrough, type Fact } from './inspector';
import { ButtonLink, TextLink } from './link';
import { Page, PageHeader } from './page';
import { Pager } from './pager';
import {
  RecordAvatar,
  StatusBadge,
  recordTitles,
  titleRelation,
  useRecordLabel,
  usePresentation,
} from './presentation';
import { PersonCell } from './person';
import { RelationName } from './relation';
import {
  canDo,
  fieldsOf,
  keyField,
  listColumns,
  pluralLabel,
  singularLabel,
  type FieldMeta,
} from './resource-meta';
import { filteredListHref } from './resource-show';
import { EmptyState, ErrorState, RetryButton } from './states';
import { callsLink } from './agent';
import { useSharedJournal } from './call-outcomes';
import { DataTable, type Column } from './table';
import { RangeSelect, type RangeOption } from './time-window';
import { When } from './when';

/**
 * A resource's list, on the "Donat" table block (table-1) with its whole
 * toolbar: search, faceted filters (the declared status, every yes/no field,
 * every text field with declared options), reset, a View menu to pick
 * columns; row selection with a bulk bar where there is something to do in
 * bulk; the name cell with an avatar and a second line; a status column; a
 * row menu where it holds more than Open; rows per page and paging. Below
 * `md` the table is a list whose rows keep the columns the stand requires as
 * a line of facts.
 *
 * A stand may lay a resource out as list-2's activity feed instead
 * (`presentation.layout: 'activity'`): events grouped by day, newest first,
 * with "Load older activity".
 *
 * The state — page, size, search, filters, sort, columns — lives in the URL
 * through `useResourceList`, so a list can be linked to (a record's related
 * card links to the list filtered by it) and survives a reload. The
 * framework drops a selection whenever the page, the filters or the sort
 * change, so a selection is always of rows on the screen.
 *
 * A stand may declare the order and the filters a list opens with
 * (`presentation.defaultSort`, `defaultView`): written into the address when
 * it names none, so the header and the facets say them like any other.
 */
export function ResourceList({ resource }: { resource: string }): ReactElement {
  const app = useApp();
  const presentation = usePresentation(resource);
  // The list is not read until the order and filters it opens with are in
  // the address: rows read without them would be shown, then replaced.
  const pending = useListDefaults(resource, presentation);
  if (pending) {
    const def = app.registry.get(resource);
    return (
      <Page className="gap-4">
        <PageHeader title={pluralLabel(def, resource)} description={presentation.description} />
        <DataTable label={pluralLabel(def, resource)} columns={PENDING_COLUMNS} rows={undefined} rowKey={() => ''} testId="resource-table-pending" />
      </Page>
    );
  }
  return <ListScreen resource={resource} presentation={presentation} />;
}

const PENDING_COLUMNS: Column<never>[] = ['name', 'state', 'when'].map((key) => ({ key, header: '', cell: () => null }));

function ListScreen({ resource, presentation }: { resource: string; presentation: Presentation }): ReactElement {
  const list = useResourceList(resource);
  // People a session names may have their calls opened from their row, where
  // the role reads everybody's calls.
  const journal = useSharedJournal(Boolean(presentation.subjects));
  const def = list.def;
  // A sort by a derived column arrives only by URL — its header offers none —
  // and the engine has no column to order by. It is dropped, not sent.
  const unsortable = presentation.unsortable;
  const sort = list.sorting.value;
  useEffect(() => {
    if (unsortable?.length && sort.some((entry) => unsortable.includes(entry.field))) {
      list.sorting.set(sort.filter((entry) => !unsortable.includes(entry.field)));
    }
  }, [list.sorting, sort, unsortable]);
  const plural = pluralLabel(def, resource);
  const single = singularLabel(def, resource);
  const all = listColumns(def);
  const visible = list.columns.visible.length ? all.filter((f) => list.columns.visible.includes(f.name)) : all;
  // The name cell carries the title and the line under it; their own columns
  // would say the same thing twice.
  const named = Boolean(presentation.title || presentation.subtitle || presentation.avatar);
  const covered = new Set(presentation.status?.covers ?? []);
  const scopedBy = new Set(useListScope(resource, list).map((node) => node.field));
  const columns = (named
    ? visible.filter((f) => f.name !== presentation.title && f.name !== presentation.subtitle)
    : visible
  ).filter((f) => !covered.has(f.name) && !scopedBy.has(f.name));
  const activity = presentation.layout === 'activity' && Boolean(presentation.at);
  const offers = presentation.layout === 'offers' && Boolean(presentation.offer);
  // Delete is the one thing this panel does to several records at once; a
  // resource the role may not delete has no selection to make.
  const bulk = canDo(def, 'delete') && !activity;
  const [doomed, setDoomed] = useState<Doomed[] | null>(null);

  const body = offers ? (
    <OffersBody resource={resource} rows={list.rows as Array<Record<string, unknown>>} loading={waiting(list)} presentation={presentation} />
  ) : activity ? (
    <ActivityBody list={list} presentation={presentation} plural={plural} resource={resource} />
  ) : (
    <ListBody
      resource={resource}
      list={list}
      columns={columns}
      presentation={presentation}
      named={named}
      bulk={bulk}
      plural={plural}
      single={single}
      onDelete={setDoomed}
      calls={journal.calls}
    />
  );

  return (
    <Page className="gap-4">
      <PageHeader
        title={plural}
        description={presentation.description}
        actions={
          canDo(def, 'create') ? (
            <ButtonLink to={list.routing.createHref} className="self-start sm:self-auto" data-testid="list-create">
              <PlusIcon data-icon="inline-start" />
              {createLabel(presentation, single)}
            </ButtonLink>
          ) : null
        }
      />
      {offers ? null : (
        <Toolbar
          resource={resource}
          list={list}
          all={all}
          named={named}
          presentation={presentation}
          columnsMenu={!activity}
        />
      )}
      {bulk && !offers ? <BulkBar list={list} presentation={presentation} onDelete={setDoomed} /> : null}
      {body}
      {!activity && !offers && (list.rows.length > 0 || list.pagination.page > 1) ? <ListPager list={list} bulk={bulk} /> : null}
      {doomed ? (
        <DeleteRecordsDialog
          resource={resource}
          records={doomed}
          open
          onOpenChange={(open) => !open && setDoomed(null)}
          onDeleted={() => {
            list.selection.clear();
            void list.query.refetch();
          }}
        />
      ) : null}
    </Page>
  );
}

type ListController = ReturnType<typeof useResourceList>;
type Leaf = { field: string; op: string; value?: unknown };
type SortEntry = { field: string; direction: 'asc' | 'desc' };

/**
 * Whether the list has no answer to show yet: loading, or not yet asked (the
 * query waits for the session) — never "nothing here yet" before the engine
 * has said so.
 */
function waiting(list: ListController): boolean {
  return list.query.isLoading || (!list.query.isCurrentData && !list.query.error && list.rows.length === 0);
}

/**
 * "Every row", said on purpose: the filter a list holds once somebody chose
 * "Show all" over the filters it opens with, so they are not written back.
 * An empty `and`, which asks the engine for nothing.
 */
export const ALL_ROWS: ListFilter = { and: [] };

export function isAllRows(node: unknown): boolean {
  return (
    typeof node === 'object' &&
    node !== null &&
    Object.keys(node).length === 1 &&
    Array.isArray((node as { and?: unknown }).and) &&
    (node as { and: unknown[] }).and.length === 0
  );
}

/** Whether a list is narrowed by anything — a search, a filter — beyond "every row". */
export function narrowed(list: ListController): boolean {
  return Boolean(list.filters.search.trim()) || (list.filters.value as readonly unknown[]).some((node) => !isAllRows(node));
}

/** Whether the list shows exactly what it opens with. */
export function atDefaultView(
  list: ListController,
  presentation: Presentation,
  /** The section's scope (`contextScope`): there in every view, so not compared. */
  scope: readonly unknown[] = [],
): boolean {
  const view = presentation.defaultView;
  if (!view || list.filters.search.trim()) return false;
  const chosen = (list.filters.value as readonly unknown[]).filter((node) => !scope.includes(node));
  return sameCondition(chosen, view.filters(EPOCH));
}

/** The filters that make this list a section of the chosen record (`contextScope`). */
function useListScope(resource: string, list: ListController): Leaf[] {
  const { stand } = useStand();
  const chosen = useChosenContextId(resource);
  return contextScope(
    list.filters.value as readonly unknown[],
    fieldsOf(list.def),
    stand.resources.find((entry) => entry.context)?.name,
    chosen,
  );
}

/**
 * The order and filters a stand declared the list opens with, written into
 * the address — replacing the entry, so Back does not land on the list
 * without them — whenever it names none. `true` until they are there: the
 * rows read before that are not the ones the list is about to show.
 */
function useListDefaults(resource: string, presentation: Presentation): boolean {
  const url = useResourceUrlState(resource, { defaults: { pageSize: 10 } });
  const [params] = useSearchParams();
  const wantSort = Boolean(presentation.defaultSort) && !params.has(`${resource}.sort`);
  const wantView =
    Boolean(presentation.defaultView) && !params.has(`${resource}.filters`) && !params.get(`${resource}.q`);
  const { defaultSort, defaultView } = presentation;
  useEffect(() => {
    if (wantSort && defaultSort) url.setSort([defaultSort], { historyMode: 'replace' });
    if (wantView && defaultView) url.setFilters(defaultView.filters(new Date()) as never, { historyMode: 'replace' });
  }, [wantSort, wantView, defaultSort, defaultView, url]);
  // An address that holds the default view as it was opened some time ago
  // (a reload, Back, a bookmark) is written again with now, once: "waiting"
  // means still waiting, not waiting when the address was made.
  const refreshed = useRef(false);
  useEffect(() => {
    if (refreshed.current || !defaultView || wantView) return;
    refreshed.current = true;
    if (url.search.trim() || !sameCondition(url.filters, defaultView.filters(EPOCH))) return;
    const now = new Date();
    if (staleMoments(url.filters, now)) {
      url.setFilters(defaultView.filters(now) as never, { historyMode: 'replace' });
    }
  }, [defaultView, wantView, url]);
  return wantSort || wantView;
}

/** Whether any moment in `filters` is more than a minute away from `now`. */
function staleMoments(filters: unknown, now: Date): boolean {
  if (typeof filters === 'string') return isMoment(filters) && Math.abs(new Date(filters).getTime() - now.getTime()) > 60_000;
  if (Array.isArray(filters)) return filters.some((item) => staleMoments(item, now));
  if (filters && typeof filters === 'object') return Object.values(filters).some((item) => staleMoments(item, now));
  return false;
}

/**
 * The sort after a click on `field`'s header: ascending, descending, then
 * none — and where none is the list's default order on this same column,
 * back to ascending instead, so the click is never swallowed by the default
 * being written back.
 */
export function nextSort(current: readonly SortEntry[], field: string, preset?: SortEntry): SortEntry[] {
  const entry = current[0];
  if (entry?.field !== field) return [{ field, direction: 'asc' }];
  if (entry.direction === 'asc') return [{ field, direction: 'desc' }];
  if (preset && preset.field === field && preset.direction === 'desc') return [{ field, direction: 'asc' }];
  // Round again to the list's own order, said as it is rather than left for
  // the address to be filled in again.
  return preset ? [preset] : [];
}

/**
 * Clearing a list's search and filters: every row. On a list that opens
 * filtered that is "every row" on purpose, not its default view again.
 */
function clearFilters(list: ListController, presentation: Presentation): void {
  list.pagination.setPage(1);
  if (!presentation.defaultView) {
    list.filters.clearAll();
    return;
  }
  list.filters.setSearch('');
  list.filters.set([ALL_ROWS] as never);
}

function isLeaf(node: unknown): node is Leaf {
  return typeof node === 'object' && node !== null && 'field' in node && 'op' in node;
}

function isMoment(value: string): boolean {
  return /^\d{4}-\d{2}-\d{2}T/.test(value);
}

/**
 * Whether two conditions are the same one, the moments in them aside: a
 * status picked yesterday ("expires after <then>") is still that status when
 * the list is opened again from its link today.
 */
export function sameCondition(a: unknown, b: unknown): boolean {
  if (typeof a === 'string' && typeof b === 'string') return a === b || (isMoment(a) && isMoment(b));
  if (Array.isArray(a) || Array.isArray(b)) {
    return Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((item, i) => sameCondition(item, b[i]));
  }
  if (a && b && typeof a === 'object' && typeof b === 'object') {
    const left = Object.keys(a as object).sort();
    const right = Object.keys(b as object).sort();
    return (
      sameCondition(left, right) &&
      left.every((key) => sameCondition((a as Record<string, unknown>)[key], (b as Record<string, unknown>)[key]))
    );
  }
  return a === b;
}

const EPOCH = new Date(0);

/**
 * The filters that put a list inside the record a stand is about (`context`,
 * a console's organization): a relation to it, equal to the chosen record.
 * The list is that record's section, so they are its scope rather than a
 * choice the person made — not a chip to remove, not a column repeating one
 * name on every row, and kept by Reset. A filter naming another record (an
 * old link, a choice in the relation facet) is an ordinary chip.
 */
export function contextScope(
  filters: readonly unknown[],
  fields: readonly FieldMeta[],
  context: string | undefined,
  chosen: string | undefined,
): Leaf[] {
  if (!context || chosen === undefined) return [];
  return filters.filter(
    (node): node is Leaf =>
      isLeaf(node) &&
      node.op === 'eq' &&
      String(node.value) === chosen &&
      fields.some((field) => field.name === node.field && field.kind === 'relation' && field.to === context),
  );
}

/**
 * The text fields offered as a facet of their declared words. A field the
 * status facet already filters by is left out: it says the same values in
 * the same words, and offering both is one question asked twice.
 */
export function optionFacetFields(fields: readonly FieldMeta[], statusCovers: ReadonlySet<string>): FieldMeta[] {
  return fields.filter(
    (field) => field.options && (field.kind === 'string' || field.kind === 'id') && !statusCovers.has(field.name),
  );
}

/**
 * Which declared states a list is filtered to: the `or` of their conditions
 * the status facet wrote, and where it sits among the filters.
 */
export function statusSelection(
  filters: readonly unknown[],
  options: StatusOption[],
): { at: number; picked: number[] } | undefined {
  const optionOf = (node: unknown) => options.findIndex((option) => sameCondition(node, option.where(EPOCH)));
  const at = filters.findIndex(
    (node) =>
      typeof node === 'object' &&
      node !== null &&
      'or' in node &&
      Array.isArray((node as { or: unknown[] }).or) &&
      (node as { or: unknown[] }).or.length > 0 &&
      (node as { or: unknown[] }).or.every((child) => optionOf(child) >= 0),
  );
  if (at < 0) return undefined;
  return { at, picked: (filters[at] as { or: unknown[] }).or.map(optionOf) };
}

/** The filters with the status facet's condition replaced by one for `picked` (none: removed). */
export function withStatus(
  filters: readonly unknown[],
  options: StatusOption[],
  picked: number[],
  now: Date = new Date(),
): ListFilter[] {
  const current = statusSelection(filters, options);
  const others = filters.filter((_, index) => index !== current?.at) as ListFilter[];
  if (!picked.length) return others;
  return [...others, { or: [...picked].sort().map((index) => options[index]!.where(now)) }];
}

/* ------------------------------------------------------------------ toolbar */

function Toolbar({
  resource,
  list,
  all,
  named,
  presentation,
  columnsMenu,
}: {
  resource: string;
  list: ListController;
  all: FieldMeta[];
  named: boolean;
  presentation: Presentation;
  columnsMenu: boolean;
}): ReactElement {
  const fields = fieldsOf(list.def);
  const searchField = list.def?.views?.list?.searchField as string | undefined;
  const searchLabel = searchField
    ? (presentation.searchLabel ??
      `Search by ${(fields.find((c) => c.name === searchField)?.label ?? searchField).toLowerCase()}`)
    : undefined;
  const covered = new Set(presentation.status?.covers ?? []);
  const statusOptions = presentation.status?.options ?? [];
  const filters = list.filters.value as readonly unknown[];
  const set = (next: readonly unknown[]) => {
    // A new filter is a new list: its matches start on page one.
    list.pagination.setPage(1);
    const real = next.filter((node) => !isAllRows(node));
    // Nothing left, on a list that opens filtered, is "every row" on
    // purpose — not an address with no filters, which would open filtered.
    list.filters.set((real.length || !presentation.defaultView ? real : [ALL_ROWS]) as never);
  };
  // A yes/no field the declared status already filters by ("Blocked" is the
  // status "Blocked") is not offered twice.
  const booleans = fields.filter(
    (field) => field.kind === 'boolean' && !(statusOptions.length && covered.has(field.name)),
  );
  const optioned = optionFacetFields(fields, statusOptions.length ? covered : new Set());
  const scope = useListScope(resource, list);
  const atDefault = atDefaultView(list, presentation, scope);
  const relations = filters.filter(
    (node): node is Leaf =>
      isLeaf(node) &&
      node.op === 'eq' &&
      !scope.includes(node as Leaf) &&
      fields.some((field) => field.name === node.field && field.kind === 'relation'),
  );
  const optional = all.filter(
    (f) =>
      // Every column the stand did not mark required can be hidden.
      !list.columns.required.includes(f.name) &&
      !covered.has(f.name) &&
      !(named && (f.name === presentation.title || f.name === presentation.subtitle)),
  );

  return (
    <div className="flex flex-wrap items-center gap-2">
      {searchLabel ? (
        <SearchField
          label={searchLabel}
          value={list.filters.search}
          onChange={(query) => {
            // A new search is a new list: its matches start on page one, not
            // on whatever page the last one was showing.
            list.pagination.setPage(1);
            list.filters.setSearch(query);
          }}
        />
      ) : null}
      {relations.map((node) => {
        const field = fields.find((f) => f.name === node.field)!;
        return (
          <Button
            key={`${node.field}:${String(node.value)}`}
            variant="secondary"
            aria-label={`Stop showing only those for this ${field.label.toLowerCase()}`}
            onClick={() => set(filters.filter((other) => other !== node))}
          >
            <span className="text-muted-foreground">{field.label}:</span>
            {field.to ? <RelationName to={field.to} id={node.value} /> : String(node.value)}
            <XIcon data-icon="inline-end" />
          </Button>
        );
      })}
      {statusOptions.length && presentation.status ? (
        <Facet
          label={presentation.status.label}
          options={statusOptions.map((option, index) => ({ value: String(index), label: option.label }))}
          selected={(statusSelection(filters, statusOptions)?.picked ?? []).map(String)}
          onChange={(next) => set(withStatus(filters, statusOptions, next.map(Number)))}
        />
      ) : null}
      {(presentation.facets ?? []).map((facet) => {
        const field = fields.find((meta) => meta.name === facet.field);
        return field ? (
          <DistinctFacet
            key={facet.field}
            resource={resource}
            field={field}
            none={facet.none}
            filters={filters}
            onChange={set}
          />
        ) : null;
      })}
      {presentation.timeRange ? (
        <TimeRange resource={resource} field={presentation.timeRange} filters={filters} opensFiltered={Boolean(presentation.defaultView)} />
      ) : null}
      {booleans.map((field) => {
        const current = filters.find((node): node is Leaf => isLeaf(node) && node.field === field.name && node.op === 'eq');
        const others = filters.filter((node) => node !== current);
        return (
          <Facet
            key={field.name}
            label={field.label}
            options={[
              { value: 'true', label: 'Yes' },
              { value: 'false', label: 'No' },
            ]}
            selected={current ? [String(current.value)] : []}
            // Both picked is the same as neither: every row.
            onChange={(next) =>
              set(next.length === 1 ? [...others, { field: field.name, op: 'eq', value: next[0] === 'true' }] : others)
            }
          />
        );
      })}
      {optioned.map((field) => {
        const current = filters.find((node): node is Leaf => isLeaf(node) && node.field === field.name && node.op === 'in');
        const others = filters.filter((node) => node !== current);
        return (
          <Facet
            key={field.name}
            label={field.label}
            options={Object.entries(field.options ?? {}).map(([value, label]) => ({ value, label }))}
            selected={Array.isArray(current?.value) ? (current.value as unknown[]).map(String) : []}
            onChange={(next) => set(next.length ? [...others, { field: field.name, op: 'in', value: next }] : others)}
          />
        );
      })}
      {list.filters.isFiltered && !atDefault && (filters.length > scope.length || list.filters.search) ? (
        <Button
          variant="ghost"
          onClick={() => {
            // Back to how the list opens: no filters, or the stand's default
            // ones — inside the record the list is a section of, still.
            list.pagination.setPage(1);
            if (presentation.defaultView) {
              list.filters.setSearch('');
              list.filters.set([...scope, ...presentation.defaultView.filters(new Date())] as never);
            } else if (scope.length) {
              list.filters.setSearch('');
              list.filters.set(scope as never);
            } else {
              list.filters.clearAll();
            }
          }}
        >
          Reset
          <XIcon data-icon="inline-end" />
        </Button>
      ) : null}
      {atDefault ? (
        <Button variant="ghost" onClick={() => set([ALL_ROWS])} data-testid="list-show-all">
          Show all
        </Button>
      ) : null}
      {columnsMenu && optional.length ? (
        <DropdownMenu>
          <DropdownMenuTrigger render={<Button variant="outline" className="ml-auto" />}>
            <Settings2Icon data-icon="inline-start" />
            View
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-48">
            <DropdownMenuGroup>
              <DropdownMenuLabel>Columns</DropdownMenuLabel>
              {optional.map((field) => {
                const shown = list.columns.visible.length ? list.columns.visible.includes(field.name) : true;
                return (
                  <DropdownMenuCheckboxItem
                    key={field.name}
                    checked={shown}
                    onCheckedChange={() => {
                      const current = list.columns.visible.length ? list.columns.visible : list.columns.all;
                      list.columns.setVisible(
                        shown ? current.filter((name) => name !== field.name) : [...current, field.name],
                      );
                    }}
                  >
                    {field.label}
                  </DropdownMenuCheckboxItem>
                );
              })}
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
    </div>
  );
}

function SearchField({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}): ReactElement {
  // Typed into locally and written to the URL a beat later, so every
  // keystroke is not a request.
  const [draft, setDraft] = useState(value);
  useEffect(() => setDraft(value), [value]);
  useEffect(() => {
    if (draft === value) return;
    const handle = setTimeout(() => onChange(draft), 300);
    return () => clearTimeout(handle);
  }, [draft, value, onChange]);
  return (
    <InputGroup className="w-full sm:w-64">
      <InputGroupAddon>
        <SearchIcon />
      </InputGroupAddon>
      <InputGroupInput
        type="search"
        placeholder={label}
        aria-label={label}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
      />
    </InputGroup>
  );
}

/** The facet option standing for rows with no value. */
const NONE = '__none__';

/**
 * Which values of `field` a list is filtered to: the node a distinct facet
 * wrote — `in` the values, `isNull`, or both under an `or` — and where it sits.
 */
export function facetSelection(
  filters: readonly unknown[],
  field: string,
): { at: number; picked: string[] } | undefined {
  const leafOf = (node: unknown): string[] | undefined => {
    if (!isLeaf(node) || node.field !== field) return undefined;
    if (node.op === 'in' && Array.isArray(node.value)) return node.value.map(String);
    if (node.op === 'isNull') return [NONE];
    return undefined;
  };
  for (const [at, node] of filters.entries()) {
    const leaf = leafOf(node);
    if (leaf) return { at, picked: leaf };
    const either = (node as { or?: unknown[] } | null)?.or;
    if (Array.isArray(either) && either.length > 0 && Object.keys(node as object).length === 1) {
      const parts = either.map(leafOf);
      if (parts.every((part): part is string[] => part !== undefined)) return { at, picked: parts.flat() };
    }
  }
  return undefined;
}

/** The filters with `field`'s facet condition replaced by one for `picked` (none: removed). */
export function withFacet(filters: readonly unknown[], field: string, picked: string[]): ListFilter[] {
  const current = facetSelection(filters, field);
  const others = filters.filter((_, index) => index !== current?.at) as ListFilter[];
  const values = picked.filter((value) => value !== NONE);
  const parts: ListFilter[] = [
    ...(values.length ? [{ field, op: 'in', value: values }] : []),
    ...(picked.includes(NONE) ? [{ field, op: 'isNull' }] : []),
  ];
  if (!parts.length) return others;
  return [...others, parts.length === 1 ? parts[0]! : { or: parts }];
}

/** A GraphQL name: what a table root or a column may be spelt as here, and nothing else. */
const NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

/**
 * The values a column already holds, each once (`distinct_on`): a facet's
 * options, read once and kept for a minute. `null` when they cannot be read
 * — the facet is then not offered; `undefined` while they are being read.
 */
function useDistinctValues(resource: string, field: string): { values: string[]; none: boolean } | null | undefined {
  const auth = useAuth();
  const { stand } = useStand();
  const mapping = stand.resources.find((entry) => entry.name === resource)?.mapping;
  const root = mapping && !mapping.fields && NAME.test(mapping.table) && NAME.test(field) ? mapping.table : null;
  const query = useQuery({
    queryKey: ['donat-panel', 'distinct', stand.id, stand.role, root, field],
    enabled: root !== null,
    staleTime: 60_000,
    retry: false,
    refetchOnWindowFocus: false,
    queryFn: async () => {
      const request = auth.authorize(stand.role);
      const response = await fetch(stand.graphqlUrl, {
        method: 'POST',
        credentials: request.credentials,
        headers: { 'content-type': 'application/json', ...request.headers },
        body: JSON.stringify({
          query: `query PanelDistinct { items: ${root}(distinct_on: ${field}, order_by: { ${field}: asc }) { ${field} } }`,
        }),
      });
      const body = (await response.json().catch(() => null)) as { data?: { items?: Record<string, unknown>[] } } | null;
      const rows = body?.data?.items;
      if (!response.ok || !Array.isArray(rows)) throw new Error('The values could not be read.');
      const held = rows.map((row) => row[field]).filter((value) => value !== null && value !== undefined && value !== '');
      return {
        values: [...new Set(held.map(String))].sort((a, b) => a.localeCompare(b)),
        none: rows.some((row) => row[field] === null || row[field] === undefined),
      };
    },
  });
  if (root === null || query.isError) return null;
  return query.data;
}

/** A facet over the values a column already holds — a person's role — with "No role" for none. */
function DistinctFacet({
  resource,
  field,
  none,
  filters,
  onChange,
}: {
  resource: string;
  field: FieldMeta;
  none?: string;
  filters: readonly unknown[];
  onChange: (next: readonly unknown[]) => void;
}): ReactElement | null {
  const known = useDistinctValues(resource, field.name);
  const picked = facetSelection(filters, field.name)?.picked ?? [];
  if (known === null) return null;
  // A value picked from a link that no row holds any more is still shown picked.
  const values = [...new Set([...(known?.values ?? []), ...picked.filter((value) => value !== NONE)])];
  const options = [
    ...values.map((value) => ({ value, label: value })),
    ...(none && (known?.none || picked.includes(NONE)) ? [{ value: NONE, label: none }] : []),
  ];
  return (
    <Facet
      label={field.label}
      options={options}
      selected={picked}
      onChange={(next) => onChange(withFacet(filters, field.name, next))}
    />
  );
}

/** The periods a list can be narrowed to (workspace-2's period select). */
const PERIODS: readonly RangeOption[] = [
  { value: 'today', label: 'Today', hours: null },
  { value: '24h', label: 'Last 24 hours', hours: 24 },
  { value: '7d', label: 'Last 7 days', hours: 24 * 7 },
  { value: '30d', label: 'Last 30 days', hours: 24 * 30 },
  { value: 'all', label: 'All time', hours: null },
];

/** Where `period` starts, picked at `now`: today's midnight in the reader's zone, or so many hours back. */
export function periodStart(period: string, now: Date = new Date()): string | undefined {
  if (period === 'today') {
    const midnight = new Date(now);
    midnight.setHours(0, 0, 0, 0);
    return midnight.toISOString();
  }
  const hours = PERIODS.find((option) => option.value === period)?.hours;
  if (!hours) return undefined;
  const minute = 60_000;
  return new Date(Math.floor((now.getTime() - hours * 3_600_000) / minute) * minute).toISOString();
}

/**
 * Whether a start pinned earlier is still `period`: within a twentieth of
 * the period (and at least five minutes) of where it would start now — a
 * link to "the last 7 days" opened next week is "Since <then>".
 */
export function periodHolds(period: string, start: unknown, now: Date = new Date()): boolean {
  const expected = periodStart(period, now);
  const at = typeof start === 'string' ? new Date(start).getTime() : Number.NaN;
  if (!expected || Number.isNaN(at)) return false;
  if (period === 'today') return expected === new Date(at).toISOString();
  const hours = PERIODS.find((option) => option.value === period)?.hours ?? 0;
  return Math.abs(new Date(expected).getTime() - at) <= Math.max(5 * 60_000, hours * 3_600_000 * 0.05);
}

/**
 * The period a list is narrowed to, from the toolbar: a condition `field >=
 * <start>` among its filters, and its name beside it in the address
 * (`?range=7d`). The start is pinned when it is picked, so a link shows the
 * same rows tomorrow — and says "Since <then>" once that is no longer the
 * last seven days.
 */
/**
 * The list's filters once `period` is picked: every other condition kept, the
 * period's own replaced (or, for all time, removed). Where the list opens on
 * a default view, nothing left is "every row" said as such: an address with no
 * filters at all is one the list fills with its default view again.
 */
export function periodFilters(
  filters: readonly unknown[],
  field: string,
  period: string,
  { opensFiltered = false, now = new Date() }: { opensFiltered?: boolean; now?: Date } = {},
): ListFilter[] {
  const start = periodStart(period, now);
  const others = filters.filter((node) => !(isLeaf(node) && node.field === field && node.op === 'gte') && !isAllRows(node)) as ListFilter[];
  const next = start ? [...others, { field, op: 'gte', value: start }] : others;
  return next.length || !opensFiltered ? next : [ALL_ROWS];
}

function TimeRange({
  resource,
  field,
  filters,
  opensFiltered,
}: {
  resource: string;
  field: string;
  filters: readonly unknown[];
  /** The list declares a default view: "all time" over every row must stay every row. */
  opensFiltered: boolean;
}): ReactElement {
  const navigate = useNavigate();
  const location = useLocation();
  const [params] = useSearchParams();
  const leaf = filters.find((node): node is Leaf => isLeaf(node) && node.field === field && node.op === 'gte');
  const named = params.get('range');
  const value = !leaf ? 'all' : named && periodHolds(named, leaf.value) ? named : 'since';
  const options: RangeOption[] = [
    ...PERIODS,
    ...(value === 'since' ? [{ value: 'since', label: `Since ${formatWhen(leaf?.value)}`, hours: null }] : []),
  ];
  const pick = (period: string) => {
    if (period === 'since') return;
    const next = periodFilters(filters, field, period, { opensFiltered });
    const start = periodStart(period);
    // One navigation for both — the list's filters, from page one, and the
    // period's name. Two would race, and the second would undo the first.
    const search = new URLSearchParams(location.search);
    search.delete(`${resource}.filters`);
    search.delete(`${resource}.page`);
    const empty = { filters: [], sort: [], page: 1, pageSize: 10, search: '', visibleColumns: null };
    for (const [key, item] of serializeResourceState({ ...empty, filters: next as never }, { resource, defaults: empty })) {
      search.set(key, item);
    }
    if (start) search.set('range', period);
    else search.delete('range');
    navigate({ pathname: location.pathname, search: `?${search.toString()}` }, { replace: true });
  };
  return <RangeSelect value={value} onChange={pick} ranges={options} testId="list-range" />;
}

/**
 * The table block's faceted filter: a dashed button naming the facet and what
 * is picked, and a menu of options to tick. No counts: counting is a second
 * query per option against tables whose roles may not aggregate (ADR 005).
 */
function Facet({
  label,
  options,
  selected,
  onChange,
}: {
  label: string;
  options: { value: string; label: string }[];
  selected: string[];
  onChange: (next: string[]) => void;
}): ReactElement {
  const toggle = (value: string) =>
    onChange(selected.includes(value) ? selected.filter((v) => v !== value) : [...selected, value]);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="outline" className="border-dashed" />}>
        <PlusCircleIcon data-icon="inline-start" />
        {label}
        {selected.length ? (
          <>
            <Separator orientation="vertical" className="mx-0.5 h-4 data-vertical:self-center" />
            <Badge variant="secondary" className="rounded-sm px-1 font-normal">
              {selected.length === 1 ? options.find((o) => o.value === selected[0])?.label : `${selected.length} selected`}
            </Badge>
          </>
        ) : null}
      </DropdownMenuTrigger>
      <DropdownMenuContent className="max-h-80 w-56">
        <DropdownMenuGroup>
          <DropdownMenuLabel>{label}</DropdownMenuLabel>
          {options.map((option) => (
            <DropdownMenuCheckboxItem
              key={option.value}
              checked={selected.includes(option.value)}
              onCheckedChange={() => toggle(option.value)}
            >
              {option.label}
            </DropdownMenuCheckboxItem>
          ))}
        </DropdownMenuGroup>
        {selected.length ? (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onClick={() => onChange([])} className="justify-center">
              Clear filter
            </DropdownMenuItem>
          </>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/* ----------------------------------------------------------------- bulk bar */

/** The table block's bulk bar: how many are picked, clear, and what to do with them. */
function BulkBar({
  list,
  presentation,
  onDelete,
}: {
  list: ListController;
  presentation: Presentation;
  onDelete: (records: Doomed[]) => void;
}): ReactElement | null {
  const count = list.selection.ids.length;
  if (!count) return null;
  return (
    <div
      role="region"
      aria-label="Bulk actions"
      className="flex flex-col items-stretch gap-2 rounded-lg border bg-muted/50 p-2 sm:flex-row sm:items-center sm:py-1.5 sm:pr-1.5 sm:pl-3"
    >
      <div className="flex items-center justify-between gap-2 max-sm:pl-1">
        <span className="text-sm font-medium tabular-nums">{formatNumber(count)} selected</span>
        <Button
          variant="link"
          size="sm"
          className="px-1 text-muted-foreground max-sm:-mr-1"
          onClick={() => list.selection.clear()}
        >
          Clear
        </Button>
      </div>
      <div className="flex gap-1.5 sm:ml-auto">
        <Button
          variant="destructive"
          size="sm"
          onClick={() =>
            onDelete(
              list.selection.records.map((row) => ({
                id: String(row.id),
                name: recordTitles(row as Record<string, unknown>, list.def, presentation).title,
                relatedTo: titleRelation(row as Record<string, unknown>, list.def, presentation),
              })),
            )
          }
        >
          <Trash2Icon data-icon="inline-start" />
          Delete
        </Button>
      </div>
    </div>
  );
}

/** What the list's create button says: the stand's own word, or "New <thing>". */
function createLabel(presentation: Presentation, single: string): string {
  return presentation.create?.label ?? `New ${single.toLowerCase()}`;
}

/* -------------------------------------------------------------------- table */

function ariaSort(list: ListController, field: string): 'ascending' | 'descending' | undefined {
  const entry = list.sorting.value.find((s) => s.field === field);
  return entry ? (entry.direction === 'asc' ? 'ascending' : 'descending') : undefined;
}

function SortHeader({
  field,
  label,
  list,
  preset,
}: {
  field: string;
  label: string;
  list: ListController;
  /** The list's default order (`presentation.defaultSort`), which a click never lands back on silently. */
  preset?: SortEntry;
}): ReactElement {
  const entry = list.sorting.value.find((s) => s.field === field);
  const Icon = entry ? (entry.direction === 'asc' ? ArrowUpIcon : ArrowDownIcon) : ArrowUpDownIcon;
  return (
    <Button
      variant="ghost"
      size="sm"
      className="-ml-2.5 text-sm font-medium"
      aria-label={`Sort by ${label.toLowerCase()}`}
      onClick={() => {
        list.pagination.setPage(1);
        list.sorting.set(nextSort(list.sorting.value as SortEntry[], field, preset));
      }}
    >
      {label}
      <Icon data-icon="inline-end" className={cn(!entry && 'text-muted-foreground')} aria-hidden="true" />
    </Button>
  );
}

/** The header's select-all box: checked, empty, or table-1's minus when some of the page is picked. */
function SelectPage({ list }: { list: ListController }): ReactElement {
  const pageIds = list.rows.map((row) => String(row.id));
  const picked = list.selection.ids.filter((id) => pageIds.includes(id)).length;
  const allPicked = pageIds.length > 0 && picked === pageIds.length;
  const some = picked > 0 && !allPicked;
  return (
    <span className="relative inline-flex align-middle">
      <Checkbox
        aria-label="Select every row on this page"
        checked={allPicked}
        indeterminate={some}
        onCheckedChange={() =>
          list.selection.set(
            allPicked
              ? list.selection.ids.filter((id) => !pageIds.includes(id))
              : [...new Set([...list.selection.ids, ...pageIds])],
          )
        }
        className="data-indeterminate:border-primary data-indeterminate:bg-primary data-indeterminate:[&_svg]:hidden"
      />
      {some ? (
        <MinusIcon
          className="pointer-events-none absolute inset-0 m-auto size-3 text-primary-foreground"
          aria-hidden="true"
          data-testid="select-page-some"
        />
      ) : null}
    </span>
  );
}

/** A row's checkbox, named by the row the way a person knows it (`useRecordLabel`). */
function SelectRow({
  list,
  row,
  presentation,
}: {
  list: ListController;
  row: RowRecord;
  presentation: Presentation;
}): ReactElement {
  const id = String(row.id);
  const title = useRecordLabel(row as Record<string, unknown>, list.def, presentation);
  const isSelected = list.selection.ids.includes(id);
  return (
    <Checkbox
      aria-label={`Select ${title}`}
      checked={isSelected}
      onCheckedChange={() =>
        list.selection.set(isSelected ? list.selection.ids.filter((x) => x !== id) : [...list.selection.ids, id])
      }
    />
  );
}

/** A row's name, with its avatar and the line under it, linking to the record. */
function NameCell({
  list,
  row,
  presentation,
}: {
  list: ListController;
  row: RowRecord;
  presentation: Presentation;
}): ReactElement {
  const record = row as Record<string, unknown>;
  const href = list.routing.rowHref(row);
  const { title, subtitle } = recordTitles(record, list.def, presentation);
  const titleField = presentation.title ? listColumns(list.def).find((f) => f.name === presentation.title) : undefined;
  const people = usePresentation(titleField?.to ?? '');
  const value = titleField ? record[titleField.name] : undefined;
  // Named by a person (an invitation, by whom it is for): the people list's
  // own name cell — avatar, name, the address under it — with this row's
  // own line after the address, and the name still leading to this row.
  if (titleField?.kind === 'relation' && people.subjects && value != null && value !== '') {
    return <PersonCell subject={String(value)} href={href} detail={subtitle} />;
  }
  const content =
    titleField?.kind === 'relation' && record[titleField.name] != null && record[titleField.name] !== '' ? (
      <FieldValue field={titleField} value={record[titleField.name]} link={false} person={false} />
    ) : (
      title
    );
  return (
    <div className="flex min-w-0 items-center gap-3">
      {presentation.avatar ? <RecordAvatar name={title} /> : null}
      <div className="flex min-w-0 flex-col">
        {href ? (
          <Link to={href} className="truncate font-medium hover:underline hover:underline-offset-4">
            {content}
          </Link>
        ) : (
          <span className="truncate font-medium">{content}</span>
        )}
        {subtitle ? <span className="truncate text-xs text-muted-foreground">{subtitle}</span> : null}
      </div>
    </div>
  );
}

/**
 * The row menu, table-1's: Open, Edit, Copy ID, what the stand declares for
 * a row, then Delete after a separator. Not drawn when it would hold nothing
 * but Open, which a click on the row already does.
 */
function RowMenu({
  resource,
  list,
  row,
  presentation,
  onDelete,
  calls = false,
}: {
  resource: string;
  list: ListController;
  row: RowRecord;
  presentation: Presentation;
  onDelete: (records: Doomed[]) => void;
  /** The row is a person whose calls the role may read: "Calls" opens them. */
  calls?: boolean;
}): ReactElement | null {
  const app = useApp();
  const visibility = useVisibilityCtx();
  const record = row as Record<string, unknown>;
  const id = String(row.id);
  const href = list.routing.rowHref(row);
  const title = useRecordLabel(record, list.def, presentation);
  const actions = itemActions(list.def, record, 'row', visibility);
  const editHref = canDo(list.def, 'edit') ? hrefFor(app.registry, resource, { action: 'edit', id }) : undefined;
  const copyId = keyField(list.def)?.kind === 'id';
  const remove = canDo(list.def, 'delete');
  if (!editHref && !copyId && !actions.length && !remove && !calls) return null;
  const single = singularLabel(list.def, resource);
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label={`Actions for ${title}`} />}>
        <EllipsisIcon />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-48">
        {href ? <DropdownMenuItem render={<Link to={href} />}>Open</DropdownMenuItem> : null}
        {editHref ? <DropdownMenuItem render={<Link to={editHref} />}>Edit</DropdownMenuItem> : null}
        {copyId ? <CopyIdMenuItem value={id} label={copyIdLabel(keyField(list.def)?.label)} /> : null}
        {calls ? (
          <DropdownMenuItem render={<Link to={callsLink({ subject: id })} />} data-testid="row-calls">
            <ScrollTextIcon />
            Calls
          </DropdownMenuItem>
        ) : null}
        {actions.length ? <DropdownMenuSeparator /> : null}
        {actions.map((action) => (
          <ActionMenuItem key={action.name} resource={resource} action={action} record={record} />
        ))}
        {remove ? (
          <>
            <DropdownMenuSeparator />
            <DeleteMenuItem
              single={single}
              onSelect={() =>
                onDelete([
                  {
                    id,
                    name: recordTitles(record, list.def, presentation).title,
                    relatedTo: titleRelation(record, list.def, presentation),
                  },
                ])
              }
            />
          </>
        ) : null}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** Whether any row of this resource can have a menu with more than Open in it. */
function hasRowMenu(def: ResourceDef | undefined): boolean {
  const declared = ((def?.actions as { item?: { showIn?: readonly string[] }[] } | undefined)?.item ?? []).some(
    (action) => !action.showIn || action.showIn.includes('row'),
  );
  return canDo(def, 'edit') || canDo(def, 'delete') || keyField(def)?.kind === 'id' || declared;
}

/** Where a field column first appears: what the stand requires always, the first two from `md`, the rest from `lg`. */
function shownFrom(field: FieldMeta, index: number, required: string[]): 'lg' | undefined {
  return required.includes(field.name) || index < 2 ? undefined : 'lg';
}

function ListBody({
  resource,
  list,
  columns,
  presentation,
  named,
  bulk,
  plural,
  single,
  onDelete,
  calls,
}: {
  resource: string;
  list: ListController;
  columns: FieldMeta[];
  presentation: Presentation;
  named: boolean;
  bulk: boolean;
  plural: string;
  single: string;
  onDelete: (records: Doomed[]) => void;
  /** Each row is a person whose calls the role may read. */
  calls: boolean;
}): ReactElement {
  const scope = useListScope(resource, list);
  const navigate = useNavigate();
  const empty = emptyList(list, plural, single, presentation);
  if (empty) return empty;

  const menu = hasRowMenu(list.def) || calls;
  const preset = presentation.defaultSort;
  const nameLabel =
    (presentation.title ? listColumns(list.def).find((f) => f.name === presentation.title)?.label : undefined) ??
    'Name';
  const required = list.columns.required;
  // The phone list keeps what the stand requires, beyond the name, as facts.
  const facts = columns.filter((field) => required.includes(field.name));

  const table: Column<RowRecord>[] = [];
  if (bulk) {
    table.push({
      key: '__select',
      header: <SelectPage list={list} />,
      className: 'w-10',
      cell: (row) => (
        <SelectRow list={list} row={row} presentation={presentation} />
      ),
    });
  }
  if (named) {
    table.push({
      key: '__name',
      header: presentation.title ? (
        <SortHeader field={presentation.title} label={nameLabel} list={list} preset={preset} />
      ) : (
        nameLabel
      ),
      sort: presentation.title ? ariaSort(list, presentation.title) : undefined,
      cell: (row) => <NameCell list={list} row={row} presentation={presentation} />,
    });
  }
  if (presentation.status) {
    table.push({
      key: '__status',
      header: presentation.status.label,
      cell: (row) => <StatusBadge {...presentation.status!.of(row as Record<string, unknown>)} />,
    });
  }
  columns.forEach((field, index) => {
    const lead = !named && index === 0;
    table.push({
      key: field.name,
      // A derived column (a person's last sign-in) has no column in the
      // engine to order by: its heading is only its name.
      header: presentation.unsortable?.includes(field.name) ? (
        field.label
      ) : (
        <SortHeader field={field.name} label={field.label} list={list} preset={preset} />
      ),
      sort: presentation.unsortable?.includes(field.name) ? undefined : ariaSort(list, field.name),
      from: lead ? undefined : shownFrom(field, named ? index + 1 : index, required),
      className: lead ? 'font-medium' : 'text-muted-foreground',
      cell: (row) => {
        const value = <FieldValue field={field} value={(row as Record<string, unknown>)[field.name]} link={false} />;
        const href = lead ? list.routing.rowHref(row) : undefined;
        return href ? (
          <Link to={href} className="hover:underline hover:underline-offset-4">
            {value}
          </Link>
        ) : (
          value
        );
      },
    });
  });
  if (menu) {
    table.push({
      key: '__menu',
      header: <span className="sr-only">Actions</span>,
      align: 'end',
      className: 'w-12',
      cell: (row) => (
        <RowMenu
          resource={resource}
          list={list}
          row={row}
          presentation={presentation}
          onDelete={onDelete}
          calls={calls}
        />
      ),
    });
  }

  const phoneRow = (row: RowRecord) => {
    const record = row as Record<string, unknown>;
    const state = presentation.status?.of(record);
    const lead = named ? undefined : columns[0];
    return (
      <>
        <div className="flex items-start gap-3">
          {bulk ? (
            <span className="pt-0.5">
              <SelectRow list={list} row={row} presentation={presentation} />
            </span>
          ) : null}
          <div className="min-w-0 flex-1">
            {lead ? (
              <span className="font-medium">
                <FieldValue field={lead} value={record[lead.name]} link={false} />
              </span>
            ) : (
              <NameCell list={list} row={row} presentation={presentation} />
            )}
          </div>
          <div className="flex shrink-0 items-center gap-1">
            {state ? <StatusBadge {...state} /> : null}
            {menu ? (
              <RowMenu
                resource={resource}
                list={list}
                row={row}
                presentation={presentation}
                onDelete={onDelete}
                calls={calls}
              />
            ) : null}
          </div>
        </div>
        {facts.filter((field) => field !== lead).length ? (
          <div
            className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground"
            data-testid="row-facts"
          >
            {facts
              .filter((field) => field !== lead)
              .map((field, index) => (
                <span key={field.name} className="flex min-w-0 items-center gap-1.5">
                  {index > 0 ? <span aria-hidden="true">·</span> : null}
                  <span>{field.label}</span>
                  <FieldValue field={field} value={record[field.name]} link={false} />
                </span>
              ))}
          </div>
        ) : null}
      </>
    );
  };

  return (
    <DataTable<RowRecord>
      label={plural}
      columns={table}
      rows={waiting(list) ? undefined : list.rows}
      rowKey={(row) => String(row.id)}
      isRowSelected={(row) => list.selection.ids.includes(String(row.id))}
      onRowClick={(row) => {
        const href = list.routing.rowHref(row);
        // One that ends a text selection was somebody copying a value.
        if (!href || window.getSelection()?.toString()) return;
        navigate(href);
      }}
      phoneRow={phoneRow}
      empty={
        atDefaultView(list, presentation, scope) ? (
          {
            title: 'Nothing here right now',
            description: presentation.defaultView!.empty,
            action: (
              <Button
                variant="outline"
                onClick={() => {
                  list.pagination.setPage(1);
                  list.filters.set([ALL_ROWS] as never);
                }}
              >
                Show all
              </Button>
            ),
          }
        ) : (
          {
            title: 'Nothing matches',
            description: 'Try another search or filter, or clear them.',
            action: (
              <Button
                variant="outline"
                onClick={() => clearFilters(list, presentation)}
              >
                <XIcon data-icon="inline-start" />
                Clear filters
              </Button>
            ),
          }
        )
      }
      testId="resource-table"
    />
  );
}

/**
 * What a list says instead of rows, or `null` when it has rows to show (or a
 * search that matched nothing, which the table says inside its frame):
 * refused, past the end, or nothing yet.
 */
function emptyList(
  list: ListController,
  plural: string,
  single: string,
  presentation: Presentation,
): ReactElement | null {
  if (list.query.error) {
    return (
      <ErrorState
        title={`The ${plural.toLowerCase()} could not be loaded`}
        description={list.query.error.message}
        action={<RetryButton onRetry={list.query.refetch} />}
      />
    );
  }
  if (waiting(list) || list.rows.length > 0) return null;
  if (list.pagination.page > 1) {
    // Past the last row — a full last page leaves Next enabled when the
    // engine reports no total, and a link can name any page.
    return (
      <EmptyState
        title="No more rows"
        description={`Page ${list.pagination.page} is past the end of the list.`}
        action={
          <Button variant="outline" onClick={() => list.pagination.setPage(1)}>
            Back to the first page
          </Button>
        }
      />
    );
  }
  // A search or a filter that matched nothing is said inside the table's frame.
  if (narrowed(list)) return null;
  const creates = canDo(list.def, 'create');
  return (
    <EmptyState
      title={`No ${plural.toLowerCase()} yet`}
      description={presentation.emptyDescription ?? (creates ? 'When one is created it will be listed here.' : undefined)}
      action={
        creates ? (
          <ButtonLink to={list.routing.createHref}>
            <PlusIcon data-icon="inline-start" />
            {createLabel(presentation, single)}
          </ButtonLink>
        ) : null
      }
    />
  );
}

/* -------------------------------------------------------------------- pager */

function ListPager({ list, bulk }: { list: ListController; bulk: boolean }): ReactElement {
  const { page, pageSize, pageSizeOptions, total, setPage, setPageSize } = list.pagination;
  const pageCount = total === undefined ? undefined : Math.max(1, Math.ceil(total / pageSize));
  const hasNext = pageCount === undefined ? list.rows.length >= pageSize : page < pageCount;
  const picked = list.selection.ids.length;
  const where = pageCount === undefined ? `page ${page}` : `page ${page} of ${pageCount}`;
  const label =
    bulk && picked
      ? `${formatNumber(picked)} of ${formatNumber(list.rows.length)} on this page selected`
      : total === undefined
        ? `${formatNumber(list.rows.length)} shown, ${where}`
        : `${formatNumber(total)} in all, ${where}`;
  return (
    <Pager
      label={label}
      onPrevious={page > 1 ? () => setPage(page - 1) : null}
      onNext={hasNext ? () => setPage(page + 1) : null}
      pageSize={{
        value: pageSize,
        options: pageSizeOptions.length ? pageSizeOptions : [10, 25, 50],
        onChange: (size) => setPageSize(size),
      }}
      testId="list-pager"
    />
  );
}

/* ----------------------------------------------------------------- activity */

const TONE_ICON: Record<StatusTone, LucideIcon> = {
  positive: CheckIcon,
  negative: CircleAlertIcon,
  waiting: ClockIcon,
  neutral: MinusIcon,
  info: DotIcon,
};

/** The day a moment falls on, in the reader's time zone: the feed's groups. */
function dayOf(at: Date): string {
  return `${at.getFullYear()}-${at.getMonth() + 1}-${at.getDate()}`;
}

/** A day's heading in the feed: Today, Yesterday, else the date the panel prints everywhere. */
export function dayLabel(at: Date, now: Date = new Date()): string {
  if (dayOf(at) === dayOf(now)) return 'Today';
  const yesterday = new Date(now);
  yesterday.setDate(now.getDate() - 1);
  if (dayOf(at) === dayOf(yesterday)) return 'Yesterday';
  return formatWhen(at, 'date', now);
}

/** How far "Load older activity" reaches each time, and how far at most. */
const ACTIVITY_STEP = 25;
const ACTIVITY_MOST = 500;

/**
 * Records laid out as list-2's activity feed: grouped by the day they
 * happened, each one its state in words, who it was about, the facts the
 * list shows, and the time; "Load older activity" under it. Each entry
 * opens its record.
 */
function ActivityBody({
  resource,
  list,
  presentation,
  plural,
}: {
  resource: string;
  list: ListController;
  presentation: Presentation;
  plural: string;
}): ReactElement {
  // An entry opened beside the feed (`presentation.inspect`), by its id in
  // the address; j and k move to the next and the previous one.
  const inspecting = Boolean(presentation.inspect);
  const inspected = useInspectorItem(presentation.inspect ?? 'item');
  const openId = inspecting ? inspected.item : null;
  useStepThrough(
    list.rows.map((row) => String(row.id)),
    openId,
    inspected.open,
  );

  const empty = emptyList(list, plural, plural, presentation);
  if (empty) return empty;
  const at = presentation.at!;
  if (waiting(list)) {
    return (
      <div className="flex flex-col gap-6" aria-busy="true" data-testid="activity">
        {Array.from({ length: 4 }, (_, index) => (
          <div key={index} className="flex gap-3">
            <Skeleton className="size-8 rounded-full" />
            <div className="flex flex-1 flex-col gap-2 pt-1.5">
              <Skeleton className="h-4 w-48" />
              <Skeleton className="h-3 w-64" />
            </div>
          </div>
        ))}
      </div>
    );
  }
  if (!list.rows.length) {
    return (
      <EmptyState
        filtered
        title="Nothing matches"
        description={
          presentation.timeRange
            ? 'Nothing matches this search, filter or period. Try another, or clear them.'
            : 'Try another search or filter, or clear them.'
        }
        onClear={() => clearFilters(list, presentation)}
      />
    );
  }

  const covered = new Set(presentation.status?.covers ?? []);
  const facts = listColumns(list.def).filter(
    (field) =>
      field.name !== at && field.name !== presentation.title && field.name !== presentation.subtitle && !covered.has(field.name),
  );
  const groups: { key: string; label: string; rows: RowRecord[] }[] = [];
  for (const row of list.rows) {
    const when = toDate((row as Record<string, unknown>)[at]);
    const key = when ? dayOf(when) : 'undated';
    const last = groups[groups.length - 1];
    if (last && last.key === key) last.rows.push(row);
    else groups.push({ key, label: when ? dayLabel(when) : 'Undated', rows: [row] });
  }
  const { pageSize, setPageSize } = list.pagination;
  const older = list.rows.length >= pageSize && pageSize < ACTIVITY_MOST;
  const opened = openId ? (list.rows.find((row) => String(row.id) === openId) ?? null) : null;

  const feed = (
    <div className="flex flex-col gap-6" data-testid="activity">
      {groups.map((group) => (
        <section key={group.key} aria-label={group.label} className="flex flex-col gap-1">
          <h2 className="mb-3 text-xs text-muted-foreground heading-xs">{group.label}</h2>
          <ol className="flex flex-col">
            {group.rows.map((row, index) => (
              <ActivityItem
                key={String(row.id)}
                list={list}
                row={row}
                presentation={presentation}
                facts={facts}
                last={index === group.rows.length - 1}
                onOpen={inspecting ? () => inspected.open(String(row.id)) : undefined}
                selected={openId === String(row.id)}
              />
            ))}
          </ol>
        </section>
      ))}
      {older ? (
        <Button
          variant="outline"
          className="self-center"
          onClick={() => setPageSize(Math.min(pageSize + ACTIVITY_STEP, ACTIVITY_MOST))}
        >
          Load older activity
        </Button>
      ) : null}
    </div>
  );
  // Nothing open: the feed alone, the same element the skeleton was.
  if (!inspecting || !openId) return feed;
  return (
    <InspectorLayout
      inspector={
        <EntryInspector
          resource={resource}
          list={list}
          record={opened as Record<string, unknown> | null}
          presentation={presentation}
          onClose={inspected.close}
        />
      }
    >
      {feed}
    </InspectorLayout>
  );
}

/**
 * One entry, whole, beside the feed: agent-8's inspector. Its state and the
 * moment in the head; every fact it has, ids copyable and the person leading
 * to their page; and for each record it points at, the feed narrowed to it
 * ("Every event for this person").
 */
function EntryInspector({
  resource,
  list,
  record,
  presentation,
  onClose,
}: {
  resource: string;
  list: ListController;
  record: Record<string, unknown> | null;
  presentation: Presentation;
  onClose: () => void;
}): ReactElement {
  const app = useApp();
  const single = singularLabel(list.def, resource);
  if (!record) {
    return (
      <Inspector open onClose={onClose} title={single} icon={ScrollTextIcon} testId="entry-inspector">
        {waiting(list) ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <p className="text-sm text-pretty text-muted-foreground">
            This entry is not among those shown. Load older activity, change the search or period, or close this.
          </p>
        )}
      </Inspector>
    );
  }
  const state = presentation.status?.of(record);
  const covered = new Set(presentation.status?.covers ?? []);
  const fields = fieldsOf(list.def).filter(
    (field) => field.isVisible(record) && !covered.has(field.name) && !isEmptyValue(record[field.name]),
  );
  const facts: Fact[] = [
    ...(state ? [{ label: presentation.status!.label, value: <StatusBadge {...state} /> }] : []),
    ...fields.map((field) => ({
      label: field.label,
      value:
        field.name === presentation.at ? (
          <span className="flex flex-col">
            <When value={record[field.name]} />
            <When value={record[field.name]} style="relative" className="text-xs text-muted-foreground" />
          </span>
        ) : (
          <FieldValue field={field} value={record[field.name]} />
        ),
    })),
  ];
  const listHref = hrefFor(app.registry, resource, { action: 'list' });
  const narrowTo = fields.filter((field) => field.kind === 'relation');
  return (
    <Inspector
      open
      onClose={onClose}
      title={state?.label ?? recordTitles(record, list.def, presentation).title}
      description={presentation.at ? formatWhen(record[presentation.at]) : undefined}
      icon={TONE_ICON[state?.tone ?? 'info']}
      testId="entry-inspector"
    >
      <FactList facts={facts} />
      {narrowTo.length ? (
        <div className="flex flex-col gap-2 border-t pt-4 text-sm">
          {narrowTo.map((field) => (
            <TextLink
              key={field.name}
              to={filteredListHref(listHref, resource, { field: field.name, op: 'eq', value: record[field.name] })}
              data-testid="entry-inspector-narrow"
            >
              Every {single.toLowerCase()} for this {field.label.toLowerCase()}
            </TextLink>
          ))}
        </div>
      ) : null}
      <p className="text-xs text-muted-foreground">j and k move to the next and the previous entry.</p>
    </Inspector>
  );
}

function isEmptyValue(value: unknown): boolean {
  if (value === null || value === undefined || value === '') return true;
  return typeof value === 'object' && !Array.isArray(value) && Object.keys(value as object).length === 0;
}

function ActivityItem({
  list,
  row,
  presentation,
  facts,
  last,
  onOpen,
  selected = false,
}: {
  list: ListController;
  row: RowRecord;
  presentation: Presentation;
  facts: FieldMeta[];
  last: boolean;
  /** Opens the entry beside the feed, instead of on its own page. */
  onOpen?: () => void;
  selected?: boolean;
}): ReactElement {
  const record = row as Record<string, unknown>;
  const href = list.routing.rowHref(row);
  const state = presentation.status?.of(record);
  const Icon = TONE_ICON[state?.tone ?? 'info'];
  const shown = facts.filter((field) => record[field.name] !== null && record[field.name] !== undefined && record[field.name] !== '');
  return (
    <li
      className={cn('relative flex gap-3 pb-6 last:pb-2', selected && 'rounded-lg bg-muted/50')}
      aria-current={selected ? 'true' : undefined}
      data-testid="activity-entry"
    >
      {!last ? (
        <span aria-hidden="true" className="absolute top-10 bottom-1 left-4 w-px -translate-x-1/2 bg-border" />
      ) : null}
      <span
        className={cn(
          'relative flex size-8 shrink-0 items-center justify-center rounded-full border bg-background text-muted-foreground',
          state?.tone === 'negative' && 'text-destructive',
        )}
      >
        <Icon className="size-4" aria-hidden="true" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1 pt-1.5">
        <div className="flex flex-col gap-x-3 gap-y-0.5 sm:flex-row sm:items-baseline sm:justify-between">
          <p className="text-sm text-pretty">
            {onOpen ? (
              <button
                type="button"
                onClick={onOpen}
                className="rounded-sm text-left font-medium outline-none hover:underline hover:underline-offset-4 focus-visible:ring-2 focus-visible:ring-ring/50"
              >
                {state?.label ?? recordTitles(record, list.def, presentation).title}
              </button>
            ) : href ? (
              <Link to={href} className="font-medium hover:underline hover:underline-offset-4">
                {state?.label ?? recordTitles(record, list.def, presentation).title}
              </Link>
            ) : (
              <span className="font-medium">{state?.label}</span>
            )}
            <ActivityWho record={record} list={list} presentation={presentation} />
          </p>
          <When
            value={record[presentation.at!]}
            style="time"
            className="shrink-0 text-xs text-muted-foreground"
          />
        </div>
        {shown.length ? (
          <p className="flex flex-wrap gap-x-3 gap-y-0.5 text-xs text-muted-foreground">
            {shown.map((field) => (
              <span key={field.name} className="flex min-w-0 items-center gap-1">
                {field.label}
                <span className="text-foreground">
                  <FieldValue field={field} value={record[field.name]} link={false} />
                </span>
              </span>
            ))}
          </p>
        ) : null}
      </div>
    </li>
  );
}

/**
 * Who an entry is about: the related record by name and the line under it;
 * with nobody related (a refused sign-in for an address nobody has), what
 * names the entry instead — the address that was typed.
 */
/**
 * Whether `typed` is one of the related person's own values — their address
 * or name — ignoring case: what the row already shows when it names them.
 */
export function sameAddress(typed: string, record: unknown): boolean {
  const wanted = typed.trim().toLowerCase();
  if (!record || typeof record !== 'object') return false;
  return Object.values(record as Record<string, unknown>).some(
    (value) => typeof value === 'string' && value.trim().toLowerCase() === wanted,
  );
}

function ActivityWho({
  record,
  list,
  presentation,
}: {
  record: Record<string, unknown>;
  list: ListController;
  presentation: Presentation;
}): ReactElement | null {
  const titleField = presentation.title ? fieldsOf(list.def).find((f) => f.name === presentation.title) : undefined;
  const { title, subtitle } = recordTitles(record, list.def, presentation);
  const related =
    titleField?.kind === 'relation' && titleField.to && record[titleField.name] != null && record[titleField.name] !== ''
      ? titleField
      : undefined;
  // The person, read through the same batched lookup the name below uses,
  // so this asks nothing more. (With no relation it asks nothing at all.)
  const { record: relatedRecord } = useRelatedRecord(
    related?.to ?? list.def?.name ?? '',
    related ? (record[related.name] as string) : null,
  );
  // A title that is only the record's key names nothing a person reads.
  const typed = related ? subtitle : title && title !== String(record.id) ? title : undefined;
  // The address typed is said only when it is not the person's own: "Sign-in
  // refused · operator@example.com · operator@example.com" says nothing twice.
  const named = related && typed && sameAddress(typed, relatedRecord) ? undefined : typed;
  if (!related && !named) return null;
  return (
    <span className="text-muted-foreground">
      {' · '}
      {related ? (
        <span className="text-foreground">
          <RelationName to={related.to!} id={record[related.name]} />
        </span>
      ) : null}
      {related && named ? ' · ' : null}
      {named ?? null}
    </span>
  );
}
