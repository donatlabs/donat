import { useState } from 'react';
import { CheckIcon, CircleAlertIcon, ShieldXIcon, type LucideIcon } from 'lucide-react';
import type { StatusTone } from '../stands/types';
import { useAgentTools, useToolCall } from './agent';
import { formatNumber, toDate } from './format';
import type { BarPoint, BarSeries } from './stacked-bars';

/**
 * How calls actually went, read from the journal: what the Servers and
 * Provisioning screens show beside a thing so a person sees whether it works
 * without anything being called to find out. Only a role the deployment's
 * `journal:` names is offered `call_totals` and `list_calls`; for every other
 * role nothing here asks the engine anything, and the screens draw nothing.
 */

/** One group of `call_totals`, as the engine counts it. */
export interface CallTotal {
  calls: number;
  ok: number;
  refused: number;
  error: number;
  average_ms: number | null;
  [key: string]: unknown;
}

/** One call of `list_calls`, as much of it as these screens read. */
export interface JournalledCall {
  id: string;
  started_at: string;
  operation: string | null;
  status: 'ok' | 'refused' | 'error';
  error_code: string | null;
}

/**
 * How a call ended: the one map its badge, its filter, its tile and its bars
 * are drawn from — on the Calls screen, the agent overview, a person's calls
 * and wherever else a call's outcome is said. Not a screen: agent screens do
 * not import one another (`src/design-system.test.ts`).
 */
export const CALL_STATUS: Record<JournalledCall['status'], { label: string; tone: StatusTone; icon: LucideIcon }> = {
  ok: { label: 'Answered', tone: 'positive', icon: CheckIcon },
  // Turned down, not pending and not broken: a shield, in the muted tone.
  refused: { label: 'Refused', tone: 'neutral', icon: ShieldXIcon },
  error: { label: 'Failed', tone: 'negative', icon: CircleAlertIcon },
};

/**
 * The one colour each outcome is drawn in, on every chart that draws calls:
 * answered in the first chart colour (the system's own), refused in a
 * colour of its own, failed in the destructive one. Never assigned by a
 * series' position, so a chart with one outcome missing draws the others
 * as every other chart does.
 */
export const OUTCOME_COLORS: Record<JournalledCall['status'], string> = {
  ok: 'var(--chart-1)',
  refused: 'var(--chart-4)',
  error: 'var(--destructive)',
};

/** Each outcome's bars in a daily chart, in the outcome's order and its fixed colour. */
export const OUTCOME_SERIES: BarSeries[] = (['ok', 'refused', 'error'] as const).map((status) => ({
  key: status,
  label: CALL_STATUS[status].label,
  color: OUTCOME_COLORS[status],
}));

/**
 * The calls per UTC day by outcome, for a chart: one point a day of the
 * window (a day with none is an empty bar), from `call_totals` by day and
 * status. With no days (everything kept), the days the engine counted.
 */
export function outcomesPerDay(totals: readonly CallTotal[], days: readonly string[]): BarPoint[] {
  const empty = (day: string): BarPoint => ({ label: utcDay(day), ok: 0, refused: 0, error: 0 });
  const points = new Map<string, BarPoint>(days.map((day) => [day, empty(day)]));
  for (const group of totals) {
    const day = String(group.day ?? '');
    if (!day) continue;
    const point = points.get(day) ?? empty(day);
    const status = String(group.status ?? '');
    if (Object.hasOwn(CALL_STATUS, status)) point[status] = Number(point[status] ?? 0) + group.calls;
    points.set(day, point);
  }
  return [...points.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([, point]) => point);
}

/** The days a "recent" count looks back. */
export const WEEK_DAYS = 7;
export const MONTH_DAYS = 30;

/**
 * The start of a window of `days` ending now, pinned when the screen opens:
 * a call's arguments that changed on every render would be a new question
 * every time, and the header's Refresh asks the same window again.
 */
export function useWindowStart(days: number): string {
  const [from] = useState(() => new Date(Date.now() - days * 86_400_000).toISOString());
  return from;
}

