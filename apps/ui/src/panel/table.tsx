import type { KeyboardEvent, MouseEvent, ReactElement, ReactNode } from 'react';
import { SearchXIcon } from 'lucide-react';
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import {
  Table,
  TableBody,
  TableCell,
  TableFooter,
  TableHead,
  TableHeader,
  TableRow,
} from '@/components/ui/table';
import { cn } from '@/lib/utils';

/**
 * The two tables of this panel, and nothing else draws one:
 *
 * - {@link DataTable} — a list of records, calls, questions or requests: the
 *   table block (table-1). A bordered `rounded-lg` frame, a `bg-muted/40`
 *   header, `pl-3`/`pr-3` at the edges, columns that appear at their own
 *   breakpoint, and below `md` a list (`ul divide-y`) whose rows keep the
 *   columns a person needs as a line of facts. Loading keeps the header and
 *   draws skeleton rows; nothing matching is a row with a `SearchXIcon`.
 * - {@link BreakdownTable} — figures broken down by something, with a total:
 *   workspace-2's card table, the total in a `TableFooter`.
 */

export type Breakpoint = 'sm' | 'md' | 'lg';

const SHOWN_FROM: Record<Breakpoint, string> = {
  sm: 'hidden sm:table-cell',
  md: 'hidden md:table-cell',
  lg: 'hidden lg:table-cell',
};

/** Where a column goes in the phone list: the row's name, its right-hand badge, a fact in the meta line, or a line of its own. */
export type PhoneSlot = 'title' | 'trailing' | 'meta' | 'line';

export interface Column<T> {
  key: string;
  header: ReactNode;
  cell: (row: T) => ReactNode;
  /** Shown in the table from this breakpoint up; always shown when omitted. */
  from?: Breakpoint;
  align?: 'start' | 'end';
  /** Extra classes for the column's cells (`whitespace-normal`, a width). */
  className?: string;
  /** What this column is in the phone list; left out of it when omitted. */
  phone?: PhoneSlot;
  /** `aria-sort` on the header, for a sortable column. */
  sort?: 'ascending' | 'descending' | 'none';
}

export interface TableEmpty {
  title: string;
  description?: ReactNode;
  /** A way out: "Clear filters", "Show everything kept". */
  action?: ReactNode;
}

/** A click that lands on something interactive inside the row belongs to it, not to the row. */
function fromInside(event: MouseEvent | KeyboardEvent): boolean {
  const target = event.target as HTMLElement | null;
  const row = event.currentTarget as HTMLElement;
  // React carries an event out of a portal to the component that opened it:
  // a click in a row menu's popup, or in a dialog it opened, reaches the row
  // without ever being inside it. It is that menu's, never the row's.
  if (target && !row.contains(target)) return true;
  const control = target?.closest('a, button, input, select, textarea, label, [role="menuitem"], [role="checkbox"]');
  return Boolean(control && control !== row && row.contains(control));
}

function rowHandlers<T>(row: T, onRowClick: ((row: T) => void) | undefined) {
  if (!onRowClick) return {};
  return {
    tabIndex: 0,
    className: 'cursor-pointer focus-visible:bg-muted/50 focus-visible:outline-none',
    onClick: (event: MouseEvent) => {
      if (!fromInside(event)) onRowClick(row);
    },
    onKeyDown: (event: KeyboardEvent) => {
      if ((event.key === 'Enter' || event.key === ' ') && !fromInside(event)) {
        event.preventDefault();
        onRowClick(row);
      }
    },
  };
}

function EmptyBody({ empty }: { empty: TableEmpty }): ReactElement {
  return (
    <div className="mx-auto flex max-w-xs flex-col items-center gap-2">
      <SearchXIcon className="size-6 text-muted-foreground" aria-hidden="true" />
      <span className="font-medium">{empty.title}</span>
      {empty.description ? <span className="text-sm text-muted-foreground">{empty.description}</span> : null}
      {empty.action ? <div className="mt-2">{empty.action}</div> : null}
    </div>
  );
}

/**
 * A list as the table block (table-1) draws it; see the module comment.
 *
 * `rows` is `undefined` while loading (or pass `loading`). An empty `rows`
 * draws `empty` inside the frame — the "nothing matches" case; a list with
 * nothing in it at all is an `EmptyState` instead of a table.
 */
