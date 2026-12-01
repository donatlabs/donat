import { Fragment, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type ReactElement } from 'react';
import { Link, useNavigate, useParams, useSearchParams } from 'react-router';
import { hrefFor, type ResourceDef } from '@refinest/core';
import { serializeResourceState, useApp, useList, useOne, useVisibilityCtx } from '@refinest/react';
import { ChevronRightIcon, DatabaseIcon, EllipsisIcon, FileQuestionIcon, InboxIcon, PencilIcon, PlusIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle } from '@/components/ui/empty';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { ListFilter } from '../stands/types';
import {
  ActionButton,
  ActionMenuItem,
  CopyIdMenuItem,
  DeleteMenuItem,
  DeleteRecordsDialog,
  copyIdLabel,
  itemActions,
} from './actions';
import { FieldValue } from './field-value';
import { IdValue, Unbroken } from './ids';
import { ButtonLink } from './link';
import { failureMessage } from './notify';
import { Page, SectionCard } from './page';
import { RecordFormDialog } from './record-dialog';
import { RecordAvatar, StatusBadge, recordTitles, titleRelation, usePresentation } from './presentation';
import { useReadableResources } from './readable';
import {
  canDo,
  fieldsOf,
  keyField,
  listColumns,
  pluralLabel,
  singularLabel,
  type FieldMeta,
} from './resource-meta';
import { ErrorState, RetryButton } from './states';
import { useSharedJournal } from './call-outcomes';
import { SubjectCalls, SubjectCallsTile } from './subject-calls';
import { When } from './when';
import { RESOURCE_ICON_NAMES, isResourceIconName } from '../layout/resource-icons';
import { useStand } from '../stands/stand-context';
import { LongText } from './long-text';

/**
 * One record, on the "Donat" record view block (view-4): a header with the
 * record's mark, name, state and actions — the main ones as buttons that
 * share a phone's width, the rest (Copy ID, Delete) under a More menu; line
 * tabs — an overview and one per resource that points at this one; summary
 * cards; and the record's details in a column on the right, which is a tab
 * of its own on a narrow screen.
 *
 * The page never names a resource: which fields are tiles, what names a
 * record and what its state is come from the stand's presentation; which
 * records are related comes from the relation fields other resources declare
 * — those the role may read. A record that is a person sessions name
 * (`presentation.subjects`) has a Calls tab and a tile for their calls, where
 * the role reads everybody's calls.
 */
