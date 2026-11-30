import { useState, type ReactElement } from 'react';
import { Link } from 'react-router';
import {
  BookOpenIcon,
  BookXIcon,
  CircleHelpIcon,
  DatabaseIcon,
  MessageCircleQuestionIcon,
  ScrollTextIcon,
  ShieldXIcon,
  type LucideIcon,
} from 'lucide-react';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import type { StatusTone } from '../stands/types';
import { AGENT_SCREENS, AgentGate, ScopeBadge, StatTiles, ToolName, useSessionTenanted, useToolCall, type StatTile } from './agent';
import { FilterChips, filteredHref, useUrlFilters } from './filters';
import { formatNumber, formatRelative, toDate } from './format';
import { IdValue } from './ids';
import { FactList, Inspector, InspectorLayout, useInspectorItem, useLargeScreen } from './inspector';
import { ButtonLink } from './link';
import { Page, PageHeader, Section } from './page';
import { Pager, cursorPager, useCursorPages, useStepBackWhenEmpty } from './pager';
import { PersonCell } from './person';
import { StatusBadge } from './presentation';
import { EmptyState, ErrorState, RetryButton } from './states';
import { StackedBars, utcDays, type BarPoint, type BarSeries } from './stacked-bars';
import { BreakdownTable, DataTable, ShareBar, type BreakdownColumn, type Column } from './table';
import { ALL_KEPT, RangeSelect, useTimeWindow, type TimeWindow } from './time-window';
import { When } from './when';

/**
 * The questions people asked their AI assistant that it could not answer, as
 * the assistants reported them — so that whoever owns the process can add the
 * rule, the data or the permission that was missing.
 *
 * It is built the way the Calls screen is:
 *
 * - the section-header block's badge (section-header-3) beside the title: the
 *   readers read every question of their tenant, said in Calls' words —
 *   "in your tenant" only where the session says the deployment has tenants;
 * - a row of stat tiles, one per reason, as the dashboard workspace block
 *   (workspace-2) draws its tiles — each the engine's count from
 *   `unanswered_totals`, never the panel's sum of a page — and each a button
 *   that filters the list by its reason (`?reason=`), as workspace-1's
 *   attention banner shows the sources that need it;
 * - then, in workspace-2's order, the questions per day stacked by reason,
 *   and who is left without answers — per person or per role — as its
 *   breakdown card table (read-only: the engine's list cannot be narrowed to
 *   a person or a role yet);
 * - the table-header block (table-header-2) — a title and its description on
 *   the left, the filters by reason and by time on the right — over the table
 *   block (table-1): when, the question, why, who and what the assistant
 *   tried, with a pager that follows the engine's cursor. A row opens the
 *   agent workflow block's inspector (agent-8) with the whole question and
 *   where to look next: the person's calls around then (Calls, narrowed by a
 *   link) and the question tried in Knowledge; the open question is in the
 *   URL (`?question=<id>`);
 * - the empty-section block (empty-section-2) when nothing was reported.
 *
 * Everything comes from the engine's `list_unanswered` and
 * `unanswered_totals`, published to the roles `context.unanswered.readers`
 * names in `mcp.yaml`; whose questions a reader reads — every question of its
 * tenant — is the engine's answer, never the panel's choice. The question is a
 * person's own words and is shown as text, nothing more.
 */

const TITLE = 'Unanswered';
const DESCRIPTION =
  'Questions people asked their AI assistant that it could not answer from what this deployment gives it. Add the missing knowledge, data or permission, and the next person gets an answer.';
const PAGE = 25;
const ALL = '__all__';

export type Reason = 'no_knowledge' | 'no_data' | 'not_permitted' | 'unclear';

interface Question {
  id: string;
  asked_at: string;
  question: string;
  reason: Reason;
  tried: string[];
  role: string;
  subject: string;
}

interface ReasonTotal {
  reason: Reason;
  questions: number;
}

/**
 * Each reason as a person reads it, with what the owner can do about it: the
 * one map the tiles, the filter, the row badges and the inspector are drawn
 * from. A reason is a fact, not a state: an outline badge with its own icon,
 * and only a missing permission in the destructive tone.
 */
