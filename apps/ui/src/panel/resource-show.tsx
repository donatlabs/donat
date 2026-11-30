import { useState, type ReactElement } from 'react';
import { Link, useNavigate, useParams } from 'react-router';
import { hrefFor, type ResourceDef } from '@refinest/core';
import { useApp, useDeleteOne, useList, useOne, useVisibilityCtx } from '@refinest/react';
import { DatabaseIcon, EllipsisIcon, PencilIcon, PlusIcon, Trash2Icon } from 'lucide-react';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import { DropdownMenu, DropdownMenuContent, DropdownMenuTrigger } from '@/components/ui/dropdown-menu';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { ActionButton, ActionMenuItem, itemActions } from './actions';
import { FieldValue } from './field-value';
import { ButtonLink } from './link';
import { failureMessage, notify } from './notify';
import { Page } from './page';
import { RecordFormDialog } from './record-dialog';
import { RecordAvatar, StatusBadge, recordTitles, usePresentation } from './presentation';
import {
  canDo,
  fieldsOf,
  formatDateTime,
  listColumns,
  pluralLabel,
  singularLabel,
  splitDateTime,
  type FieldMeta,
} from './resource-meta';
import { ErrorState, LoadingState, RetryButton } from './states';

/**
 * One record, on the "Donat" record view block (view-4): a header with the
 * record's mark, name, state and actions; line tabs — an overview and one per
 * resource that points at this one; summary cards; and the record's details
 * in a column on the right (a tab of their own on a narrow screen).
 *
 * The page never names a resource: which fields are tiles, what names a
 * record and what its state is come from the stand's presentation; which
 * records are related comes from the relation fields other resources declare.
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
  const listHref = `/${resource}`;
  const [tab, setTab] = useState('overview');

  if (query.isLoading) return <LoadingState />;
  if (query.isError) {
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
        <ErrorState
          title={`No such ${single.toLowerCase()}`}
          description="It may have been deleted, or the link is wrong."
          action={
            <Button variant="outline" onClick={() => navigate(listHref)}>
              Back to the list
            </Button>
          }
        />
      </Page>
    );
  }

  const fields = fieldsOf(def).filter((field) => field.isVisible(record));
  const byName = new Map(fields.map((field) => [field.name, field]));
  const { title, subtitle } = recordTitles(record, def, presentation);
  const titleField = presentation.title ? byName.get(presentation.title) : undefined;
  // A record named only by its id is titled by what it is; a UUID is not a
  // heading anybody reads.
  const titledById = title === String(record.id) && titleField?.kind !== 'relation';
  const heading = titledById ? single : title;
  const status = presentation.status?.of(record);
  const actions = itemActions(def, record, 'show', visibility);
  const highlights = (presentation.highlights ?? [])
    .map((name) => byName.get(name))
    .filter((field): field is FieldMeta => Boolean(field));
  const related = relatedResources(app.registry.list(), resource);
  const editHref = hrefFor(app.registry, resource, { action: 'edit', id });

  const details = (
    <div className="flex flex-col gap-6">
      <div className="flex items-center justify-between gap-2">
        <h2 className="mb-0 text-sm text-foreground heading-xs">Details</h2>
        {canDo(def, 'edit') ? (
          <ButtonLink variant="ghost" size="sm" className="-mr-2.5" to={editHref}>
            <PencilIcon data-icon="inline-start" />
            Change
          </ButtonLink>
        ) : null}
      </div>
      <dl className="grid grid-cols-[6.5rem_1fr] gap-x-4 gap-y-3 text-sm">
        {fields.map((field) =>
          // A code the status puts into words (an event's kind); a yes/no
          // field it covers (Blocked) still reads Yes or No.
          status && field.kind === 'string' && presentation.status?.covers?.includes(field.name) ? (
            // The field the status already says, said the same way.
            <PropertyRow key={field.name} field={field} value={record[field.name]} said={status.label} />
          ) : (
            <PropertyRow key={field.name} field={field} value={record[field.name]} />
          ),
        )}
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
                <DatabaseIcon className="size-6" />
              </span>
            )}
            <div className="flex min-w-0 flex-col gap-2">
              <div className="flex flex-wrap items-center gap-2">
                <h1 className="mb-0 heading-md break-words">
                  {titleField?.kind === 'relation' && record[titleField.name] != null && record[titleField.name] !== '' ? (
                    <FieldValue field={titleField} value={record[titleField.name]} link={false} />
                  ) : (
                    heading
                  )}
                </h1>
                {status ? <StatusBadge {...status} /> : null}
              </div>
              <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-sm text-muted-foreground">
                <span>{single}</span>
                {subtitle ? <span className="break-all">{subtitle}</span> : null}
                {titledById ? <span className="font-mono text-xs leading-5">{title}</span> : null}
                {record.created_at ? <span>Created {formatDateTime(record.created_at)}</span> : null}
              </div>
            </div>
          </div>
          <div className="flex flex-wrap gap-2 sm:shrink-0 sm:flex-nowrap">
            {actions
              .filter((action) => action.pinned)
              .map((action) => (
                <ActionButton key={action.name} resource={resource} action={action} record={record} />
              ))}
            {actions.some((action) => !action.pinned) ? (
              // What a record offers but does not put first (blocking a
              // person) waits behind the header's "…", as on a list row.
              <DropdownMenu>
                <DropdownMenuTrigger
                  render={<Button variant="outline" size="icon" aria-label={`More for ${heading}`} data-testid="record-more" />}
                >
                  <EllipsisIcon />
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-48">
                  {actions
                    .filter((action) => !action.pinned)
                    .map((action) => (
                      <ActionMenuItem key={action.name} resource={resource} action={action} record={record} />
                    ))}
                </DropdownMenuContent>
              </DropdownMenu>
            ) : null}
            {canDo(def, 'delete') ? (
              <DeleteButton resource={resource} id={id} name={heading} single={single} listHref={listHref} />
            ) : null}
            {canDo(def, 'edit') ? (
              <ButtonLink to={editHref}>
                <PencilIcon data-icon="inline-start" />
                Edit
              </ButtonLink>
            ) : null}
          </div>
        </div>

        <Tabs value={tab} onValueChange={(value) => setTab(String(value))} className="mt-5 gap-0">
          <div className="overflow-x-auto border-b px-4 sm:px-6">
            <TabsList variant="line" className="justify-start gap-4 sm:gap-5">
              <TabsTrigger value="overview" className="flex-none px-0">
                Overview
              </TabsTrigger>
              {related.map(({ def: other }) => (
                <TabsTrigger key={other.name} value={other.name} className="flex-none px-0">
                  {pluralLabel(other, other.name)}
                </TabsTrigger>
              ))}
              <TabsTrigger value="details" className="flex-none px-0 lg:hidden">
                Details
              </TabsTrigger>
            </TabsList>
          </div>

          <TabsContent value="overview" className="flex flex-col gap-4 p-4 sm:p-6">
            {highlights.length ? (
              <div
                className={cn(
                  'grid grid-cols-2 gap-3',
                  highlights.length >= 4 ? 'xl:grid-cols-4' : 'md:grid-cols-3',
                )}
              >
                {highlights.map((field) => {
                  const when = field.kind === 'dateTime' ? splitDateTime(record[field.name]) : undefined;
                  return (
                    <Card key={field.name} size="sm" className="gap-1">
                      <CardHeader>
                        <CardDescription>{field.label}</CardDescription>
                      </CardHeader>
                      <CardContent className="flex min-w-0 flex-col gap-0.5">
                        <span className="truncate font-heading text-xl font-semibold tracking-tight tabular-nums">
                          {when ? when.date : <FieldValue field={field} value={record[field.name]} />}
                        </span>
                        {when ? <span className="text-xs text-muted-foreground tabular-nums">{when.time}</span> : null}
                      </CardContent>
                    </Card>
                  );
                })}
              </div>
            ) : null}
            {related.map((entry) => (
              <RelatedCard
                key={entry.def.name}
                entry={entry}
                id={id}
                limit={5}
                onViewAll={() => setTab(entry.def.name)}
              />
            ))}
            {/* On a narrow screen the details column is gone; the overview still says them. */}
            <Card className="lg:hidden">
              <CardContent>{details}</CardContent>
            </Card>
          </TabsContent>
          {related.map((entry) => (
            <TabsContent key={entry.def.name} value={entry.def.name} className="flex flex-col gap-4 p-4 sm:p-6">
              <RelatedCard entry={entry} id={id} limit={25} />
            </TabsContent>
          ))}
          <TabsContent value="details" className="p-4 sm:p-6 lg:hidden">
            {details}
          </TabsContent>
        </Tabs>
      </div>
      <aside className="hidden w-80 shrink-0 border-l p-6 lg:block">{details}</aside>
    </div>
  );
}