export function ResourceShow({ resource }: { resource: string }): ReactElement {
  const app = useApp();
  const navigate = useNavigate();
  const visibility = useVisibilityCtx();
  const presentation = usePresentation(resource);
  const { id = '' } = useParams();
  const def = app.registry.get(resource);
  const query = useOne(resource, { id });
  const single = singularLabel(def, resource);
  const listHref = hrefFor(app.registry, resource, { action: 'list' });
  // The record a stand is about (`context`, a console's organization) has its
  // sections as pages of their own in the sidebar: its page is its overview
  // and its details, not a strip of tabs repeating the sidebar.
  const { stand } = useStand();
  const sectionsArePages = stand.resources.some((entry) => entry.context && entry.name === resource);
  // The open tab is in the address (`?tab=`), so the sidebar can link to one.
  const [search, setSearch] = useSearchParams();
  const tab = search.get('tab') || 'overview';
  const setTab = (value: string) =>
    setSearch(
      (current) => {
        const next = new URLSearchParams(current);
        if (value === 'overview') next.delete('tab');
        else next.set('tab', value);
        return next;
      },
      { replace: true },
    );
  // An address from before the sections were pages (`?tab=releases`) opens
  // that section's page, scoped to this record, rather than an empty tab.
  const strayTab =
    sectionsArePages && !['overview', 'details', 'calls'].includes(tab) ? tab : undefined;
  useEffect(() => {
    if (!strayTab) return;
    const via = relatedResources(app.registry.list(), resource).find(({ def: other }) => other.name === strayTab)?.via;
    if (!via) {
      setSearch(
        (current) => {
          const next = new URLSearchParams(current);
          next.delete('tab');
          return next;
        },
        { replace: true },
      );
      return;
    }
    const list = hrefFor(app.registry, strayTab, { action: 'list' });
    navigate(filteredListHref(list, strayTab, { field: via, op: 'eq', value: id }), { replace: true });
  }, [strayTab, app.registry, resource, id, navigate, setSearch]);
  // On a phone the tabs scroll sideways: the open one is brought into view,
  // and the strip starts on a whole tab — never on the tail of a cut one.
  const tabStrip = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const strip = tabStrip.current;
    if (!strip) return;
    // Hidden tabs (Details from `lg` up) take no room.
    const triggers = [...strip.querySelectorAll<HTMLElement>('[role="tab"]')].filter((trigger) => trigger.offsetWidth > 0);
    const active = triggers.findIndex((trigger) => trigger.getAttribute('aria-selected') === 'true');
    if (active < 0) return;
    // Where each tab sits in the strip's content, whatever it is scrolled to.
    const left = strip.getBoundingClientRect().left - strip.scrollLeft;
    const at = triggers.map((trigger) => trigger.getBoundingClientRect().left - left);
    const pad = at[0]!;
    const start = tabStripStart(
      triggers.map((trigger, index) => ({ start: at[index]! - pad, width: trigger.offsetWidth })),
      active,
      strip.clientWidth - pad * 2,
    );
    // Scrolled at all, the first whole tab sits at the strip's very edge: the
    // padding would otherwise show the tail of the tab before it.
    strip.scrollLeft = start === 0 ? 0 : start + pad;
  }, [tab]);
  const [deleting, setDeleting] = useState(false);
  const readable = useReadableResources();
  const journal = useSharedJournal(Boolean(presentation.subjects));

  if (query.isLoading) return <RecordSkeleton />;
  // The data provider answers a key nothing has with `record-not-found`:
  // that is "no such user", with a way back, not a failure to retry.
  const missing = query.isError && (query.error as { code?: unknown } | null)?.code === 'record-not-found';
  if (query.isError && !missing) {
    return (
      <Page>
        <ErrorState
          title={`This ${single.toLowerCase()} could not be loaded`}
          description={failureMessage(query.error, 'The engine did not answer.')}
          action={<RetryButton onRetry={() => void query.refetch()} />}
        />
      </Page>
    );
  }
  const record = query.data?.data as Record<string, unknown> | undefined;
  if (!record) {
    return (
      <Page>
        <NotFound
          title={`No such ${single.toLowerCase()}`}
          description="It may have been deleted, or the link is wrong — or your role may not see it."
          back={{ to: listHref, label: `Back to ${pluralLabel(def, resource).toLowerCase()}` }}
        />
      </Page>
    );
  }

  const fields = fieldsOf(def).filter((field) => field.isVisible(record));
  const byName = new Map(fields.map((field) => [field.name, field]));
  const { title, subtitle } = recordTitles(record, def, presentation);
  const titleField = presentation.title ? byName.get(presentation.title) : undefined;
  const key = keyField(def);
  // A record named only by its key is titled by what it is; a UUID is not a
  // heading anybody reads — and a secret one is not printed at all.
  const titledById = (title === '' || title === String(record.id)) && titleField?.kind !== 'relation';
  const heading = titledById ? single : title;
  const status = presentation.status?.of(record);
  const actions = itemActions(def, record, 'show', visibility);
  // A record's header keeps the stand's pinned actions as buttons and the
  // rest behind "…", so its title is not squeezed.
  const unpinned = actions.filter((action) => !action.pinned);
  const highlights = (presentation.highlights ?? [])
    .map((name) => byName.get(name))
    .filter((field): field is FieldMeta => Boolean(field));
  // Only what the role may read: a card the engine would refuse says nothing.
  const related = relatedResources(app.registry.list(), resource).filter(({ def: other }) =>
    readable === undefined ? false : readable.includes(other.name),
  );
  const calls = journal.totals && record.id !== undefined && record.id !== null;
  const editHref = canDo(def, 'edit') ? hrefFor(app.registry, resource, { action: 'edit', id }) : undefined;
  const copyId = key?.kind === 'id';
  const remove = canDo(def, 'delete');
  const createdAt = byName.get('created_at')?.kind === 'dateTime' ? record.created_at : undefined;
  // What the status badge in the header already says (a person's Blocked, an
  // event's kind) is not a row of its own as well: `status.covers` names
  // those fields for the list and the record alike. They stay in the form.
  const covered = new Set(status ? (presentation.status?.covers ?? []) : []);
  // A long text keeps its lines on the page's width (`LongText`), not in a details row.
  const detailFields = fields.filter(
    (field) => !covered.has(field.name) && field.kind !== 'text' && !field.writeOnly,
  );
  const longTexts = fields.filter(
    (field) =>
      field.kind === 'text' &&
      !covered.has(field.name) &&
      typeof record[field.name] === 'string' &&
      record[field.name] !== '',
  );

  const details = (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between gap-2">
        <h2 className="mb-0 text-sm text-foreground heading-xs">Details</h2>
        {editHref ? (
          <Tooltip>
            <TooltipTrigger
              render={<ButtonLink variant="ghost" size="icon-sm" className="-mr-1.5" to={editHref} aria-label="Edit" />}
            >
              <PencilIcon />
            </TooltipTrigger>
            <TooltipContent>Edit</TooltipContent>
          </Tooltip>
        ) : null}
      </div>
      <dl className="grid grid-cols-[6.5rem_1fr] gap-x-4 gap-y-3 text-sm">
        {detailFields.map((field) => (
          <PropertyRow key={field.name} field={field} value={record[field.name]} />
        ))}
      </dl>
    </div>
  );

  return (
    <div className="flex min-h-full" data-testid="pageShow">
      <div className="min-w-0 flex-1">
        <div className="flex flex-col gap-4 px-4 pt-6 sm:flex-row sm:items-start sm:justify-between sm:px-6">
          <div className="flex min-w-0 items-center gap-4">
            {presentation.avatar ? (
              <RecordAvatar name={title} size="lg" />
            ) : (
              <span className="flex size-14 shrink-0 items-center justify-center rounded-xl bg-muted text-muted-foreground">
                <RecordMark resource={resource} />
              </span>
            )}
            <div className="flex min-w-0 flex-col gap-2">
              {/* An address is one word: the title is cut with an ellipsis
                  (the whole of it in its tooltip) rather than widen the page. */}
              <div className="flex min-w-0 flex-wrap items-center gap-2" data-testid="record-title-row">
                <h1 className="mb-0 max-w-full min-w-0 truncate heading-md" title={heading} data-testid="record-title">
                  {titleField?.kind === 'relation' && record[titleField.name] != null && record[titleField.name] !== '' ? (
                    <FieldValue field={titleField} value={record[titleField.name]} link={false} person={false} />
                  ) : (
                    heading
                  )}
                </h1>
                {status ? <StatusBadge {...status} /> : null}
              </div>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-0.5 text-sm text-muted-foreground">
                <span>{single}</span>
                {subtitle ? <Unbroken value={subtitle} /> : null}
                {titledById && key?.kind !== 'secret' ? (
                  <IdValue value={String(record.id)} label={key?.label.toLowerCase() ?? 'id'} />
                ) : null}
                {createdAt ? (
                  <span>
                    Created <When value={createdAt} />
                  </span>
                ) : null}
              </div>
            </div>
          </div>
          <div className="flex gap-2 sm:shrink-0">
            {actions
              .filter((action) => action.pinned)
              .map((action) => (
                <ActionButton
                  key={action.name}
                  resource={resource}
                  action={action}
                  record={record}
                  className="flex-1 sm:flex-none"
                />
              ))}
            {editHref ? (
              <ButtonLink to={editHref} className="flex-1 sm:flex-none">
                <PencilIcon data-icon="inline-start" />
                Edit
              </ButtonLink>
            ) : null}
            {copyId || remove || unpinned.length ? (
              // One "…" for everything a record offers but does not put
              // first: the stand's unpinned actions (blocking a person), the
              // key to copy, and Delete after a separator — as on a list row.
              <DropdownMenu>
                <Tooltip>
                  <TooltipTrigger
                    render={
                      <DropdownMenuTrigger
                        render={<Button variant="outline" size="icon" aria-label="More actions" data-testid="record-more" />}
                      />
                    }
                  >
                    <EllipsisIcon />
                  </TooltipTrigger>
                  <TooltipContent>More actions</TooltipContent>
                </Tooltip>
                <DropdownMenuContent align="end" className="w-48">
                  {unpinned.map((action) => (
                    <ActionMenuItem key={action.name} resource={resource} action={action} record={record} />
                  ))}
                  {copyId ? <CopyIdMenuItem value={String(record.id)} label={copyIdLabel(key?.label)} /> : null}
                  {(copyId || unpinned.length > 0) && remove ? <DropdownMenuSeparator /> : null}
                  {remove ? <DeleteMenuItem single={single} onSelect={() => setDeleting(true)} /> : null}
                </DropdownMenuContent>
              </DropdownMenu>
            ) : null}
          </div>
        </div>
        {deleting ? (
          <DeleteRecordsDialog
            resource={resource}
            records={[{ id, name: heading, relatedTo: titleRelation(record, def, presentation) }]}
            open
            onOpenChange={(open) => !open && setDeleting(false)}
            onDeleted={() => navigate(listHref)}
          />
        ) : null}

        <Tabs value={tab} onValueChange={(value) => setTab(String(value))} className="mt-5 gap-0">
          <div
            ref={tabStrip}
            // With its sections in the sidebar, the record's page is its
            // overview: from `lg` up, where its details are a column, there
            // is no other tab to choose.
            className={cn('overflow-x-auto border-b px-4 sm:px-6', sectionsArePages && !calls && 'lg:hidden')}
            data-testid="record-tab-strip"
          >
            <TabsList variant="line" className="justify-start gap-4 sm:gap-5">
              <TabsTrigger value="overview" className="flex-none px-0">
                Overview
              </TabsTrigger>
              {(sectionsArePages ? [] : related).map(({ def: other }) => (
                <TabsTrigger key={other.name} value={other.name} className="flex-none px-0">
                  {pluralLabel(other, other.name)}
                </TabsTrigger>
              ))}
              {calls ? (
                <TabsTrigger value="calls" className="flex-none px-0" data-testid="tab-calls">
                  Calls
                </TabsTrigger>
              ) : null}
              <TabsTrigger value="details" className="flex-none px-0 lg:hidden">
                Details
              </TabsTrigger>
            </TabsList>
          </div>

          <TabsContent value="overview" className="flex flex-col gap-4 p-4 sm:p-6">
            {highlights.length || calls ? (
              <div
                className={cn(
                  'grid grid-cols-2 gap-3',
                  highlights.length + (calls ? 1 : 0) >= 4 ? 'xl:grid-cols-4' : 'md:grid-cols-3',
                )}
              >
                {highlights.map((field) => (
                  <Card key={field.name} size="sm" className="gap-1">
                    <CardHeader>
                      <CardDescription>{field.label}</CardDescription>
                    </CardHeader>
                    <CardContent className="flex min-w-0 flex-col gap-0.5">
                      <span className="truncate font-heading text-xl font-semibold tracking-tight tabular-nums">
                        {field.kind === 'dateTime' && record[field.name] ? (
                          <When value={record[field.name]} style="date" />
                        ) : (
                          <FieldValue field={field} value={record[field.name]} />
                        )}
                      </span>
                      {field.kind === 'dateTime' && record[field.name] ? (
                        <When value={record[field.name]} style="time" className="text-xs text-muted-foreground" />
                      ) : null}
                    </CardContent>
                  </Card>
                ))}
                {calls ? <SubjectCallsTile subject={String(record.id)} onOpen={() => setTab('calls')} /> : null}
              </div>
            ) : null}
            {longTexts.map((field) => (
              <LongText key={field.name} title={field.label} value={String(record[field.name])} />
            ))}
            {related.map((entry) => (
              <RelatedCard key={entry.def.name} entry={entry} id={id} limit={5} />
            ))}
          </TabsContent>
          {(sectionsArePages ? [] : related).map((entry) => (
            <TabsContent key={entry.def.name} value={entry.def.name} className="flex flex-col gap-4 p-4 sm:p-6">
              <RelatedCard entry={entry} id={id} limit={25} />
            </TabsContent>
          ))}
          {calls ? (
            <TabsContent value="calls" className="flex min-w-0 flex-col gap-4 p-4 sm:p-6" data-testid="tab-calls-content">
              <SubjectCalls subject={String(record.id)} />
            </TabsContent>
          ) : null}
          {/* On a narrow screen the details column is gone; its tab says them, once. */}
          <TabsContent value="details" className="p-4 sm:p-6 lg:hidden">
            {details}
          </TabsContent>
        </Tabs>
      </div>
      <aside className="hidden w-80 shrink-0 border-l p-6 lg:block">{details}</aside>
    </div>
  );
}