export const REASONS: Record<Reason, { label: string; note: string; tone: StatusTone; icon: LucideIcon }> = {
  no_knowledge: { label: 'No knowledge', note: 'add a rule or a worked example', tone: 'info', icon: BookXIcon },
  no_data: { label: 'No data', note: 'publish a tool or a number', tone: 'info', icon: DatabaseIcon },
  not_permitted: { label: 'Not permitted', note: 'review the role’s permissions', tone: 'negative', icon: ShieldXIcon },
  unclear: { label: 'Unclear', note: 'the question could not be understood', tone: 'info', icon: CircleHelpIcon },
};

const REASON_ORDER: Reason[] = ['no_knowledge', 'no_data', 'not_permitted', 'unclear'];

/** Each reason's bars in the daily chart: the system's chart colours, a missing permission in the destructive one. */
const REASON_SERIES: BarSeries[] = REASON_ORDER.map((reason, index) => ({
  key: reason,
  label: REASONS[reason].label,
  color: reason === 'not_permitted' ? 'var(--destructive)' : `var(--chart-${index + 1})`,
}));

const REASON_FILTER = [{ value: ALL, label: 'Any reason' }, ...REASON_ORDER.map((reason) => ({ value: reason, label: REASONS[reason].label }))];

function ReasonBadge({ reason }: { reason: Reason }): ReactElement {
  const entry = REASONS[reason];
  if (!entry) return <StatusBadge label={String(reason)} tone="info" />;
  return <StatusBadge label={entry.label} tone={entry.tone} icon={entry.icon} />;
}

/** The engine's count for every reason, zero where it reported none. */
export function countsByReason(totals: ReasonTotal[]): Record<Reason, number> {
  const counts: Record<Reason, number> = { no_knowledge: 0, no_data: 0, not_permitted: 0, unclear: 0 };
  for (const total of totals) {
    if (total.reason in counts) counts[total.reason] += total.questions;
  }
  return counts;
}

function Tried({ tools }: { tools: string[] }): ReactElement | null {
  if (!tools.length) return null;
  return (
    <span className="flex flex-wrap items-center gap-1.5" data-testid="unanswered-tried">
      <span className="text-xs text-muted-foreground">Tried</span>
      {tools.map((tool, index) => (
        // A tool tried twice is listed twice: the key is its place, not its name.
        <ToolName key={index} name={tool} />
      ))}
    </span>
  );
}

const COLUMNS: Column<Question>[] = [
  {
    key: 'when',
    header: 'When',
    cell: (question) => <When value={question.asked_at} />,
    className: 'w-36 align-top text-muted-foreground',
    phone: 'meta',
  },
  {
    key: 'question',
    header: 'Question',
    // What was tried stays under the question at every width, a phone's too.
    cell: (question) => (
      <span className="flex min-w-0 flex-col gap-1.5">
        <span className="line-clamp-3 text-sm font-normal text-pretty">{question.question}</span>
        <Tried tools={question.tried} />
      </span>
    ),
    className: 'whitespace-normal',
    phone: 'title',
  },
  {
    key: 'why',
    header: 'Why',
    cell: (question) => <ReasonBadge reason={question.reason} />,
    className: 'w-40 align-top',
    phone: 'trailing',
  },
  {
    key: 'who',
    header: 'Who',
    cell: (question) => <PersonCell subject={question.subject} role={question.role} />,
    className: 'w-48 align-top whitespace-normal',
    phone: 'meta',
  },
];

/**
 * The columns, all of them or — while a question is open in the inspector
 * beside the list, on a large screen — the ones that still fit: When, the
 * question cut at two lines, and why. Who asked and what was tried are in
 * the inspector.
 */
function questionColumns(besideInspector: boolean): Column<Question>[] {
  if (!besideInspector) return COLUMNS;
  return COLUMNS.filter((column) => column.key !== 'who').map((column) =>
    column.key === 'question'
      ? {
          ...column,
          cell: (question: Question) => (
            <span className="line-clamp-2 text-sm font-normal text-pretty" data-testid="question-text">
              {question.question}
            </span>
          ),
        }
      : column,
  );
}

