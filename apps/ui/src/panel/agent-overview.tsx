import { useState, type FormEvent, type ReactElement, type ReactNode } from 'react';
import { useNavigate } from 'react-router';
import { Bar, BarChart, CartesianGrid, XAxis, YAxis } from 'recharts';
import {
  BookOpenIcon,
  BrainIcon,
  ClipboardCheckIcon,
  HourglassIcon,
  MessageCircleQuestionIcon,
  PlugIcon,
  ScrollTextIcon,
  SearchIcon,
} from 'lucide-react';
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { type ChartConfig, ChartContainer, ChartTooltip, ChartTooltipContent } from '@/components/ui/chart';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Skeleton } from '@/components/ui/skeleton';
import {
  AGENT_SCREENS,
  AGENT_SOURCE,
  AgentGate,
  StatTiles,
  ToolName,
  callsLink,
  offers,
  pendingLabel,
  rulesOf,
  tryLink,
  usePendingCount,
  useToolCall,
  type StatTile,
  type ToolCall,
  type WorkedExample,
} from './agent';
import { formatNumber, toDate } from './format';
import { ButtonLink, TextLink } from './link';
import { PageHeader, Page } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { BreakdownTable, ShareBar, type BreakdownColumn } from './table';
import { RANGES, ALL_KEPT, RangeSelect, useTimeWindow, type RangeOption } from './time-window';
import { When } from './when';

/**
 * The first agent screen: what the role's agents were asked, what they could
 * not answer, and what waits for the person — each card a way into the
 * screen it comes from.
 *
 * Laid out as the usage dashboard of the workspace blocks (workspace-2): a
 * header with the period select, a row of stat tiles, the daily chart card
 * stacked by outcome, then two columns of cards — the tools called most (the
 * block's card table, with share bars) and the latest questions nobody could
 * answer, then what the agent is given and has kept. What waits for the
 * person is workspace-1's attention bar under the header, said by
 * `AgentGate` as on every other agent screen. With nothing counted yet, the
 * chart's place says what to do first (empty-section-2).
 *
 * A card is drawn only for a tool the role is published, and nothing is
 * worked out that the engine did not count: the figures are its totals, the
 * chart its count per day. The screen asks for as little as its cards need —
 * one count per day serves both the calls figure and the chart, and the
 * waiting count is the sidebar badge's own question, asked once while both
 * wait for it.
 */

const TITLE = 'Overview';
const DESCRIPTION = 'What your agents were asked, what they could not answer, and what waits for you.';

/**
 * The windows the overview offers: those a count per day answers whole. The
 * engine counts at most a thousand groups a call, and everything kept may be
 * more days than one answer holds.
 */
const OVERVIEW_RANGES: readonly RangeOption[] = RANGES.filter((range) => range.value !== ALL_KEPT);

/** How many tools the most-used card lists. */
const TOP_TOOLS = 8;
/** How many unanswered questions the latest card lists. */
const LATEST = 5;
/** `list_my_calls` returns at most this many; the overview counts them. */
const MINE_LIMIT = 100;
/** The most groups one count is asked for: the engine's own ceiling. */
const MAX_GROUPS = 1000;

interface CallTotal {
  calls: number;
  ok: number;
  refused: number;
  error: number;
  [key: string]: unknown;
}

type Reason = 'no_knowledge' | 'no_data' | 'not_permitted' | 'unclear';

interface UnansweredTotal {
  reason: Reason;
  questions: number;
  day?: string;
}

interface Question {
  id: string;
  asked_at: string;
  question: string;
  reason: Reason;
}

/** The reasons as the Unanswered screen names them. */
const REASON_LABELS: Record<Reason, string> = {
  no_knowledge: 'No knowledge',
  no_data: 'No data',
  not_permitted: 'Not permitted',
  unclear: 'Unclear',
};

const reasonLabel = (reason: string): string => REASON_LABELS[reason as Reason] ?? reason;

export function OverviewScreen(): ReactElement {
  return (
    <AgentGate screen="overview" title={TITLE} description={DESCRIPTION} testId="agent-overview">
      {(tools) => <Overview tools={tools} />}
    </AgentGate>
  );
}

