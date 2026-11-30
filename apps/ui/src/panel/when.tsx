import type { ReactElement } from 'react';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { formatFullWhen, formatWhen, toDate, type WhenStyle } from './format';

/**
 * A moment on screen: a `<time dateTime>` in one of the four styles of
 * `formatWhen`, with the whole timestamp and its time zone in a tooltip — the
 * way the table block (table-1) prints a date in a cell, short, and leaves
 * the rest to a hover.
 *
 * Nothing (`null`, `''`) is drawn as a muted dash; text that is not a moment
 * is drawn as it came.
 */
export function When({
  value,
  style = 'datetime',
  className,
  testId,
}: {
  value: unknown;
  style?: WhenStyle;
  className?: string;
  testId?: string;
}): ReactElement {
  const at = toDate(value);
  if (!at) {
    const text = value === null || value === undefined || value === '' ? '—' : String(value);
    return (
      <span className={cn(text === '—' && 'text-muted-foreground', className)} data-testid={testId}>
        {text}
      </span>
    );
  }
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <time dateTime={at.toISOString()} className={cn('tabular-nums', className)} data-testid={testId} />
        }
      >
        {formatWhen(at, style)}
      </TooltipTrigger>
      <TooltipContent>{formatFullWhen(at)}</TooltipContent>
    </Tooltip>
  );
}