/** The questions per UTC day by reason, one point a day of the window, from `unanswered_totals` by day and reason. */
export function reasonsPerDay(totals: { day?: string; reason?: string; questions: number }[], days: string[]): BarPoint[] {
  const empty = (day: string): BarPoint => ({ label: utcDayLabel(day), no_knowledge: 0, no_data: 0, not_permitted: 0, unclear: 0 });
  const points = new Map<string, BarPoint>(days.map((day) => [day, empty(day)]));
  for (const total of totals) {
    if (!total.day || !total.reason || !Object.hasOwn(REASONS, total.reason)) continue;
    const point = points.get(total.day) ?? empty(total.day);
    point[total.reason] = Number(point[total.reason] ?? 0) + total.questions;
    points.set(total.day, point);
  }
  return [...points.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([, point]) => point);
}

/** A day the engine counted in UTC, said as that UTC day. */
function utcDayLabel(day: string): string {
  const at = new Date(`${day}T00:00:00Z`);
  if (Number.isNaN(at.getTime())) return day;
  return new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', month: 'short', day: 'numeric' }).format(at);
}

const CALLS_PATH = AGENT_SCREENS.find((screen) => screen.key === 'journal')!.path;
const KNOWLEDGE_PATH = AGENT_SCREENS.find((screen) => screen.key === 'knowledge')!.path;

/**
 * The window of a person's calls around a question: ten minutes before it
 * was asked to a minute after, so the calls the assistant made for it — the
 * refused ones behind a "not permitted" — are in it.
 */
export function aroundThen(askedAt: string): { from: string; to: string } | null {
  const at = toDate(askedAt);
  if (!at) return null;
  return { from: new Date(at.getTime() - 10 * 60_000).toISOString(), to: new Date(at.getTime() + 60_000).toISOString() };
}

/** Where a reader may go from a question: what the role is given decides it. */
interface Onward {
  /** `list_calls`: the person's calls around then, and each tried tool's. */
  calls: boolean;
  /** `recall_queries` or `get_context`: the question tried in Knowledge. */
  knowledge: boolean;
}

export function UnansweredScreen(): ReactElement {
  return (
    <AgentGate screen="unanswered" title={TITLE} description={DESCRIPTION} testId="agent-unanswered">
      {(tools) => (
        <UnansweredPage
          counts={tools.has('unanswered_totals')}
          onward={{ calls: tools.has('list_calls'), knowledge: tools.has('recall_queries') || tools.has('get_context') }}
        />
      )}
    </AgentGate>
  );
}

