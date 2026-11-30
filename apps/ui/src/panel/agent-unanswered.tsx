import { useState, type ReactElement } from 'react';
import { BookXIcon, CircleHelpIcon, DatabaseIcon, MessageCircleQuestionIcon, ShieldXIcon, type LucideIcon } from 'lucide-react';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import type { StatusTone } from '../stands/types';
import { AgentGate, ScopeBadge, StatTiles, ToolName, useSessionTenanted, useToolCall, type StatTile } from './agent';
import { formatNumber, formatRelative, toDate } from './format';
import { IdValue } from './ids';
import { FactList, Inspector, InspectorLayout, useInspectorItem, useLargeScreen } from './inspector';
import { Page, PageHeader, Section } from './page';
import { Pager, cursorPager, useCursorPages, useStepBackWhenEmpty } from './pager';
import { PersonCell } from './person';
import { StatusBadge } from './presentation';
import { EmptyState, ErrorState, RetryButton } from './states';
import { DataTable, type Column } from './table';
import { ALL_KEPT, RangeSelect, useTimeWindow } from './time-window';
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
 *   that filters the list by its reason, as workspace-1's attention banner
 *   shows the sources that need it;
 * - the table-header block (table-header-2) — a title and its description on
 *   the left, the filters by reason and by time on the right — over the table
 *   block (table-1): when, the question, why, who and what the assistant
 *   tried, with a pager that follows the engine's cursor. A row opens the
 *   agent workflow block's inspector (agent-8) with the whole question; the
 *   open question is in the URL (`?question=<id>`);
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

export function UnansweredScreen(): ReactElement {
  return (
    <AgentGate screen="unanswered" title={TITLE} description={DESCRIPTION} testId="agent-unanswered">
      {(tools) => <UnansweredPage counts={tools.has('unanswered_totals')} />}
    </AgentGate>
  );
}

function UnansweredPage({ counts }: { counts: boolean }): ReactElement {
  // The tiles and the table are asked of the same pinned window: a report
  // that arrives between the two would otherwise be counted and not listed.
  const time = useTimeWindow({ defaultRange: '30d' });
  const [reason, setReason] = useState(ALL);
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
  const filtered = reason !== ALL || time.range !== ALL_KEPT;
  const clear = () => {
    setReason(ALL);
    time.setRange(ALL_KEPT);
  };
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
            onSelect={(key) => setReason((current) => (current === key ? ALL : key))}
            testId="unanswered-tiles"
            tileTestId="unanswered-tile"
          />
        )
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
            inspector={open.item ? <QuestionInspector question={selected} loading={!rows} onClose={open.close} /> : null}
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
}: {
  question: Question | null;
  loading: boolean;
  onClose: () => void;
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
            value: question.tried.length ? <Tried tools={question.tried} /> : <span className="text-muted-foreground">Nothing</span>,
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
    </Inspector>
  );
}
