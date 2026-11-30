import { useCallback, useMemo, useState, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import { CalendarIcon } from 'lucide-react';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { formatWhen } from './format';
import { useRefreshable } from './refresh';

/**
 * The time a list or a count covers, the one way: workspace-2's period
 * select (a calendar icon, one preset list) and a window whose end is pinned.
 *
 * The end is pinned to the minute after the range was chosen (or the screen
 * opened; see `windowEnd`), so paging with a cursor, or counting two totals,
 * asks about the same window rather than one that has moved on by a minute.
 * The header's Refresh moves the end past now. The range is kept in the URL (`?range=7d`),
 * so a link to a screen shows the same window.
 */

export const ALL_KEPT = 'all';

/**
 * The range of a window a link names exactly (`?from=<iso>&to=<iso>`): "this
 * person's calls around then", from another screen. Not a preset; choosing
 * one drops it.
 */
export const EXACT = 'exact';

export interface RangeOption {
  value: string;
  label: string;
  /** How far back from the end; `null` for everything kept. */
  hours: number | null;
}

export const RANGES: readonly RangeOption[] = [
  { value: '24h', label: 'Last 24 hours', hours: 24 },
  { value: '7d', label: 'Last 7 days', hours: 24 * 7 },
  { value: '30d', label: 'Last 30 days', hours: 24 * 30 },
  { value: '90d', label: 'Last 90 days', hours: 24 * 90 },
  { value: ALL_KEPT, label: 'Everything kept', hours: null },
];

/**
 * The end of a window opened `now`: the start of the next minute, as an ISO
 * string.
 *
 * Rounded up, not down and not the exact instant. The engine counts a call
 * when `started_at < to`, so an end rounded down hid everything made in the
 * minute the screen opened, and Refresh asked the same end again. An end
 * after now holds every call made before the screen opened (and Refresh,
 * within the minute, asks a window that already holds what came since).
 * A whole minute rather than the instant keeps the same window the same
 * arguments: two counts read together, a cached answer and the pager's reset
 * key all agree within the minute. "Next minute" is strict: at 12:00:00.000
 * the end is 12:01, so a call stamped later in that millisecond still counts.
 */
export function windowEnd(now: Date = new Date()): string {
  const minute = 60_000;
  return new Date(Math.floor(now.getTime() / minute) * minute + minute).toISOString();
}

/** The start of a window of `range` ending at `to`; `undefined` for everything kept or a range not offered. */
export function windowStart(range: string, to: string, ranges: readonly RangeOption[] = RANGES): string | undefined {
  const hours = ranges.find((option) => option.value === range)?.hours;
  if (hours === null || hours === undefined) return undefined;
  return new Date(new Date(to).getTime() - hours * 3_600_000).toISOString();
}

export interface TimeWindow {
  range: string;
  setRange: (range: string) => void;
  /** `undefined` for everything kept. */
  from: string | undefined;
  to: string;
  /** `{ from?, to }`, to spread into a tool's arguments. */
  args: { from?: string; to: string };
  label: string;
  /** The window a link named exactly, when the screen honours one (`exact`) and the URL names one. */
  exact?: { from: string; to: string };
}

/** An instant a link names, as the ISO string the engine takes; `undefined` for anything else. */
function instant(value: string | null): string | undefined {
  if (!value) return undefined;
  const at = new Date(value);
  return Number.isNaN(at.getTime()) ? undefined : at.toISOString();
}

/** The window `?from=&to=` names, when both are instants and the first is before the second. */
export function exactWindow(search: URLSearchParams): { from: string; to: string } | undefined {
  const from = instant(search.get('from'));
  const to = instant(search.get('to'));
  return from && to && from < to ? { from, to } : undefined;
}

/**
 * The window a screen asks about. `param` names it in the URL; a value there
 * that is not one of `ranges` falls back to `defaultRange`.
 *
 * With `exact`, a window a link names whole (`?from=&to=`, two instants) is
 * asked as it is, and `range` is {@link EXACT}; choosing a range drops it.
 */
export function useTimeWindow({
  defaultRange = '7d',
  param = 'range',
  ranges = RANGES,
  exact: honourExact = false,
}: {
  defaultRange?: string;
  param?: string;
  ranges?: readonly RangeOption[];
  exact?: boolean;
} = {}): TimeWindow {
  const [search, setSearch] = useSearchParams();
  const asked = search.get(param);
  const exact = honourExact ? exactWindow(search) : undefined;
  const exactFrom = exact?.from;
  const exactTo = exact?.to;
  const range = exact ? EXACT : asked && ranges.some((option) => option.value === asked) ? asked : defaultRange;
  const [to, setTo] = useState(() => windowEnd());

  const setRange = useCallback(
    (next: string) => {
      setTo(windowEnd());
      setSearch(
        (current) => {
          const updated = new URLSearchParams(current);
          if (next === defaultRange) updated.delete(param);
          else updated.set(param, next);
          if (honourExact) {
            updated.delete('from');
            updated.delete('to');
          }
          return updated;
        },
        { replace: true },
      );
    },
    [defaultRange, param, setSearch, honourExact],
  );

  // The header's Refresh asks about the window up to now.
  useRefreshable(
    useCallback(() => setTo(windowEnd()), []),
    false,
  );

  return useMemo(() => {
    if (exactFrom && exactTo) {
      return {
        range,
        setRange,
        from: exactFrom,
        to: exactTo,
        args: { from: exactFrom, to: exactTo },
        label: `${formatWhen(exactFrom)} – ${formatWhen(exactTo)}`,
        exact: { from: exactFrom, to: exactTo },
      };
    }
    const from = windowStart(range, to, ranges);
    return {
      range,
      setRange,
      from,
      to,
      args: from ? { from, to } : { to },
      label: ranges.find((option) => option.value === range)?.label ?? range,
    };
  }, [range, setRange, to, ranges, exactFrom, exactTo]);
}

/** workspace-2's period select: a calendar icon and the preset ranges. */
export function RangeSelect({
  value,
  onChange,
  ranges = RANGES,
  testId,
}: {
  value: string;
  onChange: (range: string) => void;
  ranges?: readonly RangeOption[];
  testId?: string;
}): ReactElement {
  return (
    <Select
      value={value}
      onValueChange={(next) => next && onChange(String(next))}
      items={ranges.map(({ value: option, label }) => ({ value: option, label }))}
    >
      <SelectTrigger aria-label="Time" className="w-full sm:w-48" data-testid={testId}>
        <CalendarIcon className="text-muted-foreground" />
        <SelectValue className="flex-1" />
      </SelectTrigger>
      <SelectContent>
        {ranges.map((option) => (
          <SelectItem key={option.value} value={option.value}>
            {option.label}
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}