/** While the record loads: the page's own shape — header, tabs, tiles, details — in skeletons. */
export function RecordSkeleton(): ReactElement {
  return (
    <div className="flex min-h-full" aria-busy="true" data-testid="record-loading">
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-4 px-4 pt-6 sm:px-6">
          <Skeleton className="size-14 rounded-xl" />
          <div className="flex flex-col gap-2">
            <Skeleton className="h-6 w-48" />
            <Skeleton className="h-4 w-64" />
          </div>
        </div>
        <div className="mt-5 flex gap-5 border-b px-4 pb-2 sm:px-6">
          <Skeleton className="h-5 w-16" />
          <Skeleton className="h-5 w-20" />
        </div>
        <div className="grid grid-cols-2 gap-3 p-4 sm:p-6 md:grid-cols-3">
          {Array.from({ length: 3 }, (_, index) => (
            <Skeleton key={index} className="h-20 rounded-xl" />
          ))}
        </div>
      </div>
      <aside className="hidden w-80 shrink-0 flex-col gap-3 border-l p-6 lg:flex">
        {Array.from({ length: 5 }, (_, index) => (
          <Skeleton key={index} className="h-4 w-full" />
        ))}
      </aside>
    </div>
  );
}

/**
 * Nothing at this address: the empty block (empty-section-1) with a way back.
 * Also the panel's 404, for an address no screen answers.
 */