export function DataTable<T>({
  columns,
  rows,
  rowKey,
  loading = false,
  skeletonRows = 5,
  empty,
  onRowClick,
  selectedKey,
  isRowSelected,
  phoneRow,
  label,
  testId,
}: {
  columns: Column<T>[];
  rows: T[] | undefined;
  rowKey: (row: T) => string;
  loading?: boolean;
  skeletonRows?: number;
  empty?: TableEmpty;
  /** Opens the row (its inspector, its record). Clicks on a button or link inside the row are theirs. */
  onRowClick?: (row: T) => void;
  /** The row whose detail is open. */
  selectedKey?: string | null;
  /** Rows picked for a bulk action (table-1's checkboxes): drawn selected, like the open one. */
  isRowSelected?: (row: T) => boolean;
  /** The phone list's row, when the column slots do not say it. */
  phoneRow?: (row: T) => ReactNode;
  /** The table's accessible name. */
  label?: string;
  testId?: string;
}): ReactElement {
  const waiting = loading || rows === undefined;
  const list = rows ?? [];
  const edge = (index: number) => cn(index === 0 && 'pl-3', index === columns.length - 1 && 'pr-3');
  const cellClass = (column: Column<T>, index: number) =>
    cn(column.from && SHOWN_FROM[column.from], column.align === 'end' && 'text-right', edge(index), column.className);
  // A column's classes are for its cells (`align-top` beside a tall cell, a
  // muted date); its header keeps the width and the breakpoint but always
  // sits in the middle of the header row, in the header's own colour, so
  // one column's cell styling never lifts or greys its header.
  const headClass = (column: Column<T>, index: number) =>
    cn(cellClass(column, index), 'align-middle font-medium text-foreground');
  const title = columns.find((column) => column.phone === 'title') ?? columns[0];
  const trailing = columns.filter((column) => column.phone === 'trailing');
  const meta = columns.filter((column) => column.phone === 'meta');
  const lines = columns.filter((column) => column.phone === 'line');

  return (
    <div className="flex flex-col" data-testid={testId} aria-busy={waiting || undefined}>
      {/* Scrolls sideways, never clips: a table wider than its column (an
          inspector beside it) is read by scrolling, not cut at the frame. */}
      <div className="hidden overflow-x-auto rounded-lg border md:block" data-testid={testId ? `${testId}-frame` : undefined}>
        <Table aria-label={label}>
          <TableHeader className="bg-muted/40">
            <TableRow className="hover:bg-transparent">
              {columns.map((column, index) => (
                <TableHead key={column.key} aria-sort={column.sort} className={headClass(column, index)}>
                  {column.header}
                </TableHead>
              ))}
            </TableRow>
          </TableHeader>
          <TableBody>
            {waiting
              ? Array.from({ length: skeletonRows }, (_, row) => (
                  <TableRow key={row} className="hover:bg-transparent">
                    {columns.map((column, index) => (
                      <TableCell key={column.key} className={cellClass(column, index)}>
                        <Skeleton className={cn('h-4', index === 0 ? 'w-32' : 'w-16', column.align === 'end' && 'ml-auto')} />
                      </TableCell>
                    ))}
                  </TableRow>
                ))
              : null}
            {!waiting && list.length === 0 && empty ? (
              <TableRow className="hover:bg-transparent">
                <TableCell colSpan={columns.length} className="h-48 text-center whitespace-normal">
                  <EmptyBody empty={empty} />
                </TableCell>
              </TableRow>
            ) : null}
            {!waiting
              ? list.map((row) => {
                  const key = rowKey(row);
                  const handlers = rowHandlers(row, onRowClick);
                  const selected = (selectedKey !== undefined && selectedKey === key) || Boolean(isRowSelected?.(row));
                  return (
                    <TableRow
                      key={key}
                      {...handlers}
                      data-state={selected ? 'selected' : undefined}
                      // `aria-selected` means nothing on a plain table's row (it
                      // is a grid's); the open row is the current one of the set.
                      aria-current={onRowClick && selected ? 'true' : undefined}
                    >
                      {columns.map((column, index) => (
                        <TableCell key={column.key} className={cellClass(column, index)}>
                          {column.cell(row)}
                        </TableCell>
                      ))}
                    </TableRow>
                  );
                })
              : null}
          </TableBody>
        </Table>
      </div>

      <ul className="divide-y rounded-lg border md:hidden" aria-label={label}>
        {waiting
          ? Array.from({ length: Math.min(skeletonRows, 3) }, (_, row) => (
              <li key={row} className="flex flex-col gap-2 p-3">
                <Skeleton className="h-4 w-40" />
                <Skeleton className="h-3 w-56" />
              </li>
            ))
          : null}
        {!waiting && list.length === 0 && empty ? (
          <li className="px-3 py-10 text-center">
            <EmptyBody empty={empty} />
          </li>
        ) : null}
        {!waiting
          ? list.map((row) => {
              const key = rowKey(row);
              const handlers = rowHandlers(row, onRowClick);
              const selected = (selectedKey !== undefined && selectedKey === key) || Boolean(isRowSelected?.(row));
              return (
                <li
                  key={key}
                  {...handlers}
                  className={cn('flex flex-col gap-2 p-3', handlers.className, selected && 'bg-muted')}
                  data-state={selected ? 'selected' : undefined}
                >
                  {phoneRow ? (
                    phoneRow(row)
                  ) : (
                    <>
                      <div className="flex items-start justify-between gap-3">
                        <div className="min-w-0 font-medium">{title?.cell(row)}</div>
                        {trailing.length ? (
                          <div className="flex shrink-0 items-center gap-2">
                            {trailing.map((column) => (
                              <span key={column.key}>{column.cell(row)}</span>
                            ))}
                          </div>
                        ) : null}
                      </div>
                      {lines.map((column) => (
                        <div key={column.key} className="min-w-0 text-sm">
                          {column.cell(row)}
                        </div>
                      ))}
                      {meta.length ? (
                        <div className="flex min-w-0 flex-wrap items-center gap-x-1.5 gap-y-1 text-xs text-muted-foreground">
                          {meta.map((column, index) => (
                            <span key={column.key} className="flex min-w-0 items-center gap-1.5">
                              {index > 0 ? <span aria-hidden="true">·</span> : null}
                              {column.cell(row)}
                            </span>
                          ))}
                        </div>
                      ) : null}
                    </>
                  )}
                </li>
              );
            })
          : null}
      </ul>
    </div>
  );
}

