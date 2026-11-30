import { useEffect, useState, type ReactElement } from 'react';
import { Link, useNavigate } from 'react-router';
import { hrefFor } from '@refinest/core';
import {
  useApp,
  useDeleteOne,
  useResourceList,
  useVisibilityCtx,
  type FilterFieldSpec,
  type RowRecord,
} from '@refinest/react';
import {
  ArrowDownIcon,
  ArrowUpDownIcon,
  ArrowUpIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  EllipsisIcon,
  PlusCircleIcon,
  PlusIcon,
  SearchIcon,
  Settings2Icon,
  Trash2Icon,
  XIcon,
} from 'lucide-react';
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
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import type { Presentation } from '../stands/types';
import { ActionMenuItem, itemActions } from './actions';
import { FieldValue } from './field-value';
import { ButtonLink } from './link';
import { failureMessage, notify } from './notify';
import { Page, PageHeader } from './page';
import { RecordAvatar, StatusBadge, recordTitles, usePresentation } from './presentation';
import { canDo, listColumns, pluralLabel, singularLabel, type FieldMeta } from './resource-meta';
import { EmptyState, ErrorState, RetryButton } from './states';

/**
 * A resource's list, on the "Donat" table block (table-1) with its whole
 * toolbar: search, a faceted filter per yes/no field, reset, a View menu to
 * pick columns; row selection with a bulk bar; the name cell with an avatar
 * and a second line; a status column; a row menu; rows per page and paging.
 *
 * The state — page, size, search, filters, sort, columns — lives in the URL
 * through `useResourceList`, so a list can be linked to and survives a reload.
 */
export function ResourceList({ resource }: { resource: string }): ReactElement {
  const list = useResourceList(resource);
  const presentation = usePresentation(resource);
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
  const columns = (named
    ? visible.filter((f) => f.name !== presentation.title && f.name !== presentation.subtitle)
    : visible
  ).filter((f) => !covered.has(f.name));

  return (
    <Page className="max-w-6xl gap-4">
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
      <Toolbar list={list} all={all} named={named} presentation={presentation} />
      <BulkBar resource={resource} list={list} single={single} plural={plural} />
      <ListBody
        resource={resource}
        list={list}
        columns={columns}
        presentation={presentation}
        named={named}
        plural={plural}
        single={single}
      />
      {list.rows.length > 0 || list.pagination.page > 1 ? <Pager list={list} /> : null}
    </Page>
  );
}

type ListController = ReturnType<typeof useResourceList>;

/**
 * On a narrow screen a list keeps its name column, the status and the row
 * menu; the rest appear from `md` up — the table block's answer to a phone.
 */
function responsive(index: number): string | undefined {
  return index >= 1 ? 'hidden md:table-cell' : undefined;
}

/* ------------------------------------------------------------------ toolbar */

