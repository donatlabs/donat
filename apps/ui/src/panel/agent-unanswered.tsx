import { useState, type ReactElement } from 'react';
import { BookXIcon, ChevronLeftIcon, ChevronRightIcon, ClockIcon, CircleHelpIcon, DatabaseIcon, MessageCircleQuestionIcon, ShieldXIcon, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import type { StatusTone } from '../stands/types';
import { AgentEmpty, AgentGate, AgentPage, ToolName, formatWhen, useToolCall } from './agent';
import { minuteNow, rangeStart } from './agent-journal';
import { PageHeader } from './page';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';

/**
 * The questions people asked their AI assistant that it could not answer, as
 * the assistants reported them — so that whoever owns the process can add the
 * rule, the data or the permission that was missing.
 *
 * It is built the way the Calls screen is:
 *
 * - a row of stat tiles, one per reason, as the dashboard workspace block
 *   (workspace-2) draws its tiles — each the engine's count from
 *   `unanswered_totals`, never the panel's sum of a page;
 * - the table-header block (table-header-2) — a title and its description on
 *   the left, the filters by reason and by time on the right — over the table
 *   block (table-1): when, the question, why, who and what the assistant
 *   tried, with a pager that follows the engine's cursor;
 * - the empty-section block (empty-section-2) when nothing was reported.
 *
 * Everything comes from the engine's `list_unanswered` and
 * `unanswered_totals`, published to the roles `context.unanswered.readers`
 * names in `mcp.yaml`; whose questions a reader reads — every question of its
 * tenant — is the engine's answer, never the panel's choice. The question is a
 * person's own words and is shown as text, nothing more.
 */

const TITLE = 'Unanswered questions';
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

/** Each reason as a person reads it, with what the owner can do about it. */
export const REASONS: Record<Reason, { label: string; note: string; tone: StatusTone; icon: LucideIcon }> = {
  no_knowledge: { label: 'No knowledge', note: 'add a rule or a worked example', tone: 'waiting', icon: BookXIcon },
  no_data: { label: 'No data', note: 'publish a tool or a number', tone: 'neutral', icon: DatabaseIcon },
  not_permitted: { label: 'Not permitted', note: 'review the role’s permissions', tone: 'negative', icon: ShieldXIcon },
  unclear: { label: 'Unclear', note: 'the question could not be understood', tone: 'neutral', icon: CircleHelpIcon },
};

const REASON_ORDER: Reason[] = ['no_knowledge', 'no_data', 'not_permitted', 'unclear'];

const REASON_FILTER = [{ value: ALL, label: 'Any reason' }, ...REASON_ORDER.map((reason) => ({ value: reason, label: REASONS[reason].label }))];

const RANGES = [
  { value: '7', label: 'Last 7 days' },
  { value: '30', label: 'Last 30 days' },
  { value: '90', label: 'Last 90 days' },
  { value: ALL, label: 'Everything kept' },
];

/** The engine's count for every reason, zero where it reported none. */
export function countsByReason(totals: ReasonTotal[]): Record<Reason, number> {
  const counts: Record<Reason, number> = { no_knowledge: 0, no_data: 0, not_permitted: 0, unclear: 0 };
  for (const total of totals) {
    if (total.reason in counts) counts[total.reason] += total.questions;
  }
  return counts;
}

/** Who asked, as the journal shows people: the role, and the start of the person's id. */
export function askedBy(question: Pick<Question, 'role' | 'subject'>): string {
  return [question.role, question.subject.slice(0, 8)].filter(Boolean).join(' · ');
}

export function UnansweredScreen(): ReactElement {
  return (
    <AgentGate screen="unanswered" title={TITLE} description={DESCRIPTION} testId="agent-unanswered">
      {(tools) => <UnansweredPage counts={tools.has('unanswered_totals')} />}
    </AgentGate>
  );
}

function UnansweredPage({ counts }: { counts: boolean }): ReactElement {
  const [days, setDays] = useState('30');
  const [reason, setReason] = useState(ALL);
  const [cursors, setCursors] = useState<string[]>([]);
  // The tiles and the table are asked of the same closed window: a report
  // that arrives between the two would otherwise be counted and not listed.
  const [asOf, setAsOf] = useState(() => minuteNow());
  const from = rangeStart(days, new Date(asOf));
  const window = { ...(from ? { from } : {}), to: asOf };
  const after = cursors[cursors.length - 1];
  const totals = useToolCall<{ totals: ReasonTotal[] }>('unanswered_totals', counts ? { by: ['reason'], ...window } : null);
  const page = useToolCall<{ questions: Question[]; next: string | null }>('list_unanswered', {
    limit: PAGE,
    ...window,
    ...(reason !== ALL ? { reason } : {}),
    ...(after ? { after } : {}),
  });
  const refilter = (apply: () => void) => {
    apply();
    setCursors([]);
    setAsOf(minuteNow());
  };
  const tally = totals.status === 'ready' ? countsByReason(totals.data.totals) : null;

  return (
    <AgentPage testId="agent-unanswered">
      <PageHeader title={TITLE} description={DESCRIPTION} />

      {counts ? (
        totals.status === 'failed' ? (
          <ErrorState title="The questions could not be counted" description={totals.message} action={<RetryButton onRetry={totals.reload} />} />
        ) : (
          <div className="grid grid-cols-2 gap-4 lg:grid-cols-4" data-testid="unanswered-tiles">
            {REASON_ORDER.map((key) => {
              const Icon = REASONS[key].icon;
              return (
                <Card key={key} className="gap-1.5" data-testid="unanswered-tile">
                  <CardHeader>
                    <CardDescription className="flex items-center gap-1.5">
                      <Icon className="size-4" aria-hidden="true" />
                      {REASONS[key].label}
                    </CardDescription>
                  </CardHeader>
                  <CardContent className="flex flex-col gap-1.5">
                    <span className="font-heading text-xl font-semibold tracking-tight tabular-nums sm:text-2xl">
                      {tally ? tally[key].toLocaleString('en-US') : <Skeleton className="h-7 w-12" />}
                    </span>
                    <span className="text-xs text-muted-foreground">{REASONS[key].note}</span>
                  </CardContent>
                </Card>
              );
            })}
          </div>
        )
      ) : null}

      <section className="flex flex-col gap-4" aria-labelledby="unanswered-list">
        <div className="flex w-full flex-col justify-between gap-4 lg:flex-row lg:items-end">
          <div className="flex flex-col gap-1">
            <h2 id="unanswered-list" className="mb-0 heading-sm">
              Questions
            </h2>
            <p className="text-sm text-pretty text-muted-foreground">Newest first, in the words of the person who asked.</p>
          </div>
          <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
            <Select value={reason} onValueChange={(next) => next && refilter(() => setReason(String(next)))} items={REASON_FILTER}>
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
            <Select value={days} onValueChange={(next) => next && refilter(() => setDays(String(next)))} items={RANGES}>
              <SelectTrigger aria-label="Time" className="w-full sm:w-44" data-testid="unanswered-range">
                <ClockIcon className="text-muted-foreground" />
                <SelectValue className="flex-1" />
              </SelectTrigger>
              <SelectContent>
                {RANGES.map((range) => (
                  <SelectItem key={range.value} value={range.value}>
                    {range.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>

        {page.status === 'failed' ? (
          <ErrorState title="The questions could not be read" description={page.message} action={<RetryButton onRetry={page.reload} />} />
        ) : page.status !== 'ready' ? (
          <div className="flex flex-col gap-2 rounded-lg border p-4" aria-busy="true">
            {Array.from({ length: 5 }, (_, index) => (
              <Skeleton key={index} className="h-10 w-full" />
            ))}
          </div>
        ) : page.data.questions.length === 0 && cursors.length === 0 ? (
          <AgentEmpty
            testId="unanswered-empty"
            title={reason === ALL ? 'Nothing went unanswered in this window' : `No “${REASONS[reason as Reason].label}” questions in this window`}
            description="When an assistant cannot answer a question from what this deployment gives it, it reports the question here, with why and what it tried."
            items={[
              { icon: MessageCircleQuestionIcon, title: 'The question, as it was asked', description: 'In the person’s own words, with who asked and when.' },
              { icon: BookXIcon, title: 'Why it went unanswered', description: 'Missing knowledge, missing data, a permission, or an unclear question.' },
            ]}
          />
        ) : (
          <>
            <div className="hidden overflow-hidden rounded-lg border md:block">
              <Table data-testid="unanswered-table">
                <TableHeader className="bg-muted/40">
                  <TableRow className="hover:bg-transparent">
                    <TableHead className="w-36 pl-3">When</TableHead>
                    <TableHead>Question</TableHead>
                    <TableHead className="w-40">Why</TableHead>
                    <TableHead className="w-40 pr-3">Who</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {page.data.questions.map((question) => (
                    <TableRow key={question.id} data-testid="unanswered-row">
                      <TableCell className="pl-3 align-top text-muted-foreground tabular-nums">{formatWhen(question.asked_at)}</TableCell>
                      <TableCell className="whitespace-normal">
                        <div className="flex min-w-0 flex-col gap-1.5">
                          <span className="text-sm text-pretty">{question.question}</span>
                          {question.tried.length ? (
                            <span className="flex flex-wrap items-center gap-1.5" data-testid="unanswered-tried">
                              <span className="text-xs text-muted-foreground">Tried</span>
                              {question.tried.map((tool) => (
                                <ToolName key={tool} name={tool} />
                              ))}
                            </span>
                          ) : null}
                        </div>
                      </TableCell>
                      <TableCell className="align-top">
                        <StatusBadge label={REASONS[question.reason]?.label ?? question.reason} tone={REASONS[question.reason]?.tone ?? 'neutral'} />
                      </TableCell>
                      <TableCell className="pr-3 align-top whitespace-normal">
                        <div className="flex min-w-0 flex-col gap-0.5">
                          <span className="text-sm font-medium">{question.role}</span>
                          <span className="truncate font-mono text-xs text-muted-foreground" title={question.subject}>
                            {question.subject.slice(0, 8)}
                          </span>
                        </div>
                      </TableCell>
                    </TableRow>
                  ))}
                  {page.data.questions.length === 0 ? (
                    <TableRow className="hover:bg-transparent">
                      <TableCell colSpan={4} className="h-24 text-center text-muted-foreground">
                        Nothing more in this window.
                      </TableCell>
                    </TableRow>
                  ) : null}
                </TableBody>
              </Table>
            </div>
            {/* At phone width a question is a list row, as the Calls screen does. */}
            <ul className="divide-y rounded-lg border md:hidden" data-testid="unanswered-list-items">
              {page.data.questions.map((question) => (
                <li key={question.id} className="flex flex-col gap-2 p-3" data-testid="unanswered-item">
                  <span className="text-sm text-pretty">{question.question}</span>
                  <div className="flex items-center justify-between gap-3">
                    <span className="min-w-0 truncate text-xs text-muted-foreground">
                      {askedBy(question)} · {formatWhen(question.asked_at)}
                    </span>
                    <StatusBadge label={REASONS[question.reason]?.label ?? question.reason} tone={REASONS[question.reason]?.tone ?? 'neutral'} />
                  </div>
                </li>
              ))}
              {page.data.questions.length === 0 ? <li className="p-6 text-center text-sm text-muted-foreground">Nothing more in this window.</li> : null}
            </ul>
            <div className="flex items-center justify-between gap-3">
              <span className="text-sm text-muted-foreground">
                {`${page.data.questions.length} ${page.data.questions.length === 1 ? 'question' : 'questions'} ${cursors.length ? `on page ${cursors.length + 1}` : 'on this page'}`}
              </span>
              <div className="flex gap-2">
                <Button
                  variant="outline"
                  size="icon-sm"
                  aria-label="Previous page"
                  disabled={cursors.length === 0}
                  onClick={() => setCursors((list) => list.slice(0, -1))}
                >
                  <ChevronLeftIcon />
                </Button>
                <Button
                  variant="outline"
                  size="icon-sm"
                  aria-label="Next page"
                  disabled={!page.data.next}
                  onClick={() => page.data.next && setCursors((list) => [...list, page.data.next!])}
                >
                  <ChevronRightIcon />
                </Button>
              </div>
            </div>
          </>
        )}
      </section>
    </AgentPage>
  );
}
