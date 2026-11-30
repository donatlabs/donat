import { useState, type ReactElement } from 'react';
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import { ChevronRightIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { type ChartConfig, ChartContainer, ChartTooltip, ChartTooltipContent } from '@/components/ui/chart';
import { Skeleton } from '@/components/ui/skeleton';
import { OperationName, StatTiles, ToolName, useAgentTools, useToolCall, type StatTile } from './agent';
import { STATUS, formatDuration, overall, utcDay } from './agent-journal';
import { formatNumber } from './format';
import { ButtonLink } from './link';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';
import { BreakdownTable, DataTable, ShareBar, type BreakdownColumn, type Column } from './table';
import { RangeSelect, useTimeWindow, windowEnd, windowStart } from './time-window';
import { When } from './when';

/**
 * A person's calls, on their record page: the dashboard workspace block
 * (workspace-2) — the period select, a row of stat tiles, calls per day as a
 * bar chart, a breakdown card of their top tools, and their newest calls in
 * the table block (table-1), each way out leading to the Calls screen
 * filtered to them (`/agent/calls?subject=<id>`).
 *
 * Everything is the engine's `call_totals` and `list_calls`, filtered by
 * `subject`. It is drawn only for a role the deployment lets read every call
 * (`describe_journal` answers `your_rows: shared`): a role reading its own
 * calls only would see its own calls under somebody else's name.
 */

interface Call {
  id: string;
  started_at: string;
  duration_ms: number;
  surface: string;
  operation: string | null;
  status: 'ok' | 'refused' | 'error';
  error_code: string | null;
}

interface Total {
  calls: number;
  ok: number;
  refused: number;
  error: number;
  average_ms: number | null;
  [key: string]: unknown;
}

/** Where the Calls screen opens filtered to one person, and to one of their tools. */
export function callsHref(subject: string, tool?: string): string {
  const params = new URLSearchParams({ subject });
  if (tool) params.set('tool', tool);
  return `/agent/calls?${params.toString()}`;
}

/**
 * What the role may read of the journal about other people: `calls` — every
 * call, not only its own, so the Calls screen filtered to a person shows
 * theirs; `totals` — and it may count them. Both false while that is being
 * asked, and for a role given no journal at all.
 */
export function useSharedJournal(enabled: boolean): { calls: boolean; totals: boolean } {
  const tools = useAgentTools();
  const offered = enabled && tools.status === 'ready' ? tools.tools : null;
  const asks = Boolean(offered?.has('describe_journal') && offered.has('list_calls'));
  const journal = useToolCall<{ your_rows?: string }>('describe_journal', asks ? {} : null);
  const shared = asks && journal.status === 'ready' && journal.data.your_rows === 'shared';
  return { calls: shared, totals: shared && Boolean(offered?.has('call_totals')) };
}

/** The UTC days from `from` to `to`, oldest first, as the engine names a `day` group. */
export function utcDays(from: string, to: string): string[] {
  const days: string[] = [];
  const start = new Date(from);
  const day = new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate()));
  const end = new Date(to).getTime();
  while (day.getTime() < end && days.length < 400) {
    days.push(day.toISOString().split('T')[0]!);
    day.setUTCDate(day.getUTCDate() + 1);
  }
  return days;
}

/**
 * Calls per UTC day for the chart: every day of the window, a day with none
 * at zero, so a quiet day is a gap and not a day left out. With no start
 * (everything kept), the days the engine counted, oldest first.
 */
export function perDay(totals: Total[], from: string | undefined, to: string): { day: string; label: string; calls: number }[] {
  const counted = new Map(totals.map((row) => [String(row.day), row.calls]));
  const days = from ? utcDays(from, to) : [...counted.keys()].sort();
  return days.map((day) => ({ day, label: utcDay(`${day}T00:00:00Z`), calls: counted.get(day) ?? 0 }));
}

const CHART: ChartConfig = { calls: { label: 'Calls', color: 'var(--chart-1)' } };

function share(part: number, whole: number): string {
  return whole ? `${Math.round((part / whole) * 100)}% of calls` : '–';
}