/** One property in the details column: a muted label, the value beside it. */
function PropertyRow({
  field,
  value,
  said,
}: {
  field: FieldMeta;
  value: unknown;
  /** Words to show instead of the raw value (a status the presentation names). */
  said?: string;
}): ReactElement {
  return (
    <>
      <dt className="text-muted-foreground">{field.label}</dt>
      <dd className="min-w-0 break-words">{said ?? <FieldValue field={field} value={value} />}</dd>
    </>
  );
}

interface Related {
  def: ResourceDef;
  /** The relation field on `def` that points at the record shown. */
  via: string;
}

/** Every resource with a relation field pointing at `resource`. */
function relatedResources(defs: readonly ResourceDef[], resource: string): Related[] {
  const out: Related[] = [];
  for (const other of defs) {
    const via = fieldsOf(other).find((field) => field.kind === 'relation' && field.to === resource);
    if (via) out.push({ def: other, via: via.name });
  }
  return out;
}

/**
 * The records of another resource that point at this one, as the record
 * view block's card with a table inside: state, the first few columns, open.
 */
function RelatedCard({
  entry,
  id,
  limit,
  onViewAll,
}: {
  entry: Related;
  id: string;
  limit: number;
  onViewAll?: () => void;
}): ReactElement {
  const app = useApp();
  const { def, via } = entry;
  const presentation = usePresentation(def.name);
  const plural = pluralLabel(def, def.name);
  const list = useList(def.name, {
    filter: { field: via, op: 'eq', value: id },
    pagination: { kind: 'offset', page: 1, pageSize: limit },
  });
  const rows = (list.data?.data ?? []) as Array<Record<string, unknown>>;
  const [creating, setCreating] = useState(false);
  const relatedSingle = singularLabel(def, def.name);
  const covered = new Set(presentation.status?.covers ?? []);
  const columns = listColumns(def)
    .filter((field) => field.name !== via && field.name !== presentation.title && !covered.has(field.name))
    .slice(0, 3);
  const summary = list.isLoading
    ? 'Loading…'
    : list.isError
      ? failureMessage(list.error, 'They could not be loaded.')
      : rows.length
        ? `${rows.length}${rows.length === limit ? '+' : ''} linked to this record`
        : 'None linked to this record yet.';

  return (
    <Card>
      <CardHeader>
        <CardTitle>
          <h2 className="mb-0 heading-xs">{plural}</h2>
        </CardTitle>
        <CardDescription className="tabular-nums">{summary}</CardDescription>
        <CardAction className="flex gap-1">
          {onViewAll && rows.length ? (
            <Button variant="ghost" size="sm" onClick={onViewAll}>
              View all
            </Button>
          ) : null}
          {canDo(def, 'create') ? (
            <Button variant="outline" size="sm" onClick={() => setCreating(true)}>
              <PlusIcon data-icon="inline-start" />
              New {relatedSingle.toLowerCase()}
            </Button>
          ) : null}
        </CardAction>
      </CardHeader>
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
        <CardContent>
          <Skeleton className="h-16 w-full" />
        </CardContent>
      ) : rows.length ? (
        <CardContent className="px-0">
          <Table>
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                {presentation.status ? <TableHead className="pl-6">{presentation.status.label}</TableHead> : null}
                {columns.map((field, index) => (
                  <TableHead key={field.name} className={cn(!presentation.status && index === 0 && 'pl-6')}>
                    {field.label}
                  </TableHead>
                ))}
                <TableHead className="w-0 pr-6">
                  <span className="sr-only">Open</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {rows.map((row) => {
                const href = hrefFor(app.registry, def.name, { action: 'show', id: String(row.id) });
                const state = presentation.status?.of(row);
                return (
                  <TableRow key={String(row.id)}>
                    {state ? (
                      <TableCell className="pl-6">
                        <StatusBadge {...state} />
                      </TableCell>
                    ) : null}
                    {columns.map((field, index) => (
                      <TableCell
                        key={field.name}
                        className={cn('text-muted-foreground', !state && index === 0 && 'pl-6')}
                      >
                        <FieldValue field={field} value={row[field.name]} link={false} />
                      </TableCell>
                    ))}
                    <TableCell className="pr-6 text-right">
                      <Link to={href} className="text-sm font-medium hover:underline hover:underline-offset-4">
                        Open
                      </Link>
                    </TableCell>
                  </TableRow>
                );
              })}
            </TableBody>
          </Table>
        </CardContent>
      ) : null}
    </Card>
  );
}