export function NotFound({
  title,
  description,
  back,
}: {
  title: string;
  description: string;
  back: { to: string; label: string };
}): ReactElement {
  return (
    <Empty className="border border-dashed" data-testid="not-found">
      <EmptyHeader>
        <EmptyMedia variant="icon">
          <FileQuestionIcon />
        </EmptyMedia>
        <EmptyTitle>{title}</EmptyTitle>
        <EmptyDescription>{description}</EmptyDescription>
      </EmptyHeader>
      <EmptyContent>
        <ButtonLink variant="outline" to={back.to}>
          {back.label}
        </ButtonLink>
      </EmptyContent>
    </Empty>
  );
}

/** One property in the details column: a muted label, the value beside it. */
function PropertyRow({ field, value }: { field: FieldMeta; value: unknown }): ReactElement {
  return (
    <>
      <dt className="text-muted-foreground">{field.label}</dt>
      <dd className="min-w-0 break-words">
        <FieldValue field={field} value={value} />
      </dd>
    </>
  );
}

interface Related {
  def: ResourceDef;
  /** The relation field on `def` that points at the record shown. */
  via: string;
}

/** Every resource with a relation field pointing at `resource`. */
export function relatedResources(defs: readonly ResourceDef[], resource: string): Related[] {
  const out: Related[] = [];
  for (const other of defs) {
    const via = fieldsOf(other).find((field) => field.kind === 'relation' && field.to === resource);
    if (via) out.push({ def: other, via: via.name });
  }
  return out;
}