/** The tab: a person's calls over the chosen window. */
export function SubjectCalls({ subject }: { subject: string }): ReactElement {
  const time = useTimeWindow({ defaultRange: '7d' });
  const scope = { subject, ...time.args };
  const status = useToolCall<{ totals: Total[] }>('call_totals', { by: ['status'], ...scope });
  const days = useToolCall<{ totals: Total[] }>('call_totals', { by: ['day'], ...scope });
  const tools = useToolCall<{ totals: Total[] }>('call_totals', { by: ['tool'], limit: 10, ...scope });
  const newest = useToolCall<{ calls: Call[] }>('list_calls', { limit: 5, ...scope });
  const all = status.status === 'ready' ? overall(status.data.totals) : null;
  const failed = [status, days, tools, newest].find((call) => call.status === 'failed');

  const tiles: StatTile[] = [
    { key: 'calls', label: 'Calls', value: all ? formatNumber(all.calls) : null, note: time.label.toLowerCase() },
    { key: 'refused', label: 'Refused', value: all ? formatNumber(all.refused) : null, note: all ? share(all.refused, all.calls) : undefined },
    {
      key: 'error',
      label: 'Failed',
      value: all ? formatNumber(all.error) : null,
      note: all ? share(all.error, all.calls) : undefined,
      alert: Boolean(all && all.error > 0),
    },
    { key: 'average', label: 'Average time', value: all ? formatDuration(all.average_ms) : null, note: 'per call' },
  ];

  const toolColumns: BreakdownColumn<Total>[] = [
    {
      key: 'tool',
      header: 'Tool',
      className: 'font-medium',
      cell: (row) =>
        row.tool ? (
          <ButtonLink
            variant="ghost"
            size="sm"
            className="-ml-2 max-w-full justify-start"
            to={callsHref(subject, String(row.tool))}
            aria-label={`Calls of ${String(row.tool)}`}
          >
            <span className="min-w-0 truncate font-mono">{String(row.tool)}</span>
          </ButtonLink>
        ) : (
          <span className="text-muted-foreground">none</span>
        ),
    },
    { key: 'calls', header: 'Calls', numeric: true, cell: (row) => formatNumber(row.calls), total: all ? formatNumber(all.calls) : undefined },
    {
      key: 'refused',
      header: 'Refused',
      numeric: true,
      from: 'sm',
      cell: (row) => formatNumber(row.refused),
      total: all ? formatNumber(all.refused) : undefined,
    },
    {
      key: 'share',
      header: 'Share of calls',
      className: 'w-32 sm:w-44',
      cell: (row) => <ShareBar share={all && all.calls ? row.calls / all.calls : 0} />,
    },
  ];

  const callColumns: Column<Call>[] = [
    { key: 'when', header: 'When', cell: (call) => <When value={call.started_at} />, className: 'w-36 text-muted-foreground', phone: 'meta' },
    {
      key: 'call',
      header: 'Call',
      phone: 'title',
      cell: (call) => (
        <span className="flex min-w-0 items-center gap-1.5">
          {call.surface === 'mcp' ? <ToolName name={call.operation ?? 'unknown'} /> : <OperationName name={call.operation ?? '–'} />}
          <Badge variant="secondary" className="font-normal uppercase">
            {call.surface}
          </Badge>
        </span>
      ),
    },
    {
      key: 'outcome',
      header: 'Outcome',
      phone: 'trailing',
      className: 'w-32',
      cell: (call) => {
        const entry = STATUS[call.status] ?? STATUS.error;
        return <StatusBadge label={entry.label} tone={entry.tone} icon={entry.icon} />;
      },
    },
    {
      key: 'took',
      header: 'Took',
      align: 'end',
      from: 'sm',
      className: 'w-24 tabular-nums',
      cell: (call) => formatDuration(call.duration_ms),
    },
  ];

  const chart = days.status === 'ready' ? perDay(days.data.totals, time.from, time.to) : null;

  return (
    <div className="flex flex-col gap-4" data-testid="subject-calls">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <p className="text-sm text-pretty text-muted-foreground">
          Every call this person made, through GraphQL, the REST endpoints or an agent’s tools. Days are UTC days.
        </p>
        <div className="flex shrink-0 gap-2">
          <RangeSelect value={time.range} onChange={time.setRange} testId="subject-calls-range" />
          <ButtonLink variant="outline" to={callsHref(subject)} data-testid="subject-calls-all">
            View all
            <ChevronRightIcon data-icon="inline-end" />
          </ButtonLink>
        </div>
      </div>
      {failed && failed.status === 'failed' ? (
        <ErrorState
          title="Their calls could not be read"
          description={failed.message}
          action={
            <RetryButton
              onRetry={() => {
                for (const call of [status, days, tools, newest]) call.reload();
              }}
            />
          }
        />
      ) : (
        <>
          <StatTiles tiles={tiles} label="Their calls in this window" testId="subject-calls-tiles" />
          <Card>
            <CardHeader>
              <CardTitle className="mb-0 heading-sm">
                <h2 className="mb-0">Calls per day</h2>
              </CardTitle>
              <CardDescription>{time.label}, by UTC day.</CardDescription>
            </CardHeader>
            <CardContent>
              {chart === null ? (
                <Skeleton className="h-56 w-full" />
              ) : chart.length === 0 || chart.every((day) => day.calls === 0) ? (
                <p className="py-10 text-center text-sm text-muted-foreground" data-testid="subject-calls-chart-empty">
                  No calls in this window.
                </p>
              ) : (
                <ChartContainer
                  config={CHART}
                  className="aspect-auto h-56 w-full"
                  initialDimension={{ width: 560, height: 224 }}
                  data-testid="subject-calls-chart"
                >
                  <BarChart data={chart} margin={{ top: 4, right: 0, bottom: 0, left: 0 }} barCategoryGap={2}>
                    <CartesianGrid vertical={false} />
                    <XAxis dataKey="label" tickLine={false} axisLine={false} tickMargin={8} minTickGap={16} />
                    <YAxis
                      tickLine={false}
                      axisLine={false}
                      width={40}
                      tickCount={4}
                      allowDecimals={false}
                      tickFormatter={(value: number) => formatNumber(value)}
                    />
                    <ChartTooltip cursor={{ fill: 'var(--muted)', opacity: 0.6 }} content={<ChartTooltipContent indicator="dot" />} />
                    <Bar dataKey="calls" fill="var(--color-calls)" radius={[4, 4, 0, 0]} isAnimationActive={false} />
                  </BarChart>
                </ChartContainer>
              )}
            </CardContent>
          </Card>
          <BreakdownTable
            testId="subject-calls-tools"
            title="Top tools"
            description="What they called most. A row opens those calls."
            columns={toolColumns}
            rows={tools.status === 'ready' ? tools.data.totals : undefined}
            rowKey={(row) => String(row.tool)}
            empty="No calls in this window."
          />
          <section className="flex flex-col gap-3" aria-labelledby="subject-calls-newest">
            <div className="flex items-center justify-between gap-2">
              <h2 id="subject-calls-newest" className="mb-0 heading-sm">
                Newest calls
              </h2>
              <ButtonLink variant="ghost" size="sm" to={callsHref(subject)}>
                View all
              </ButtonLink>
            </div>
            <DataTable
              testId="subject-calls-newest"
              label="Their newest calls"
              columns={callColumns}
              rows={newest.status === 'ready' ? newest.data.calls : undefined}
              rowKey={(call) => call.id}
              skeletonRows={3}
              empty={{ title: 'No calls in this window', description: 'Choose a longer window, or open every call they made.' }}
            />
          </section>
        </>
      )}
    </div>
  );
}