function Toolbar({
  list,
  all,
  named,
  presentation,
}: {
  list: ListController;
  all: FieldMeta[];
  named: boolean;
  presentation: Presentation;
}): ReactElement {
  const searchField = list.def?.views?.list?.searchField as string | undefined;
  const searchLabel = searchField
    ? `Search by ${(all.find((c) => c.name === searchField)?.label ?? searchField).toLowerCase()}`
    : undefined;
  const facets = list.filters.available.filter((spec) => spec.kind.kind === 'boolean');
  const covered = new Set(presentation.status?.covers ?? []);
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
      {facets.map((spec) => (
        <BooleanFacet key={spec.field} spec={spec} list={list} />
      ))}
      {list.filters.isFiltered ? (
        <Button
          variant="ghost"
          onClick={() => {
            list.pagination.setPage(1);
            list.filters.clearAll();
          }}
        >
          Reset
          <XIcon data-icon="inline-end" />
        </Button>
      ) : null}
      {optional.length ? (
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

/** The table block's faceted filter, for a yes/no field: pick Yes, No, or both. */
function BooleanFacet({ spec, list }: { spec: FilterFieldSpec; list: ListController }): ReactElement {
  const current = list.filters.value.find(
    (f) => 'field' in f && f.field === spec.field,
  ) as { field: string; op: string; value?: unknown } | undefined;
  const selected = current ? [String(current.value)] : [];
  const options = [
    { value: 'true', label: 'Yes' },
    { value: 'false', label: 'No' },
  ];
  const others = list.filters.value.filter((f) => !('field' in f && f.field === spec.field));
  const apply = (next: string[]) => {
    list.pagination.setPage(1);
    // Both picked is the same as neither: every row.
    list.filters.set(
      next.length === 1 ? [...others, { field: spec.field, op: 'eq', value: next[0] === 'true' }] : others,
    );
  };
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="outline" className="border-dashed" />}>
        <PlusCircleIcon data-icon="inline-start" />
        {spec.label}
        {selected.length ? (
          <>
            <Separator orientation="vertical" className="mx-0.5 h-4 data-vertical:self-center" />
            <Badge variant="secondary" className="rounded-sm px-1 font-normal">
              {options.find((o) => o.value === selected[0])?.label}
            </Badge>
          </>
        ) : null}
      </DropdownMenuTrigger>
      <DropdownMenuContent className="w-48">
        <DropdownMenuGroup>
          <DropdownMenuLabel>{spec.label}</DropdownMenuLabel>
          {options.map((option) => (
            <DropdownMenuCheckboxItem
              key={option.value}
              checked={selected.includes(option.value)}
              onCheckedChange={() =>
                apply(
                  selected.includes(option.value)
                    ? selected.filter((v) => v !== option.value)
                    : [...selected, option.value],
                )
              }
            >
              {option.label}
            </DropdownMenuCheckboxItem>
          ))}
        </DropdownMenuGroup>
        {selected.length ? (
          <>
            <DropdownMenuSeparator />
            <DropdownMenuItem onClick={() => apply([])} className="justify-center">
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
  resource,
  list,
  single,
  plural,
}: {
  resource: string;
  list: ListController;
  single: string;
  plural: string;
}): ReactElement | null {
  const { mutateAsync: deleteOne } = useDeleteOne(resource);
  const [confirming, setConfirming] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const count = list.selection.ids.length;
  if (!count) return null;
  const noun = count === 1 ? single.toLowerCase() : plural.toLowerCase();

  async function remove(): Promise<void> {
    setDeleting(true);
    let done = 0;
    try {
      // One at a time: the engine answers each delete under the role's own
      // permission, and a refusal stops here with the rest untouched.
      for (const id of list.selection.ids) {
        await deleteOne({ id });
        done += 1;
      }
      notify.success(`${done} ${noun} deleted`);
      list.selection.clear();
      setConfirming(false);
    } catch (error) {
      notify.error(
        failureMessage(error, 'A delete was refused.'),
        done ? `${done} of ${count} were deleted before it.` : undefined,
      );
    } finally {
      setDeleting(false);
      list.query.refetch();
    }
  }

  return (
    <div
      role="region"
      aria-label="Bulk actions"
      className="flex flex-col items-stretch gap-2 rounded-lg border bg-muted/50 p-2 sm:flex-row sm:items-center sm:py-1.5 sm:pr-1.5 sm:pl-3"
    >
      <div className="flex items-center justify-between gap-2 max-sm:pl-1">
        <span className="text-sm font-medium tabular-nums">{count} selected</span>
        <Button
          variant="link"
          size="sm"
          className="px-1 text-muted-foreground max-sm:-mr-1"
          onClick={() => list.selection.clear()}
        >
          Clear
        </Button>
      </div>
      {canDo(list.def, 'delete') ? (
        <div className="flex gap-1.5 sm:ml-auto">
          <AlertDialog open={confirming} onOpenChange={(next) => !deleting && setConfirming(next)}>
            <Button variant="destructive" size="sm" onClick={() => setConfirming(true)}>
              <Trash2Icon data-icon="inline-start" />
              Delete
            </Button>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>
                  Delete {count} {noun}?
                </AlertDialogTitle>
                <AlertDialogDescription>This cannot be undone.</AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel disabled={deleting}>Cancel</AlertDialogCancel>
                <AlertDialogAction variant="destructive" disabled={deleting} onClick={() => void remove()}>
                  {deleting ? 'Deleting…' : `Delete ${count}`}
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        </div>
      ) : null}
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

function SortHeader({ field, label, list }: { field: string; label: string; list: ListController }): ReactElement {
  const entry = list.sorting.value.find((s) => s.field === field);
  const Icon = entry ? (entry.direction === 'asc' ? ArrowUpIcon : ArrowDownIcon) : ArrowUpDownIcon;
  return (
    <Button
      variant="ghost"
      size="sm"
      className="-ml-2.5 text-sm font-medium"
      aria-label={`Sort by ${label.toLowerCase()}`}
      onClick={() => list.sorting.toggle(field)}
    >
      {label}
      <Icon data-icon="inline-end" className={cn(!entry && 'text-muted-foreground')} aria-hidden="true" />
    </Button>
  );
}

function ListBody({
  resource,
  list,
  columns,
  presentation,
  named,
  plural,
  single,
}: {
  resource: string;
  list: ListController;
  columns: FieldMeta[];
  presentation: Presentation;
  named: boolean;
  plural: string;
  single: string;
}): ReactElement {
  if (list.query.error) {
    return (
      <ErrorState
        title={`The ${plural.toLowerCase()} could not be loaded`}
        description={list.query.error.message}
        action={<RetryButton onRetry={list.query.refetch} />}
      />
    );
  }
  if (!list.query.isLoading && list.rows.length === 0 && list.pagination.page > 1) {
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
  if (!list.query.isLoading && list.rows.length === 0 && !list.filters.isFiltered) {
    return (
      <EmptyState
        title={`No ${plural.toLowerCase()} yet`}
        description={canDo(list.def, 'create') ? 'When one is created it will be listed here.' : undefined}
        action={
          canDo(list.def, 'create') ? (
            <ButtonLink to={list.routing.createHref}>
              <PlusIcon data-icon="inline-start" />
              {createLabel(presentation, single)}
            </ButtonLink>
          ) : null
        }
      />
    );
  }

  const pageIds = list.rows.map((row) => String(row.id));
  const picked = list.selection.ids.filter((id) => pageIds.includes(id)).length;
  const allPicked = pageIds.length > 0 && picked === pageIds.length;
  const span = columns.length + (named ? 1 : 0) + (presentation.status ? 1 : 0) + 2;
  const nameLabel =
    (presentation.title ? listColumns(list.def).find((f) => f.name === presentation.title)?.label : undefined) ??
    'Name';

  return (
    <div className="overflow-hidden rounded-lg border">
      <Table>
        <TableHeader className="bg-muted/40">
          <TableRow className="hover:bg-transparent">
            <TableHead className="w-10 pl-3">
              <Checkbox
                aria-label="Select every row on this page"
                checked={allPicked}
                indeterminate={picked > 0 && !allPicked}
                onCheckedChange={() =>
                  list.selection.set(
                    allPicked
                      ? list.selection.ids.filter((id) => !pageIds.includes(id))
                      : [...new Set([...list.selection.ids, ...pageIds])],
                  )
                }
                className="data-indeterminate:border-primary data-indeterminate:bg-primary data-indeterminate:[&_svg]:hidden"
              />
            </TableHead>
            {named ? (
              <TableHead aria-sort={presentation.title ? ariaSort(list, presentation.title) : undefined}>
                {presentation.title ? <SortHeader field={presentation.title} label={nameLabel} list={list} /> : nameLabel}
              </TableHead>
            ) : null}
            {presentation.status ? <TableHead>{presentation.status.label}</TableHead> : null}
            {columns.map((field, index) => (
              <TableHead
                key={field.name}
                className={responsive(named ? index + 1 : index)}
                aria-sort={ariaSort(list, field.name)}
              >
                {presentation.unsortable?.includes(field.name) ? (
                  field.label
                ) : (
                  <SortHeader field={field.name} label={field.label} list={list} />
                )}
              </TableHead>
            ))}
            <TableHead className="w-12 pr-3">
              <span className="sr-only">Actions</span>
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {list.query.isLoading ? (
            Array.from({ length: 5 }, (_, index) => (
              <TableRow key={index} className="hover:bg-transparent">
                <TableCell colSpan={span} className="pl-3">
                  <Skeleton className="h-5 w-full" />
                </TableCell>
              </TableRow>
            ))
          ) : list.rows.length === 0 ? (
            <TableRow className="hover:bg-transparent">
              <TableCell colSpan={span} className="h-48 text-center whitespace-normal">
                <div className="mx-auto flex max-w-xs flex-col items-center gap-2">
                  <SearchIcon className="size-6 text-muted-foreground" />
                  <span className="font-medium">Nothing matches</span>
                  <span className="text-sm text-muted-foreground">Try another search or filter, or reset them.</span>
                </div>
              </TableCell>
            </TableRow>
          ) : (
            list.rows.map((row) => (
              <ListRow
                key={String(row.id)}
                resource={resource}
                list={list}
                row={row}
                columns={columns}
                presentation={presentation}
                named={named}
              />
            ))
          )}
        </TableBody>
      </Table>
    </div>
  );
}

function ListRow({
  resource,
  list,
  row,
  columns,
  presentation,
  named,
}: {
  resource: string;
  list: ListController;
  row: RowRecord;
  columns: FieldMeta[];
  presentation: Presentation;
  named: boolean;
}): ReactElement {
  const app = useApp();
  const navigate = useNavigate();
  const visibility = useVisibilityCtx();
  const href = list.routing.rowHref(row);
  const record = row as Record<string, unknown>;
  const id = String(row.id);
  const { title, subtitle } = recordTitles(record, list.def, presentation);
  const titleField = presentation.title ? listColumns(list.def).find((f) => f.name === presentation.title) : undefined;
  const isSelected = list.selection.ids.includes(id);
  const state = presentation.status?.of(record);
  const actions = itemActions(list.def, record, 'row', visibility);
  const editHref = canDo(list.def, 'edit') ? hrefFor(app.registry, resource, { action: 'edit', id }) : undefined;
  const nameContent =
    titleField?.kind === 'relation' && record[titleField.name] != null && record[titleField.name] !== '' ? (
      <FieldValue field={titleField} value={record[titleField.name]} link={false} />
    ) : (
      title
    );

  return (
    <TableRow
      data-state={isSelected ? 'selected' : undefined}
      aria-selected={isSelected}
      className={href ? 'cursor-pointer' : undefined}
      onClick={(event) => {
        // A click on the row opens the record. One on a control inside it is
        // that control's; one that ends a text selection was somebody copying
        // a value; one with a modifier asks for a new tab, which only the
        // name's real link can give.
        if (!href) return;
        if ((event.target as HTMLElement).closest('a,button,input,label,[role="menu"],[role="checkbox"],[data-no-row-nav]')) return;
        if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey || event.button !== 0) return;
        if (window.getSelection()?.toString()) return;
        navigate(href);
      }}
    >
      <TableCell className="pl-3">
        <Checkbox
          aria-label={`Select ${title}`}
          checked={isSelected}
          onCheckedChange={() =>
            list.selection.set(isSelected ? list.selection.ids.filter((x) => x !== id) : [...list.selection.ids, id])
          }
        />
      </TableCell>
      {named ? (
        // Bounded on a phone, so a long address truncates instead of pushing
        // the row menu off the screen.
        <TableCell className="max-w-44 sm:max-w-none">
          <div className="flex items-center gap-3">
            {presentation.avatar ? <RecordAvatar name={title} /> : null}
            <div className="flex min-w-0 flex-col">
              {href ? (
                <Link to={href} className="truncate font-medium hover:underline hover:underline-offset-4">
                  {nameContent}
                </Link>
              ) : (
                <span className="truncate font-medium">{nameContent}</span>
              )}
              {subtitle ? <span className="truncate text-xs text-muted-foreground">{subtitle}</span> : null}
            </div>
          </div>
        </TableCell>
      ) : null}
      {state ? (
        <TableCell>
          <StatusBadge {...state} />
        </TableCell>
      ) : presentation.status ? (
        <TableCell />
      ) : null}
      {columns.map((field, index) => (
        <TableCell
          key={field.name}
          className={cn(
            !named && index === 0 ? 'font-medium' : 'text-muted-foreground',
            responsive(named ? index + 1 : index),
          )}
        >
          {!named && index === 0 && href ? (
            <Link to={href} className="hover:underline hover:underline-offset-4">
              <FieldValue field={field} value={record[field.name]} link={false} />
            </Link>
          ) : (
            <FieldValue field={field} value={record[field.name]} link={false} />
          )}
        </TableCell>
      ))}
      <TableCell className="pr-3 text-right">
        <DropdownMenu>
          <DropdownMenuTrigger
            render={<Button variant="ghost" size="icon-sm" aria-label={`Actions for ${title}`} />}
          >
            <EllipsisIcon />
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" className="w-48">
            {href ? <DropdownMenuItem render={<Link to={href} />}>Open</DropdownMenuItem> : null}
            {editHref ? <DropdownMenuItem render={<Link to={editHref} />}>Edit</DropdownMenuItem> : null}
            {actions.length ? <DropdownMenuSeparator /> : null}
            {actions.map((action) => (
              <ActionMenuItem key={action.name} resource={resource} action={action} record={record} />
            ))}
          </DropdownMenuContent>
        </DropdownMenu>
      </TableCell>
    </TableRow>
  );
}

/* -------------------------------------------------------------------- pager */

function Pager({ list }: { list: ListController }): ReactElement {
  const { page, pageSize, pageSizeOptions, total, setPage, setPageSize } = list.pagination;
  const pageCount = total === undefined ? undefined : Math.max(1, Math.ceil(total / pageSize));
  const hasNext = pageCount === undefined ? list.rows.length >= pageSize : page < pageCount;
  const sizes = pageSizeOptions.length ? pageSizeOptions : [10, 25, 50];
  const shown = total ?? list.rows.length;
  return (
    <div className="flex flex-wrap items-center justify-between gap-3">
      <p className="text-sm text-muted-foreground tabular-nums">
        {list.selection.ids.length
          ? `${list.selection.ids.length} of ${shown} row(s) selected`
          : total === undefined
            ? `${list.rows.length} shown`
            : `${total} in all`}
      </p>
      <div className="flex w-full items-center justify-between gap-4 sm:w-auto sm:justify-start sm:gap-6">
        <div className="flex items-center gap-2">
          <span className="text-sm font-medium" aria-hidden="true">
            <span className="sm:hidden">Rows</span>
            <span className="hidden sm:inline">Rows per page</span>
          </span>
          <Select
            value={String(pageSize)}
            onValueChange={(value) => setPageSize(Number(value))}
            items={sizes.map((size) => ({ value: String(size), label: String(size) }))}
          >
            <SelectTrigger size="sm" className="w-18" aria-label="Rows per page">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {sizes.map((size) => (
                <SelectItem key={size} value={String(size)}>
                  {size}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        <span className="text-sm font-medium tabular-nums">
          {pageCount === undefined ? `Page ${page}` : `Page ${page} of ${pageCount}`}
        </span>
        <div className="flex gap-1.5">
          <Button variant="outline" size="icon-sm" aria-label="Previous page" disabled={page <= 1} onClick={() => setPage(page - 1)}>
            <ChevronLeftIcon />
          </Button>
          <Button variant="outline" size="icon-sm" aria-label="Next page" disabled={!hasNext} onClick={() => setPage(page + 1)}>
            <ChevronRightIcon />
          </Button>
        </div>
      </div>
    </div>
  );
}