/* ------------------------------------------------------------ breakdowns */

export interface BreakdownColumn<T> {
  key: string;
  header: ReactNode;
  cell: (row: T) => ReactNode;
  /** The column's figure in the total row; empty when omitted. */
  total?: ReactNode;
  /** A figure: right-aligned, `tabular-nums`. */
  numeric?: boolean;
  from?: Breakpoint;
  className?: string;
}

/**
 * Figures broken down by something — by tool, by person, by day — with a
 * total row: workspace-2's card table. The card's head is a `heading-sm`
 * title, a muted line and an optional action; the table runs to the card's
 * edges with muted headings and `pl-4`/`pr-4`; the total is a `TableFooter`.
 */
export function BreakdownTable<T>({
  title,
  description,
  action,
  columns,
  rows,
  rowKey,
  totalLabel = 'Total',
  showTotal = true,
  loading = false,
  skeletonRows = 4,
  empty,
  footer,
  testId,
}: {
  title: ReactNode;
  description?: ReactNode;
  action?: ReactNode;
  columns: BreakdownColumn<T>[];
  rows: T[] | undefined;
  rowKey: (row: T) => string;
  /** Written in the first column of the total row. */
  totalLabel?: string;
  showTotal?: boolean;
  loading?: boolean;
  skeletonRows?: number;
  /** Said inside the card when there are no rows. */
  empty?: ReactNode;
  /** Under the table, inside the card: a pager, a note. */
  footer?: ReactNode;
  testId?: string;
}): ReactElement {
  const waiting = loading || rows === undefined;
  const list = rows ?? [];
  const cellClass = (column: BreakdownColumn<T>, index: number) =>
    cn(
      column.from && SHOWN_FROM[column.from],
      column.numeric && 'text-right tabular-nums',
      index === 0 && 'pl-4',
      index === columns.length - 1 && 'pr-4',
      column.className,
    );
  return (
    <Card data-testid={testId}>
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2 className="mb-0">{title}</h2>
        </CardTitle>
        {description ? <CardDescription className="text-pretty">{description}</CardDescription> : null}
        {action ? <CardAction>{action}</CardAction> : null}
      </CardHeader>
      <CardContent className="px-0">
        {!waiting && list.length === 0 && empty ? (
          <p className="px-4 py-10 text-center text-sm text-muted-foreground">{empty}</p>
        ) : (
          <Table>
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                {columns.map((column, index) => (
                  <TableHead key={column.key} className={cn('text-muted-foreground', cellClass(column, index))}>
                    {column.header}
                  </TableHead>
                ))}
              </TableRow>
            </TableHeader>
            <TableBody>
              {waiting
                ? Array.from({ length: skeletonRows }, (_, row) => (
                    <TableRow key={row} className="hover:bg-transparent">
                      {columns.map((column, index) => (
                        <TableCell key={column.key} className={cellClass(column, index)}>
                          <Skeleton className={cn('h-4', index === 0 ? 'w-28' : 'w-12', column.numeric && 'ml-auto')} />
                        </TableCell>
                      ))}
                    </TableRow>
                  ))
                : list.map((row) => (
                    <TableRow key={rowKey(row)}>
                      {columns.map((column, index) => (
                        <TableCell key={column.key} className={cellClass(column, index)}>
                          {column.cell(row)}
                        </TableCell>
                      ))}
                    </TableRow>
                  ))}
            </TableBody>
            {showTotal && !waiting && list.length > 0 ? (
              <TableFooter>
                <TableRow className="hover:bg-transparent">
                  {columns.map((column, index) => (
                    <TableCell key={column.key} className={cn(cellClass(column, index), index === 0 && 'font-medium')}>
                      {index === 0 ? totalLabel : column.total}
                    </TableCell>
                  ))}
                </TableRow>
              </TableFooter>
            ) : null}
          </Table>
        )}
        {footer ? <div className="border-t px-4 pt-4">{footer}</div> : null}
      </CardContent>
    </Card>
  );
}

/** A row's share of the whole: workspace-2's bar and percentage. `share` is 0–1. */
export function ShareBar({ share }: { share: number }): ReactElement {
  const percent = Math.max(0, Math.min(100, Math.round(share * 100)));
  return (
    <span className="flex items-center gap-2">
      <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted" aria-hidden="true">
        <span className="block h-full rounded-full bg-primary" style={{ width: `${percent}%` }} />
      </span>
      <span className="w-9 text-right text-xs text-muted-foreground tabular-nums">
        {percent}%
      </span>
    </span>
  );
}