/**
 * The record page's tile for a person's calls in the last seven days — one
 * more of view-4's summary tiles. Pressing it opens the Calls tab.
 */
export function SubjectCallsTile({ subject, onOpen }: { subject: string; onOpen: () => void }): ReactElement {
  // A window of its own, pinned when the page opened: the tile says the same
  // seven days whatever the tab below is set to.
  const [to] = useState(() => windowEnd());
  const from = windowStart('7d', to)!;
  const status = useToolCall<{ totals: Total[] }>('call_totals', { by: ['status'], subject, from, to });
  const all = status.status === 'ready' ? overall(status.data.totals) : null;
  return (
    <button
      type="button"
      onClick={onOpen}
      className="rounded-xl text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
      data-testid="subject-calls-tile"
    >
      <Card size="sm" className="h-full gap-1 transition-colors hover:bg-muted/40">
        <CardHeader>
          <CardDescription>Calls, last 7 days</CardDescription>
        </CardHeader>
        <CardContent className="flex min-w-0 flex-col gap-0.5">
          <span className="truncate font-heading text-xl font-semibold tracking-tight tabular-nums">
            {status.status === 'failed' ? '–' : all ? formatNumber(all.calls) : <Skeleton className="h-7 w-12" />}
          </span>
          <span className="text-xs text-muted-foreground">
            {all && all.refused + all.error > 0
              ? `${formatNumber(all.refused)} refused, ${formatNumber(all.error)} failed`
              : 'Open their calls'}
          </span>
        </CardContent>
      </Card>
    </button>
  );
}
