import { useCallback, useEffect, useMemo, useState, type ReactElement, type ReactNode } from 'react';
import { ChevronLeftIcon, ChevronRightIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';

/**
 * Paging, the one way: the table block's (table-1) pager — a count on the
 * left, then (optionally) rows per page, and two outline icon buttons — and
 * the cursor bookkeeping the engine's paged tools need.
 */

/**
 * The pager under a list. `onPrevious`/`onNext` are `null` where there is no
 * page to go to, which disables the button.
 */
export function Pager({
  label,
  onPrevious,
  onNext,
  pageSize,
  testId,
}: {
  /** "25 calls on page 2": what is shown, in words. */
  label: ReactNode;
  onPrevious: (() => void) | null;
  onNext: (() => void) | null;
  /** Rows per page, for a list that lets the person choose. */
  pageSize?: { value: number; options: number[]; onChange: (size: number) => void };
  testId?: string;
}): ReactElement {
  return (
    <div className="flex flex-wrap items-center justify-between gap-3" data-testid={testId}>
      <p className="text-sm text-muted-foreground tabular-nums">{label}</p>
      <div className="flex items-center gap-4 sm:gap-6">
        {pageSize ? (
          <div className="flex items-center gap-2">
            <span className="text-sm font-medium" aria-hidden="true">
              <span className="sm:hidden">Rows</span>
              <span className="hidden sm:inline">Rows per page</span>
            </span>
            <Select
              value={String(pageSize.value)}
              onValueChange={(value) => value && pageSize.onChange(Number(value))}
              items={pageSize.options.map((size) => ({ value: String(size), label: String(size) }))}
            >
              <SelectTrigger size="sm" className="w-18" aria-label="Rows per page">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {pageSize.options.map((size) => (
                  <SelectItem key={size} value={String(size)}>
                    {size}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        ) : null}
        <div className="flex gap-1.5">
          <Button
            variant="outline"
            size="icon-sm"
            aria-label="Previous page"
            disabled={!onPrevious}
            onClick={() => onPrevious?.()}
          >
            <ChevronLeftIcon />
          </Button>
          <Button variant="outline" size="icon-sm" aria-label="Next page" disabled={!onNext} onClick={() => onNext?.()}>
            <ChevronRightIcon />
          </Button>
        </div>
      </div>
    </div>
  );
}

/** Where a cursor-paged list is: the cursor to ask with, and how to move. */
export interface CursorPages {
  /** The cursor this page is asked with; `undefined` on the first page. */
  after: string | undefined;
  /** 1 on the first page. */
  page: number;
  hasPrevious: boolean;
  previous: () => void;
  /** Go to the page the answer's `next` cursor names. */
  next: (cursor: string) => void;
  /** Back to the first page. */
  reset: () => void;
}

/**
 * The cursors of the pages before this one, for a tool that pages with
 * `after`/`next`. Changing `resetKey` (the filters, the window, the grouping)
 * goes back to the first page: a cursor belongs to the question it came from.
 */
export function useCursorPages(resetKey: string = ''): CursorPages {
  const [state, setState] = useState<{ key: string; cursors: string[] }>({ key: resetKey, cursors: [] });
  // A new question starts at its first page, in the same render: asking the
  // new question with the old cursor even once would be a wrong request.
  const cursors = state.key === resetKey ? state.cursors : [];
  if (state.key !== resetKey) setState({ key: resetKey, cursors: [] });

  const previous = useCallback(
    () => setState((current) => ({ ...current, cursors: current.cursors.slice(0, -1) })),
    [],
  );
  const next = useCallback(
    (cursor: string) => setState((current) => ({ ...current, cursors: [...current.cursors, cursor] })),
    [],
  );
  const reset = useCallback(() => setState((current) => ({ ...current, cursors: [] })), []);
  return useMemo(
    () => ({
      after: cursors[cursors.length - 1],
      page: cursors.length + 1,
      hasPrevious: cursors.length > 0,
      previous,
      next,
      reset,
    }),
    [cursors, previous, next, reset],
  );
}

/**
 * A page past the first that came back empty with nothing after it — the
 * last page, emptied by a decision or by time — is a dead end: step back to
 * the page before rather than say "try the next page" beside a Next that
 * cannot be pressed. `answer` is the page's answer once it has one.
 */
export function useStepBackWhenEmpty(
  pages: CursorPages,
  answer: { rows: number; next: string | null | undefined } | undefined,
): void {
  const deadEnd = answer !== undefined && answer.rows === 0 && !answer.next && pages.hasPrevious;
  const { previous } = pages;
  useEffect(() => {
    if (deadEnd) previous();
  }, [deadEnd, previous]);
}

/** The `Pager` callbacks for a cursor-paged list, given the answer's `next` cursor. */
export function cursorPager(
  pages: CursorPages,
  next: string | null | undefined,
): { onPrevious: (() => void) | null; onNext: (() => void) | null } {
  return {
    onPrevious: pages.hasPrevious ? pages.previous : null,
    onNext: next ? () => pages.next(next) : null,
  };
}