function UnansweredPage({ counts, onward }: { counts: boolean; onward: Onward }): ReactElement {
  // The tiles and the table are asked of the same pinned window: a report
  // that arrives between the two would otherwise be counted and not listed.
  const time = useTimeWindow({ defaultRange: '30d' });
  const filters = useUrlFilters(['reason']);
  const reason = filters.values.reason && Object.hasOwn(REASONS, filters.values.reason) ? filters.values.reason : ALL;
  const setReason = (next: string) => filters.set({ reason: next === ALL ? null : next });
  const pages = useCursorPages(`${reason}|${time.range}|${time.to}`);
  const open = useInspectorItem('question');
  const totals = useToolCall<{ totals: ReasonTotal[] }>('unanswered_totals', counts ? { by: ['reason'], ...time.args } : null);
  const page = useToolCall<{ questions: Question[]; next: string | null }>('list_unanswered', {
    limit: PAGE,
    ...time.args,
    ...(reason !== ALL ? { reason } : {}),
    ...(pages.after ? { after: pages.after } : {}),
  });
  const rows = page.status === 'ready' ? page.data.questions : undefined;
  useStepBackWhenEmpty(pages, page.status === 'ready' ? { rows: page.data.questions.length, next: page.data.next } : undefined);
  const tally = totals.status === 'ready' ? countsByReason(totals.data.totals) : null;
  // What a group's share is of: every question of the window, or those of the reason picked.
  const whole = tally ? (reason === ALL ? REASON_ORDER.reduce((sum, key) => sum + tally[key], 0) : tally[reason as Reason]) : null;
  const filtered = reason !== ALL || time.range !== ALL_KEPT;
  // One change of the URL: the reason off and the window everything kept.
  const clear = () => filters.set({ reason: null, range: ALL_KEPT });
  const selected = open.item && rows ? (rows.find((question) => question.id === open.item) ?? null) : null;
  const large = useLargeScreen();
  const beside = large && Boolean(open.item);
  // Every question of the tenant, in a deployment that has tenants: said as
  // the deployment is, the way Calls says it.
  const tenanted = useSessionTenanted();
  const tiles: StatTile[] = REASON_ORDER.map((key) => ({
    key,
    label: REASONS[key].label,
    icon: REASONS[key].icon,
    value: tally ? formatNumber(tally[key]) : null,
    note: REASONS[key].note,
    alert: key === 'not_permitted' && Boolean(tally && tally[key] > 0),
  }));

  return (
    <Page testId="agent-unanswered">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        badge={tenanted === undefined ? null : <ScopeBadge rows="shared" tenanted={tenanted} testId="unanswered-whose" />}
      />

      {counts ? (
        totals.status === 'failed' ? (
          <ErrorState title="The questions could not be counted" description={totals.message} action={<RetryButton onRetry={totals.reload} />} />
        ) : (
          <StatTiles
            tiles={tiles}
            label="Questions by reason"
            selected={reason === ALL ? null : reason}
            onSelect={(key) => setReason(reason === key ? ALL : key)}
            testId="unanswered-tiles"
            tileTestId="unanswered-tile"
          />
        )
      ) : null}

      {counts && totals.status !== 'failed' ? <PerDay time={time} /> : null}
      {counts && totals.status !== 'failed' ? (
        <WhoIsLeft time={time} reason={reason === ALL ? null : (reason as Reason)} total={whole} />
      ) : null}

      <Section
        id="unanswered-list"
        title="Questions"
        description="Newest first, in the words of the person who asked. Open one to read it whole."
        actions={
          <>
            <Select value={reason} onValueChange={(next) => next && setReason(String(next))} items={REASON_FILTER}>
              <SelectTrigger aria-label="Reason" className="w-full sm:w-44" data-testid="unanswered-reason">
                <SelectValue className="flex-1" />
              </SelectTrigger>
              <SelectContent>
                {REASON_FILTER.map((entry) => (
                  <SelectItem key={entry.value} value={entry.value}>
                    {entry.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <RangeSelect value={time.range} onChange={time.setRange} testId="unanswered-range" />
          </>
        }
      >
        <FilterChips
          fields={[{ key: 'reason', label: 'Reason', options: REASON_ORDER.map((key) => ({ value: key, label: REASONS[key].label })) }]}
          values={reason === ALL ? {} : { reason }}
          onRemove={() => setReason(ALL)}
          onClear={() => setReason(ALL)}
          testId="unanswered-chips"
        />
        {page.status === 'failed' ? (
          <ErrorState title="The questions could not be read" description={page.message} action={<RetryButton onRetry={page.reload} />} />
        ) : rows && rows.length === 0 && !pages.hasPrevious ? (
          filtered ? (
            <EmptyState
              testId="unanswered-empty"
              filtered
              title={reason === ALL ? 'Nothing went unanswered in this window' : `No “${REASONS[reason as Reason].label}” questions in this window`}
              description={`Nothing was reported in ${time.label.toLowerCase()}${reason === ALL ? '' : ' for this reason'}.`}
              onClear={clear}
              clearLabel="Show everything kept"
            />
          ) : (
            <EmptyState
              testId="unanswered-empty"
              title="Nothing went unanswered yet"
              description="When an assistant cannot answer a question from what this deployment gives it, it reports the question here, with why and what it tried."
              items={[
                { icon: MessageCircleQuestionIcon, title: 'The question, as it was asked', description: 'In the person’s own words, with who asked and when.' },
                { icon: BookXIcon, title: 'Why it went unanswered', description: 'Missing knowledge, missing data, a permission, or an unclear question.' },
              ]}
            />
          )
        ) : (
          <InspectorLayout
            inspector={open.item ? <QuestionInspector question={selected} loading={!rows} onClose={open.close} onward={onward} /> : null}
          >
            <DataTable
              testId="unanswered-table"
              label="Questions"
              columns={questionColumns(beside)}
              rows={rows}
              rowKey={(question) => question.id}
              onRowClick={(question) => open.open(question.id)}
              selectedKey={open.item}
            />
            {/* Drawn while a page is read too, both ways shut, as on Calls. */}
            <Pager
              label={
                rows
                  ? `${formatNumber(rows.length)} ${rows.length === 1 ? 'question' : 'questions'} on page ${pages.page}`
                  : 'Reading questions…'
              }
              {...(rows ? cursorPager(pages, page.status === 'ready' ? page.data.next : null) : { onPrevious: null, onNext: null })}
            />
          </InspectorLayout>
        )}
      </Section>
    </Page>
  );
}

/** One question, whole: agent-8's inspector. */
function QuestionInspector({
  question,
  loading,
  onClose,
  onward,
}: {
  question: Question | null;
  loading: boolean;
  onClose: () => void;
  onward: Onward;
}): ReactElement {
  if (!question) {
    return (
      <Inspector open onClose={onClose} title="Question" icon={MessageCircleQuestionIcon} testId="unanswered-inspector">
        {loading ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <p className="text-sm text-pretty text-muted-foreground">
            This question is not on the page shown. Choose another window or page, or close this.
          </p>
        )}
      </Inspector>
    );
  }
  const at = toDate(question.asked_at);
  const reason = REASONS[question.reason];
  const around = aroundThen(question.asked_at);
  const callsOf = (tool?: string) => filteredHref(CALLS_PATH, { subject: question.subject, tool, from: around?.from, to: around?.to });
  return (
    <Inspector
      open
      onClose={onClose}
      title="Question"
      description={reason?.label ?? question.reason}
      icon={MessageCircleQuestionIcon}
      testId="unanswered-inspector"
    >
      <p className="text-sm text-pretty whitespace-pre-line" data-testid="unanswered-question">
        {question.question}
      </p>
      <FactList
        facts={[
          {
            label: 'Why it went unanswered',
            value: (
              <span className="flex flex-col items-start gap-1">
                <ReasonBadge reason={question.reason} />
                {reason ? <span className="text-xs text-muted-foreground">To answer it next time: {reason.note}.</span> : null}
              </span>
            ),
          },
          {
            label: 'What the assistant tried',
            value: question.tried.length ? (
              onward.calls ? (
                <TriedCalls tools={question.tried} href={callsOf} />
              ) : (
                <Tried tools={question.tried} />
              )
            ) : (
              <span className="text-muted-foreground">Nothing</span>
            ),
          },
          {
            label: 'Asked',
            value: (
              <span className="flex flex-col">
                <When value={question.asked_at} />
                {at ? <span className="text-xs text-muted-foreground">{formatRelative(at)}</span> : null}
              </span>
            ),
          },
          { label: 'Role', value: question.role },
          { label: 'Person', value: <PersonCell subject={question.subject} /> },
          { label: 'Report id', value: <IdValue value={question.id} label="report id" max={32} /> },
        ]}
      />
      {onward.calls || onward.knowledge ? (
        <div className="flex flex-col items-stretch gap-2" data-testid="unanswered-onward">
          {onward.calls ? (
            <ButtonLink to={callsOf()} variant="outline" className="justify-start" data-testid="unanswered-calls-link">
              <ScrollTextIcon data-icon="inline-start" />
              This person’s calls around then
            </ButtonLink>
          ) : null}
          {onward.knowledge ? (
            <ButtonLink
              to={filteredHref(KNOWLEDGE_PATH, { try: question.question })}
              variant="outline"
              className="justify-start"
              data-testid="unanswered-knowledge-link"
            >
              <BookOpenIcon data-icon="inline-start" />
              Try this question in Knowledge
            </ButtonLink>
          ) : null}
        </div>
      ) : null}
    </Inspector>
  );
}

/** What the assistant tried, each tool a link to its calls by this person around then. */
function TriedCalls({ tools, href }: { tools: string[]; href: (tool: string) => string }): ReactElement {
  return (
    <span className="flex flex-wrap items-center gap-1.5" data-testid="unanswered-tried">
      {tools.map((tool, index) => (
        // A tool tried twice is listed twice: the key is its place, not its name.
        <Link
          key={index}
          to={href(tool)}
          aria-label={`Calls of ${tool} by this person around then`}
          className="max-w-full min-w-0 rounded-4xl outline-none focus-visible:ring-2 focus-visible:ring-ring"
        >
          <ToolName name={tool} />
        </Link>
      ))}
    </span>
  );
}

/**
 * The questions per day, stacked by reason: workspace-2's chart between the
 * tiles and the list, over the same pinned window as both.
 */
function PerDay({ time }: { time: TimeWindow }): ReactElement {
  const daily = useToolCall<{ totals: { day: string; reason: string; questions: number }[]; next: string | null }>('unanswered_totals', {
    by: ['day', 'reason'],
    ...time.args,
    limit: 1000,
  });
  const points = daily.status === 'ready' ? reasonsPerDay(daily.data.totals, utcDays(time.from, time.to, 400)) : undefined;
  const nothing = points?.every((point) => REASON_ORDER.every((key) => !point[key]));
  return (
    <Card data-testid="unanswered-daily">
      <CardHeader>
        <CardTitle className="mb-0 heading-sm">
          <h2 className="mb-0">Unanswered per day</h2>
        </CardTitle>
        <CardDescription>{time.label}, by why each went unanswered; each day in UTC.</CardDescription>
      </CardHeader>
      <CardContent>
        {daily.status === 'failed' ? (
          <ErrorState
            title="The questions could not be counted per day"
            description={daily.message}
            action={<RetryButton onRetry={daily.reload} />}
          />
        ) : !points ? (
          <Skeleton className="h-56 w-full" />
        ) : nothing ? (
          <p className="flex h-56 items-center justify-center rounded-lg border border-dashed px-6 text-center text-sm text-muted-foreground">
            Nothing went unanswered in this window.
          </p>
        ) : (
          <StackedBars points={points} series={REASON_SERIES} testId="unanswered-daily-chart" />
        )}
      </CardContent>
    </Card>
  );
}

type Per = 'person' | 'role';
type Group = { person?: string; role?: string; questions: number };

/**
 * Who is left without answers, per person or per role: workspace-2's
 * breakdown card table, most questions first as the engine counts them,
 * under the reason a tile picked. Read-only — `list_unanswered` cannot be
 * narrowed to a person or a role yet, so a row cannot filter the list.
 */
function WhoIsLeft({ time, reason, total }: { time: TimeWindow; reason: Reason | null; total: number | null }): ReactElement {
  const [per, setPer] = useState<Per>('person');
  const groups = useToolCall<{ totals: Group[]; next: string | null }>('unanswered_totals', {
    by: [per],
    ...time.args,
    ...(reason ? { reason } : {}),
  });
  const columns: BreakdownColumn<Group>[] = [
    {
      key: 'who',
      header: per === 'person' ? 'Person' : 'Role',
      className: 'font-medium',
      cell: (group) => (per === 'person' ? <PersonCell subject={group.person ?? null} /> : <span>{group.role}</span>),
    },
    {
      key: 'questions',
      header: 'Questions',
      numeric: true,
      cell: (group) => formatNumber(group.questions),
      total: total === null ? undefined : formatNumber(total),
    },
    {
      key: 'share',
      header: 'Share',
      className: 'w-32 sm:w-44',
      cell: (group) => <ShareBar share={total ? group.questions / total : 0} />,
    },
  ];
  if (groups.status === 'failed') {
    return <ErrorState title="Who asked could not be counted" description={groups.message} action={<RetryButton onRetry={groups.reload} />} />;
  }
  return (
    <BreakdownTable
      testId="unanswered-who"
      title="Who is left without answers"
      description={`${time.label}${reason ? `, “${REASONS[reason].label}” only` : ''}, most questions first.`}
      action={
        <ToggleGroup
          aria-label="Count per"
          variant="outline"
          size="sm"
          value={[per]}
          onValueChange={(value) => value[0] && setPer(value[0] as Per)}
        >
          <ToggleGroupItem value="person">Per person</ToggleGroupItem>
          <ToggleGroupItem value="role">Per role</ToggleGroupItem>
        </ToggleGroup>
      }
      columns={columns}
      rows={groups.status === 'ready' ? groups.data.totals : undefined}
      rowKey={(group) => String(group[per])}
      empty="Nobody was left without an answer in this window."
      footer={
        groups.status === 'ready' && groups.data.next ? (
          <p className="text-xs text-muted-foreground">Only the {formatNumber(groups.data.totals.length)} with the most questions are shown.</p>
        ) : undefined
      }
    />
  );
}