/** Every UTC day a window covers, oldest first, as the engine names a day (`YYYY-MM-DD`). */
export function daysOf(from: string | undefined, to: string): string[] {
  const end = toDate(to);
  const start = toDate(from);
  if (!end || !start) return [];
  const days: string[] = [];
  const cursor = new Date(Date.UTC(start.getUTCFullYear(), start.getUTCMonth(), start.getUTCDate()));
  // `to` is the start of the next minute: a window ending at midnight does not reach into that day.
  const last = new Date(end.getTime() - 1);
  while (cursor.getTime() <= last.getTime()) {
    days.push(cursor.toISOString().split('T')[0]!);
    cursor.setUTCDate(cursor.getUTCDate() + 1);
  }
  return days;
}

/** A UTC day as a short date in the reader's words, in UTC so a western reader's "Nov 30" stays Nov 30. */
function dayLabel(day: string): string {
  const at = toDate(`${day}T00:00:00Z`);
  if (!at) return day;
  return new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', month: 'short', day: 'numeric' }).format(at);
}

/**
 * The counts per day, one row a day of the window — a day the engine
 * counted nothing on is a day with nothing, not a missing bar.
 */
export function perDay<T>(
  rows: T[],
  days: string[],
  series: readonly string[],
  value: (row: T) => { day: string; key: string; count: number }[],
): Record<string, string | number>[] {
  const byDay = new Map(days.map((day) => [day, Object.fromEntries(series.map((key) => [key, 0])) as Record<string, number>]));
  for (const row of rows) {
    for (const { day, key, count } of value(row)) {
      const entry = byDay.get(day);
      if (entry && key in entry) entry[key] = (entry[key] ?? 0) + count;
    }
  }
  return days.map((day) => ({ day, label: dayLabel(day), ...byDay.get(day) }));
}