function DeleteButton({
  resource,
  id,
  name,
  single,
  listHref,
}: {
  resource: string;
  id: string;
  name: string;
  single: string;
  listHref: string;
}): ReactElement {
  const navigate = useNavigate();
  const { mutateAsync: deleteOne } = useDeleteOne(resource);
  const [open, setOpen] = useState(false);
  const [deleting, setDeleting] = useState(false);

  async function confirm(): Promise<void> {
    setDeleting(true);
    try {
      await deleteOne({ id });
      notify.success(`${single} deleted`);
      setOpen(false);
      navigate(listHref);
    } catch (error) {
      notify.error(failureMessage(error, `The ${single.toLowerCase()} was not deleted.`));
    } finally {
      setDeleting(false);
    }
  }

  return (
    <AlertDialog open={open} onOpenChange={(next) => !deleting && setOpen(next)}>
      <Button variant="destructive" onClick={() => setOpen(true)}>
        <Trash2Icon data-icon="inline-start" />
        Delete
      </Button>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle className="break-words">Delete {single.toLowerCase()}?</AlertDialogTitle>
          <AlertDialogDescription>
            <span className="block font-medium text-foreground break-words">{name}</span>
            This cannot be undone.
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={deleting}>Cancel</AlertDialogCancel>
          <AlertDialogAction variant="destructive" disabled={deleting} onClick={() => void confirm()}>
            {deleting ? 'Deleting…' : 'Delete'}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