/**
 * Where a strip of tabs that scrolls sideways should start so that tab
 * `active` is wholly in view: at the very start when it fits there,
 * otherwise at the first tab from which it fits — so the strip always
 * begins on a whole tab, never on the tail of one cut off ("tations").
 * `tabs` are each tab's start and width from the strip's first tab;
 * `visible` is how much of the strip shows.
 */
export function tabStripStart(tabs: readonly { start: number; width: number }[], active: number, visible: number): number {
  const target = tabs[active];
  if (!target) return 0;
  const end = target.start + target.width;
  if (end <= visible) return 0;
  for (const tab of tabs) {
    if (end - tab.start <= visible) return tab.start;
  }
  return target.start;
}

/**
 * The address of `resource`'s list showing only the rows `filter` keeps: the
 * list's own URL state, so the list opens filtered, says so in its toolbar,
 * and pages through all of them.
 */
export function filteredListHref(base: string, resource: string, filter: ListFilter): string {
  const defaults = { filters: [], sort: [], page: 1, pageSize: 10, search: '', visibleColumns: null };
  const params = serializeResourceState({ ...defaults, filters: [filter as never] }, { resource, defaults });
  return `${base}?${params.toString()}`;
}

/** A click on a link or button inside the row is that control's, not the row's. */
function fromInside(event: MouseEvent | KeyboardEvent): boolean {
  const target = event.target as HTMLElement | null;
  // Out of a portal (a dialog opened from the card): never the row's.
  if (target && !event.currentTarget.contains(target)) return true;
  const control = target?.closest('a, button');
  return Boolean(control && event.currentTarget.contains(control));
}