function Overview({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const has = (name: string) => tools.has(name);
  const time = useTimeWindow({ defaultRange: '7d', ranges: OVERVIEW_RANGES });
  const counted = has('call_totals');
  const unansweredCounted = has('unanswered_totals');
  const days = daysOf(time.from, time.to);

  // Calls: one count per day is the figure and the chart.
  const callsByDay = useToolCall<{ totals: CallTotal[] }>(
    'call_totals',
    counted ? { by: ['day'], limit: MAX_GROUPS, ...time.args } : null,
  );
  const topTools = useToolCall<{ totals: CallTotal[] }>(
    'call_totals',
    counted ? { by: ['tool'], limit: TOP_TOOLS, ...time.args } : null,
  );
  // Unanswered: per day as well where it is the chart (no call counts), by
  // reason otherwise — either way the one call the figure needs.
  const unanswered = useToolCall<{ totals: UnansweredTotal[] }>(
    'unanswered_totals',
    unansweredCounted
      ? counted
        ? { by: ['reason'], ...time.args }
        : { by: ['day', 'reason'], limit: MAX_GROUPS, ...time.args }
      : null,
  );
  const latest = useToolCall<{ questions: Question[] }>(
    'list_unanswered',
    has('list_unanswered') ? { limit: LATEST, ...time.args } : null,
  );
  const pending = usePendingCount(has('list_pending_calls'));
  const mine = useToolCall<{ calls: unknown[] }>(
    'list_my_calls',
    has('list_my_calls') ? { status: 'pending', limit: MINE_LIMIT } : null,
  );

  const timed = counted || unansweredCounted || has('list_unanswered');
  const callTotals = callsByDay.status === 'ready' ? callsByDay.data.totals : null;
  const calls = callTotals
    ? callTotals.reduce(
        (sum, row) => ({ calls: sum.calls + row.calls, refused: sum.refused + row.refused, error: sum.error + row.error }),
        { calls: 0, refused: 0, error: 0 },
      )
    : null;
  const reasons = unanswered.status === 'ready' ? unanswered.data.totals : null;
  const byReason = new Map<string, number>();
  for (const row of reasons ?? []) byReason.set(row.reason, (byReason.get(row.reason) ?? 0) + row.questions);
  const questions = reasons ? [...byReason.values()].reduce((sum, count) => sum + count, 0) : null;
  const biggest = [...byReason.entries()].sort((a, b) => b[1] - a[1])[0];

  const range = `range=${time.range}`;
  const tiles: StatTile[] = [
    ...(has('list_pending_calls')
      ? [
          {
            key: 'waiting',
            label: 'Waiting for you',
            value: pending ? (pendingLabel(pending) ?? '0') : null,
            note: pending && pending.count > 0 ? 'Calls to approve or reject' : 'Nothing to decide',
            icon: ClipboardCheckIcon,
            alert: Boolean(pending && pending.count > 0),
            to: '/agent/approvals',
          },
        ]
      : []),
    ...(has('list_my_calls')
      ? [
          {
            key: 'mine',
            label: 'Your requests',
            value:
              mine.status === 'ready'
                ? `${formatNumber(mine.data.calls.length)}${mine.data.calls.length >= MINE_LIMIT ? '+' : ''}`
                : mine.status === 'failed'
                  ? '–'
                  : null,
            note: 'Waiting for somebody else',
            icon: HourglassIcon,
            to: '/agent/approvals?view=mine',
          },
        ]
      : []),
    ...(counted
      ? [
          {
            key: 'calls',
            label: 'Calls',
            value: calls ? formatNumber(calls.calls) : callsByDay.status === 'failed' ? '–' : null,
            note: calls ? `${formatNumber(calls.refused)} refused · ${formatNumber(calls.error)} failed` : undefined,
            alert: Boolean(calls && calls.error > 0),
            icon: ScrollTextIcon,
            to: `/agent/calls?view=totals&${range}`,
          },
        ]
      : []),
    ...(unansweredCounted
      ? [
          {
            key: 'unanswered',
            label: 'Unanswered',
            value: questions !== null ? formatNumber(questions) : unanswered.status === 'failed' ? '–' : null,
            note: biggest ? `Most: ${reasonLabel(biggest[0])}` : questions === 0 ? 'Every question was answered' : undefined,
            icon: MessageCircleQuestionIcon,
            to: `/agent/unanswered?${range}`,
          },
        ]
      : []),
  ];

  const memoryOffered = offers(AGENT_SCREENS.find((screen) => screen.key === 'memory')!, tools);
  const knowledgeOffered = offers(AGENT_SCREENS.find((screen) => screen.key === 'knowledge')!, tools);
  const tries = knowledgeOffered && (has('recall_queries') || has('get_context'));
  const knows = has('get_instructions') || has('list_stored_queries') || has('list_skills') || has('recall_facts');

  return (
    <Page testId="agent-overview">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        actions={timed ? <RangeSelect value={time.range} onChange={time.setRange} ranges={OVERVIEW_RANGES} testId="overview-range" /> : undefined}
      />

      {tiles.length > 0 ? <StatTiles tiles={tiles} label="At a glance" testId="overview-tiles" tileTestId="overview-tile" /> : null}

      {counted ? (
        calls?.calls === 0 ? (
          <FirstRun knowledge={knowledgeOffered} />
        ) : (
          <CallsChart state={callsByDay} days={days} label={time.label} />
        )
      ) : unansweredCounted ? (
        <UnansweredChart state={unanswered} days={days} label={time.label} />
      ) : null}

      <div className="grid items-start gap-4 lg:grid-cols-2">
        {counted ? <TopTools state={topTools} total={calls?.calls ?? null} range={time.range} label={time.label} /> : null}
        {has('list_unanswered') ? <LatestUnanswered state={latest} range={time.range} /> : null}
        {knows ? <KnowledgeCard tools={tools} memory={memoryOffered} knowledge={knowledgeOffered} /> : null}
        {tries ? <TryCard /> : null}
      </div>
    </Page>
  );
}

/* ------------------------------------------------------------------ chart */

const CALL_SERIES = ['ok', 'refused', 'error'] as const;
const CALL_CONFIG = {
  ok: { label: 'Answered', color: 'var(--chart-1)' },
  refused: { label: 'Refused', color: 'var(--chart-4)' },
  error: { label: 'Failed', color: 'var(--destructive)' },
} satisfies ChartConfig;

const REASON_SERIES = ['no_knowledge', 'no_data', 'not_permitted', 'unclear'] as const;
const REASON_CONFIG = {
  no_knowledge: { label: REASON_LABELS.no_knowledge, color: 'var(--chart-1)' },
  no_data: { label: REASON_LABELS.no_data, color: 'var(--chart-4)' },
  not_permitted: { label: REASON_LABELS.not_permitted, color: 'var(--destructive)' },
  unclear: { label: REASON_LABELS.unclear, color: 'var(--chart-3)' },
} satisfies ChartConfig;

/** The chart card's frame: workspace-2's daily-usage card, its head a `heading-sm` title and a muted line. */
function ChartCard({
  title,
  description,
  action,
  children,
  testId,
}: {
  title: string;
  description: string;
  action?: ReactNode;
  children: ReactNode;
  testId: string;
}): ReactElement {
  return (
    <Card data-testid={testId}>
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2 className="mb-0">{title}</h2>
        </CardTitle>
        <CardDescription className="text-pretty">{description}</CardDescription>
        {action ? <CardAction>{action}</CardAction> : null}
      </CardHeader>
      <CardContent className="flex flex-col gap-4">{children}</CardContent>
    </Card>
  );
}

/** A day's bars stacked by series, the way the Numbers chart draws them. */
function StackedDays({
  data,
  config,
  series,
}: {
  data: Record<string, string | number>[];
  config: ChartConfig;
  series: readonly string[];
}): ReactElement {
  return (
    <>
      <ul className="flex flex-wrap gap-x-4 gap-y-1 text-sm" aria-label="Series">
        {series.map((key) => (
          <li key={key} className="flex items-center gap-2">
            <span
              aria-hidden="true"
              className="size-2.5 rounded-[3px] ring-1 ring-foreground/10"
              style={{ backgroundColor: config[key]?.color }}
            />
            {config[key]?.label}
            <span className="text-muted-foreground tabular-nums">
              {formatNumber(data.reduce((sum, row) => sum + Number(row[key] ?? 0), 0))}
            </span>
          </li>
        ))}
      </ul>
      <ChartContainer config={config} className="aspect-auto h-56 w-full" initialDimension={{ width: 560, height: 224 }}>
        <BarChart data={data} margin={{ top: 4, right: 0, bottom: 0, left: 0 }} barCategoryGap={2}>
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
          {series.map((key, index) => (
            <Bar
              key={key}
              dataKey={key}
              stackId="days"
              fill={`var(--color-${key})`}
              stroke="var(--card)"
              strokeWidth={1.5}
              radius={index === series.length - 1 ? [4, 4, 0, 0] : 0}
              isAnimationActive={false}
            />
          ))}
        </BarChart>
      </ChartContainer>
    </>
  );
}

function CallsChart({
  state,
  days,
  label,
}: {
  state: ToolCall<{ totals: CallTotal[] }>;
  days: string[];
  label: string;
}): ReactElement {
  return (
    <ChartCard
      title="Calls per day"
      description={`${label}, as the engine counted them: answered, refused and failed.`}
      action={<ButtonLink to="/agent/calls?view=totals" variant="ghost" size="sm">See totals</ButtonLink>}
      testId="overview-chart"
    >
      {state.status === 'failed' ? (
        <ErrorState title="The calls could not be counted" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <Skeleton className="h-64 w-full" />
      ) : (
        <StackedDays
          config={CALL_CONFIG}
          series={CALL_SERIES}
          data={perDay(state.data.totals, days, CALL_SERIES, (row) =>
            CALL_SERIES.map((key) => ({ day: String(row.day ?? ''), key, count: Number(row[key] ?? 0) })),
          )}
        />
      )}
    </ChartCard>
  );
}

function UnansweredChart({
  state,
  days,
  label,
}: {
  state: ToolCall<{ totals: UnansweredTotal[] }>;
  days: string[];
  label: string;
}): ReactElement {
  return (
    <ChartCard
      title="Unanswered per day"
      description={`${label}: the questions an assistant could not answer, by why.`}
      action={<ButtonLink to="/agent/unanswered" variant="ghost" size="sm">See them</ButtonLink>}
      testId="overview-chart"
    >
      {state.status === 'failed' ? (
        <ErrorState title="The questions could not be counted" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <Skeleton className="h-64 w-full" />
      ) : (
        <StackedDays
          config={REASON_CONFIG}
          series={REASON_SERIES}
          data={perDay(state.data.totals, days, REASON_SERIES, (row) => [
            { day: String(row.day ?? ''), key: row.reason, count: row.questions },
          ])}
        />
      )}
    </ChartCard>
  );
}

/** Nothing counted yet: empty-section-2's first steps, in the chart's place. */
function FirstRun({ knowledge }: { knowledge: boolean }): ReactElement {
  return (
    <EmptyState
      testId="overview-first-run"
      title="No agent has called this deployment in this window"
      description="Once an agent is connected and asked something, its calls are counted here."
      items={[
        {
          icon: PlugIcon,
          title: 'Connect an MCP client',
          description: 'Point any MCP client at this deployment’s /mcp and sign in as yourself.',
        },
        ...(knowledge
          ? [
              {
                icon: BookOpenIcon,
                title: 'See what agents are given',
                description: 'The rules, data and worked examples an agent of your role reads first.',
                to: '/agent/knowledge',
              },
            ]
          : []),
        {
          icon: ScrollTextIcon,
          title: 'Read the calls',
          description: 'Every call made into the deployment, who made it and how it ended.',
          to: '/agent/calls',
        },
      ]}
    />
  );
}

/* ------------------------------------------------------------- the cards */

function TopTools({
  state,
  total,
  range,
  label,
}: {
  state: ToolCall<{ totals: CallTotal[] }>;
  total: number | null;
  range: string;
  label: string;
}): ReactElement {
  if (state.status === 'failed') {
    return (
      <ErrorState title="The tools could not be counted" description={state.message} action={<RetryButton onRetry={state.reload} />} />
    );
  }
  const columns: BreakdownColumn<CallTotal>[] = [
    {
      key: 'tool',
      header: 'Tool',
      cell: (row) => (
        <TextLink
          to={callsLink({ tool: String(row.tool ?? ''), range })}
          className="inline-flex max-w-full no-underline hover:underline"
          aria-label={`Calls of ${String(row.tool ?? '')}`}
        >
          <ToolName name={String(row.tool ?? '')} />
        </TextLink>
      ),
      className: 'max-w-0 w-1/2',
    },
    { key: 'calls', header: 'Calls', numeric: true, cell: (row) => formatNumber(row.calls) },
    {
      key: 'share',
      header: 'Share',
      className: 'w-28 sm:w-36',
      cell: (row) => <ShareBar share={total ? row.calls / total : 0} />,
    },
  ];
  return (
    <BreakdownTable
      testId="overview-tools"
      title="Most used tools"
      description={`The ${TOP_TOOLS} called most, ${label.toLowerCase()}.`}
      columns={columns}
      rows={state.status === 'ready' ? state.data.totals : undefined}
      rowKey={(row) => String(row.tool)}
      showTotal={false}
      empty="No calls in this window."
    />
  );
}

function LatestUnanswered({ state, range }: { state: ToolCall<{ questions: Question[] }>; range: string }): ReactElement {
  return (
    <Card data-testid="overview-unanswered">
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2 className="mb-0">Latest unanswered</h2>
        </CardTitle>
        <CardDescription className="text-pretty">The newest questions an assistant could not answer.</CardDescription>
        <CardAction>
          <ButtonLink to={`/agent/unanswered?range=${range}`} variant="ghost" size="sm">
            See all
          </ButtonLink>
        </CardAction>
      </CardHeader>
      <CardContent className="px-0">
        {state.status === 'failed' ? (
          <div className="px-4">
            <ErrorState title="The questions could not be loaded" description={state.message} action={<RetryButton onRetry={state.reload} />} />
          </div>
        ) : state.status !== 'ready' ? (
          <div className="flex flex-col gap-3 px-4" aria-busy="true">
            <Skeleton className="h-4 w-3/4" />
            <Skeleton className="h-4 w-2/3" />
            <Skeleton className="h-4 w-1/2" />
          </div>
        ) : state.data.questions.length === 0 ? (
          <p className="px-4 py-10 text-center text-sm text-muted-foreground">Every question in this window was answered.</p>
        ) : (
          <ul className="divide-y border-t" data-testid="overview-unanswered-list">
            {state.data.questions.map((question) => (
              <li key={question.id}>
                <TextLink
                  to={`/agent/unanswered?${new URLSearchParams({ range, question: question.id }).toString()}`}
                  className="flex flex-col gap-1 px-4 py-3 font-normal no-underline hover:bg-muted/50"
                >
                  <span className="line-clamp-2 text-sm text-pretty">{question.question}</span>
                  <span className="flex flex-wrap items-center gap-x-1.5 text-xs text-muted-foreground">
                    {reasonLabel(question.reason)}
                    <span aria-hidden="true">·</span>
                    <When value={question.asked_at} style="relative" />
                  </span>
                </TextLink>
              </li>
            ))}
          </ul>
        )}
      </CardContent>
    </Card>
  );
}

/** One figure of the knowledge card: a label, a count, and the tab it opens. */
interface Figure {
  key: string;
  label: string;
  value: number | null | undefined;
  to?: string;
}

/**
 * What the agent is given and what it kept, as workspace-1's strip of counts
 * (`divide-x`), each figure a link to its tab.
 */
function KnowledgeCard({
  tools,
  memory,
  knowledge,
}: {
  tools: ReadonlySet<string>;
  memory: boolean;
  knowledge: boolean;
}): ReactElement {
  const instructions = useToolCall<{ instructions: string }>('get_instructions', tools.has('get_instructions') ? {} : null);
  const examples = useToolCall<{ queries: WorkedExample[] }>('list_stored_queries', tools.has('list_stored_queries') ? {} : null);
  const skills = useToolCall<{ skills: unknown[] }>('list_skills', tools.has('list_skills') ? {} : null);
  const facts = useToolCall<{ facts: unknown[] }>('recall_facts', tools.has('recall_facts') ? { limit: 100 } : null);
  const count = <T,>(state: ToolCall<T>, of: (data: T) => number): number | null | undefined =>
    state.status === 'idle' ? undefined : state.status === 'ready' ? of(state.data) : null;
  const queries = examples.status === 'ready' ? examples.data.queries : [];
  const stores = tools.has('store_query');
  const figures: Figure[] = [
    {
      key: 'rules',
      label: 'Rules',
      value: count(instructions, (data) => rulesOf(data.instructions).length),
      to: knowledge ? '/agent/knowledge?view=rules' : undefined,
    },
    {
      key: 'examples',
      label: 'Examples',
      value: count(examples, () => queries.filter((query) => query.source !== AGENT_SOURCE).length),
      to: knowledge ? '/agent/knowledge' : undefined,
    },
    {
      key: 'skills',
      label: 'Skills',
      value: count(skills, (data) => data.skills.length),
      to: knowledge ? '/agent/knowledge?view=skills' : undefined,
    },
    ...(stores
      ? [
          {
            key: 'stored',
            label: 'Stored',
            value: count(examples, () => queries.filter((query) => query.source === AGENT_SOURCE).length),
            to: memory ? '/agent/memory' : undefined,
          },
        ]
      : []),
    {
      key: 'facts',
      label: 'Facts',
      value: count(facts, (data) => data.facts.length),
      to: memory ? '/agent/memory?view=facts' : undefined,
    },
  ].filter((figure) => figure.value !== undefined);

  return (
    <Card data-testid="overview-knowledge">
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2 className="mb-0">Knowledge and memory</h2>
        </CardTitle>
        <CardDescription className="text-pretty">What an agent of your role is given, and what yours has kept for you.</CardDescription>
      </CardHeader>
      <CardContent>
        <dl className="grid grid-cols-3 gap-y-4 sm:flex sm:flex-wrap sm:divide-x">
          {figures.map((figure) => (
            <div key={figure.key} className="flex min-w-0 flex-col gap-0.5 sm:px-5 sm:first:pl-0 sm:last:pr-0">
              <dt className="text-xs text-muted-foreground">{figure.label}</dt>
              <dd className="text-lg font-semibold tracking-tight tabular-nums" data-testid={`overview-figure-${figure.key}`}>
                {figure.value === null ? (
                  <Skeleton className="mt-1 h-5 w-8" />
                ) : figure.to ? (
                  <TextLink
                    to={figure.to}
                    className="no-underline hover:underline"
                    aria-label={`${formatNumber(figure.value)} ${figure.label.toLowerCase()}`}
                  >
                    {formatNumber(figure.value)}
                  </TextLink>
                ) : (
                  formatNumber(figure.value)
                )}
              </dd>
            </div>
          ))}
        </dl>
      </CardContent>
    </Card>
  );
}

/**
 * "Try a question": the knowledge screen's try view, a sentence away — an
 * input group (agent-3's composer, one line) that opens it with the question.
 */
function TryCard(): ReactElement {
  const navigate = useNavigate();
  const [question, setQuestion] = useState('');
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const asked = question.trim();
    if (asked) navigate(tryLink(asked));
  };
  return (
    <Card data-testid="overview-try">
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2 className="mb-0">Try a question</h2>
        </CardTitle>
        <CardDescription className="text-pretty">
          Ask it the way a person would, and see which examples and data an agent of your role is given for it.
        </CardDescription>
      </CardHeader>
      <CardContent>
        <form onSubmit={submit}>
          <InputGroup>
            <InputGroupAddon>
              <SearchIcon />
            </InputGroupAddon>
            <InputGroupInput
              value={question}
              onChange={(event) => setQuestion(event.target.value)}
              placeholder="Which pets have we sold this week?"
              aria-label="A question to try"
              maxLength={512}
            />
            <InputGroupAddon align="inline-end">
              <InputGroupButton type="submit" variant="default" size="sm" disabled={!question.trim()}>
                <BrainIcon data-icon="inline-start" />
                Try
              </InputGroupButton>
            </InputGroupAddon>
          </InputGroup>
        </form>
      </CardContent>
    </Card>
  );
}