/**
 * Calls per tool (the journal's `operation`) on one surface since `from`, or
 * `null` while it is read, when it failed, or when the role is not offered
 * `call_totals` (`enabled` false: nothing is asked).
 */
export function useTotalsByTool(
  enabled: boolean,
  { surface, from }: { surface: 'mcp' | 'rest' | 'graphql'; from: string },
): ReadonlyMap<string, CallTotal> | null {
  const totals = useToolCall<{ totals: CallTotal[] }>(
    'call_totals',
    enabled ? { by: ['tool'], surface, from, limit: 1000 } : null,
  );
  if (totals.status !== 'ready') return null;
  const byTool = new Map<string, CallTotal>();
  for (const row of totals.data.totals ?? []) {
    if (typeof row.tool === 'string') byTool.set(row.tool, row);
  }
  return byTool;
}

/** The totals of several tools added up; average time weighted by calls. */
export function sumTotals(rows: readonly (CallTotal | undefined)[]): CallTotal {
  const present = rows.filter((row): row is CallTotal => row !== undefined);
  const sum = (key: 'calls' | 'ok' | 'refused' | 'error') => present.reduce((acc, row) => acc + (row[key] ?? 0), 0);
  const calls = sum('calls');
  const weighted = present.reduce((acc, row) => acc + (row.average_ms ?? 0) * row.calls, 0);
  return { calls, ok: sum('ok'), refused: sum('refused'), error: sum('error'), average_ms: calls ? weighted / calls : null };
}

/** A duration or an average time as a person reads one: "240 ms", "1.25 s". */
export function averageTime(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return '–';
  if (ms < 1000) return `${formatNumber(Math.round(ms))} ms`;
  const places = ms < 10_000 ? 2 : 1;
  return `${formatNumber(ms / 1000, { minimumFractionDigits: places, maximumFractionDigits: places })} s`;
}

/** A part of the calls as a share of them, for a tile's note: "5% of calls". */
export function shareOfCalls(part: number, whole: number): string {
  return whole ? `${Math.round((part / whole) * 100)}% of calls` : '–';
}

/**
 * A day the engine counted in UTC, as that UTC day: printing it in the
 * reader's zone would move a western reader's "Nov 30" to "Nov 29".
 */
export function utcDay(value: unknown): string {
  const at = toDate(value);
  if (!at) return String(value ?? '');
  const sameYear = at.getUTCFullYear() === new Date().getUTCFullYear();
  return new Intl.DateTimeFormat(undefined, {
    timeZone: 'UTC',
    month: 'short',
    day: 'numeric',
    ...(sameYear ? {} : { year: 'numeric' }),
  }).format(at);
}

/**
 * What the role may read of the journal about other people: `calls` — every
 * call, not only its own (`describe_journal` answers `your_rows: shared`), so
 * the Calls screen narrowed to somebody else shows theirs; `totals` — and it
 * may count them. Both false while that is being asked, and for a role given
 * no journal at all. A link to "this person's calls" is drawn only where
 * `calls` is true: for a role reading its own calls only, it would land on an
 * empty list that says the person made none.
 */
export function useSharedJournal(enabled: boolean): { calls: boolean; totals: boolean } {
  const tools = useAgentTools();
  const offered = enabled && tools.status === 'ready' ? tools.tools : null;
  const asks = Boolean(offered?.has('describe_journal') && offered.has('list_calls'));
  const journal = useToolCall<{ your_rows?: string }>('describe_journal', asks ? {} : null);
  const shared = asks && journal.status === 'ready' && journal.data.your_rows === 'shared';
  return { calls: shared, totals: shared && Boolean(offered?.has('call_totals')) };
}

/** What a gateway failure's journal code means, for the person reading it. */
const OUTCOME_WORDS: Record<string, string> = {
  unavailable: 'The server could not be reached',
  'upstream-not-connected': 'Your account was not connected',
  'upstream-refused': 'The server refused',
  'upstream-interrupted': 'No answer came',
};

/** A failure's journal code in words; an unknown code is shown as it is. */
export function outcomeWords(code: string | null | undefined): string {
  if (!code) return 'Failed without a code';
  return OUTCOME_WORDS[code] ?? code;
}