/**
 * The records of another resource that point at this one: the record view
 * block's card with a table inside, through `SectionCard` — state, the first
 * few columns; a row opens its record, and "View all" opens that resource's
 * list filtered to this record.
 */
function RelatedCard({ entry, id, limit }: { entry: Related; id: string; limit: number }): ReactElement {
  const app = useApp();
  const navigate = useNavigate();
  const { def, via } = entry;
  const presentation = usePresentation(def.name);
  const plural = pluralLabel(def, def.name);
  const filter = { field: via, op: 'eq', value: id };
  const list = useList(def.name, {
    filter,
    pagination: { kind: 'offset', page: 1, pageSize: limit },
  });
  const rows = (list.data?.data ?? []) as Array<Record<string, unknown>>;
  const [creating, setCreating] = useState(false);
  const relatedSingle = singularLabel(def, def.name);
  const covered = new Set(presentation.status?.covers ?? []);
  // The stand's own choice for this card, else the first three columns that
  // say something the page does not: not the record it points at, nor a
  // title that is that record (an invitation, named by its person).
  const chosen = presentation.related?.columns;
  const columns = chosen
    ? chosen
        .map((name) => listColumns(def).find((field) => field.name === name) ?? fieldsOf(def).find((field) => field.name === name))
        .filter((field): field is FieldMeta => Boolean(field))
    : listColumns(def)
        .filter((field) => field.name !== via && field.name !== presentation.title && !covered.has(field.name))
        .slice(0, 3);
  const count = list.isLoading
    ? 'Loading…'
    : list.isError
      ? `The ${plural.toLowerCase()} could not be loaded.`
      : rows.length
        ? `${rows.length}${rows.length === limit ? '+' : ''} linked to this record.`
        : undefined;
  const note = presentation.related?.note;
  const summary = note && !list.isError ? [count, note].filter(Boolean).join(' ') : count;
  const viewAll = filteredListHref(hrefFor(app.registry, def.name, { action: 'list' }), def.name, filter);
  const open = (row: Record<string, unknown>) =>
    navigate(hrefFor(app.registry, def.name, { action: 'show', id: String(row.id) }));

  return (
    <SectionCard
      title={plural}
      description={summary}
      flush={rows.length > 0}
      testId={`related-${def.name}`}
      action={
        <>
          {rows.length ? (
            <ButtonLink variant="ghost" size="sm" to={viewAll}>
              View all
            </ButtonLink>
          ) : null}
          {canDo(def, 'create') ? (
            <Button variant="outline" size="sm" onClick={() => setCreating(true)}>
              <PlusIcon data-icon="inline-start" />
              New {relatedSingle.toLowerCase()}
            </Button>
          ) : null}
        </>
      }
    >
      {/* Made from here, it is for this record: the relation is filled in and not offered. */}
      <RecordFormDialog
        resource={def.name}
        mode="create"
        defaults={{ [via]: id }}
        open={creating}
        onClose={() => setCreating(false)}
        onDone={() => {
          setCreating(false);
          void list.refetch();
        }}
      />
      {list.isLoading ? (
        <div className="flex flex-col gap-2" aria-busy="true">
          <Skeleton className="h-4 w-full" />
          <Skeleton className="h-4 w-2/3" />
        </div>
      ) : list.isError ? (
        <div className="flex flex-wrap items-center justify-between gap-2 text-sm text-muted-foreground">
          <span>{failureMessage(list.error, 'The engine did not answer.')}</span>
          <RetryButton onRetry={() => void list.refetch()} />
        </div>
      ) : rows.length ? (
        <Table>
          <TableHeader>
            <TableRow className="hover:bg-transparent">
              {presentation.status && !chosen ? (
                <TableHead className="pl-4 text-muted-foreground">{presentation.status.label}</TableHead>
              ) : null}
              {columns.map((field, index) => (
                <Fragment key={field.name}>
                  <TableHead
                    className={cn('text-muted-foreground', (chosen || !presentation.status) && index === 0 && 'pl-4')}
                  >
                    {field.label}
                  </TableHead>
                  {/* Chosen columns lead with the record's name, its state beside it. */}
                  {presentation.status && chosen && index === 0 ? (
                    <TableHead className="text-muted-foreground">{presentation.status.label}</TableHead>
                  ) : null}
                </Fragment>
              ))}
              <TableHead className="w-0 pr-4">
                <span className="sr-only">Open</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {rows.map((row) => {
              const state = presentation.status?.of(row);
              const ended = presentation.ended?.(row) ?? false;
              return (
                <TableRow
                  key={String(row.id)}
                  tabIndex={0}
                  className={cn(
                    'cursor-pointer focus-visible:bg-muted/50 focus-visible:outline-none',
                    ended && 'bg-muted/30 text-muted-foreground',
                  )}
                  data-ended={ended || undefined}
                  onClick={(event) => {
                    if (!fromInside(event)) open(row);
                  }}
                  onKeyDown={(event) => {
                    if ((event.key === 'Enter' || event.key === ' ') && !fromInside(event)) {
                      event.preventDefault();
                      open(row);
                    }
                  }}
                >
                  {state && !chosen ? (
                    <TableCell className="pl-4">
                      <StatusBadge {...state} />
                    </TableCell>
                  ) : null}
                  {columns.map((field, index) => (
                    <Fragment key={field.name}>
                      <TableCell
                        className={cn(
                          // The record's own name, where the stand chose to show it, reads first.
                          field.name === presentation.title && !ended ? 'font-medium text-foreground' : 'text-muted-foreground',
                          (chosen || !state) && index === 0 && 'pl-4',
                        )}
                      >
                        <FieldValue field={field} value={row[field.name]} link={false} />
                      </TableCell>
                      {state && chosen && index === 0 ? (
                        <TableCell>
                          <StatusBadge {...state} />
                        </TableCell>
                      ) : null}
                    </Fragment>
                  ))}
                  <TableCell className="pr-4 text-right">
                    <Link
                      to={hrefFor(app.registry, def.name, { action: 'show', id: String(row.id) })}
                      aria-label={`Open ${relatedSingle.toLowerCase()}`}
                      className="inline-flex text-muted-foreground hover:text-foreground"
                    >
                      <ChevronRightIcon className="size-4" />
                    </Link>
                  </TableCell>
                </TableRow>
              );
            })}
          </TableBody>
        </Table>
      ) : (
        // Nothing linked yet: a line, not a block — the card is one of several.
        <p className="flex items-center gap-2 text-sm text-muted-foreground" data-testid="related-empty">
          <InboxIcon className="size-4 shrink-0" aria-hidden="true" />
          None linked to this record yet.
        </p>
      )}
    </SectionCard>
  );
}

/** The record's mark: the icon its stand gives the resource, a database where it gives none. */
function RecordMark({ resource }: { resource: string }): ReactElement {
  const { stand } = useStand();
  const declared = stand.resources.find((entry) => entry.name === resource)?.icon;
  const Icon = isResourceIconName(declared) ? RESOURCE_ICON_NAMES[declared] : DatabaseIcon;
  return <Icon className="size-6" data-testid="record-mark" />;
}
