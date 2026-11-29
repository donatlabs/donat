import { useState, type ReactElement, type ReactNode } from 'react';
import { ChevronLeftIcon, ChevronRightIcon, ClockIcon, LockIcon, ScrollTextIcon, UsersIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import type { StatusTone } from '../stands/types';
import { AgentEmpty, AgentGate, AgentPage, ToolName, formatWhen, useToolCall, type ToolCall } from './agent';
import { PageHeader } from './page';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';

/**
 * Every call made into the deployment, as the journal records it.
 *
 * Three views under one page header, as the page-header block (page-header-2)
 * pairs a title with tabs:
 *
 * - **Calls** follows the table-header block (table-header-2) — a title and
 *   its description on the left, the filters on the right — over the table
 *   block (table-1): when, what, who, how it ended, how long, with a pager
 *   that follows the engine's cursor, as Approvals does.
 * - **Totals** follows the dashboard workspace block (workspace-2), as
 *   Numbers does: a row of stat tiles over a table of groups with each
 *   group's share of the calls.
 * - **Settings** follows the description-list block (description-list-1):
 *   what the deployment declares about its journal, one row a fact. It is
 *   read-only — a journal is declared in `mcp.yaml` and changes with a deploy.
 *
 * Everything comes from the engine's `list_calls`, `call_totals` and
 * `describe_journal`, published to the roles `mcp.yaml`'s `journal:` names.
 * Whose calls a role reads — its own, or every call in its tenant — is the
 * engine's answer, never the panel's choice.
 */

const TITLE = 'Call journal';
const DESCRIPTION =
  'Every call made into this deployment: who made it, what it called, how it ended and how long it took. What a call asked and what it returned are never kept.';
const PAGE = 25;
const ALL = '__all__';

interface Call {
  id: string;
  started_at: string;
  duration_ms: number;
  surface: string;
  operation: string | null;
  operation_name: string | null;
  role: string;
  subject: string | null;
  recorded: Record<string, unknown>;
  status: 'ok' | 'refused' | 'error';
  error_code: string | null;
  request_id: string | null;
}

interface Total {
  calls: number;
  ok: number;
  refused: number;
  error: number;
  average_ms: number | null;
  [key: string]: unknown;
}

interface Journal {
  retention_days: number;
  subject: string | null;
  recorded: string[];
  readers: { role: string; rows: 'own' | 'shared' }[];
  your_rows: 'own' | 'shared';
  surfaces: string[];
  tenanted: boolean;
}

const STATUS: Record<Call['status'], { label: string; tone: StatusTone }> = {
  ok: { label: 'Answered', tone: 'positive' },
  refused: { label: 'Refused', tone: 'waiting' },
  error: { label: 'Failed', tone: 'negative' },
};

/** The time windows a person picks from; `from` is computed when asked. */
const RANGES = [
  { value: '1', label: 'Last 24 hours' },
  { value: '7', label: 'Last 7 days' },
  { value: '30', label: 'Last 30 days' },
  { value: ALL, label: 'Everything kept' },
] as const;

/** `from` for a window of `days` ending now, to the minute so a re-render asks the same. */
export function rangeStart(days: string, now: Date = new Date()): string | undefined {
  if (days === ALL) return undefined;
  const start = new Date(now.getTime() - Number(days) * 86_400_000);
  start.setUTCSeconds(0, 0);
  return start.toISOString();
}

/** Now, rounded down to the minute: the closed end both totals are counted up to. */
export function minuteNow(now: Date = new Date()): string {
  const at = new Date(now.getTime());
  at.setUTCSeconds(0, 0);
  return at.toISOString();
}

/** A duration as a person reads one. */
export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return '–';
  if (ms < 1000) return `${Math.round(ms)} ms`;
  return `${(ms / 1000).toFixed(ms < 10_000 ? 2 : 1)} s`;
}

/** Overall counts from totals grouped by status: the tiles' numbers. */
export function overall(groups: Total[]): { calls: number; ok: number; refused: number; error: number; average_ms: number | null } {
  const sum = (key: 'calls' | 'ok' | 'refused' | 'error') => groups.reduce((acc, group) => acc + (group[key] ?? 0), 0);
  const calls = sum('calls');
  const weighted = groups.reduce((acc, group) => acc + (group.average_ms ?? 0) * group.calls, 0);
  return { calls, ok: sum('ok'), refused: sum('refused'), error: sum('error'), average_ms: calls ? weighted / calls : null };
}

export function JournalScreen(): ReactElement {
  return (
    <AgentGate screen="journal" title={TITLE} description={DESCRIPTION} testId="agent-journal">
      {(tools) => <JournalPage tools={tools} />}
    </AgentGate>
  );
}

type View = 'calls' | 'totals' | 'settings';

function JournalPage({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const views = (
    [
      ['calls', 'Calls', tools.has('list_calls')],
      ['totals', 'Totals', tools.has('call_totals')],
      ['settings', 'Settings', tools.has('describe_journal')],
    ] as const
  ).filter(([, , offered]) => offered);
  const [view, setView] = useState<View>(views[0]?.[0] ?? 'calls');
  const settings = useToolCall<Journal>('describe_journal', tools.has('describe_journal') ? {} : null);
  const journal = settings.status === 'ready' ? settings.data : null;

  return (
    <AgentPage testId="agent-journal">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        actions={
          journal ? (
            <Badge variant="outline" data-testid="journal-whose">
              {journal.your_rows === 'shared' ? (
                <>
                  <UsersIcon /> Every call{journal.tenanted ? ' in your tenant' : ''}
                </>
              ) : (
                <>
                  <LockIcon /> Your own calls
                </>
              )}
            </Badge>
          ) : null
        }
      />
      {views.length > 1 ? (
        <Tabs value={view} onValueChange={(value) => setView(value as View)}>
          <TabsList variant="line" className="w-full justify-start gap-4 rounded-none border-b">
            {views.map(([key, label]) => (
              <TabsTrigger key={key} value={key} className="flex-none px-0">
                {label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      ) : null}
      {view === 'calls' ? <Calls /> : null}
      {view === 'totals' ? <Totals journal={journal} /> : null}
      {view === 'settings' ? <Settings state={settings} /> : null}
    </AgentPage>
  );
}

/* ------------------------------------------------------------------- calls */

function RangeSelect({ value, onChange }: { value: string; onChange: (value: string) => void }): ReactElement {
  return (
    <Select value={value} onValueChange={(next) => next && onChange(String(next))} items={RANGES.map((range) => ({ ...range }))}>
      <SelectTrigger aria-label="Time" className="w-full sm:w-44" data-testid="journal-range">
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
  );
}

const STATUS_FILTER = [
  { value: ALL, label: 'Any outcome' },
  { value: 'ok', label: 'Answered' },
  { value: 'refused', label: 'Refused' },
  { value: 'error', label: 'Failed' },
];

function Calls(): ReactElement {
  const [days, setDays] = useState('7');
  const [status, setStatus] = useState(ALL);
  const [cursors, setCursors] = useState<string[]>([]);
  const after = cursors[cursors.length - 1];
  const from = rangeStart(days);
  const page = useToolCall<{ calls: Call[]; next: string | null }>('list_calls', {
    limit: PAGE,
    ...(from ? { from } : {}),
    ...(status !== ALL ? { status } : {}),
    ...(after ? { after } : {}),
  });
  const refilter = (apply: () => void) => {
    apply();
    setCursors([]);
  };

  return (
    <section className="flex flex-col gap-4" aria-labelledby="journal-calls">
      <div className="flex w-full flex-col justify-between gap-4 lg:flex-row lg:items-end">
        <div className="flex flex-col gap-1">
          <h2 id="journal-calls" className="mb-0 heading-sm">
            Calls
          </h2>
          <p className="text-sm text-pretty text-muted-foreground">Newest first. A refused call is one the engine turned down; a failed one broke while it ran.</p>
        </div>
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
          <Select
            value={status}
            onValueChange={(next) => next && refilter(() => setStatus(String(next)))}
            items={STATUS_FILTER}
          >
            <SelectTrigger aria-label="Outcome" className="w-full sm:w-40" data-testid="journal-status">
              <SelectValue className="flex-1" />
            </SelectTrigger>
            <SelectContent>
              {STATUS_FILTER.map((entry) => (
                <SelectItem key={entry.value} value={entry.value}>
                  {entry.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <RangeSelect value={days} onChange={(next) => refilter(() => setDays(next))} />
        </div>
      </div>

      {page.status === 'failed' ? (
        <ErrorState title="The journal could not be read" description={page.message} action={<RetryButton onRetry={page.reload} />} />
      ) : page.status !== 'ready' ? (
        <div className="flex flex-col gap-2 rounded-lg border p-4" aria-busy="true">
          {Array.from({ length: 5 }, (_, index) => (
            <Skeleton key={index} className="h-10 w-full" />
          ))}
        </div>
      ) : page.data.calls.length === 0 && cursors.length === 0 ? (
        <AgentEmpty
          testId="journal-calls-empty"
          title="No calls in this window"
          description="A call appears here a second or two after it is made, through GraphQL, the REST endpoints or an agent's MCP tools."
          items={[
            { icon: ScrollTextIcon, title: 'One row a call', description: 'Who made it, what it called, how it ended and how long it took.' },
            { icon: LockIcon, title: 'Nothing it asked', description: 'Arguments and results are never kept.' },
          ]}
        />
      ) : (
        <>
          <div className="hidden overflow-hidden rounded-lg border md:block">
            <Table data-testid="journal-calls">
              <TableHeader className="bg-muted/40">
                <TableRow className="hover:bg-transparent">
                  <TableHead className="w-40 pl-3">When</TableHead>
                  <TableHead>Call</TableHead>
                  <TableHead>Who</TableHead>
                  <TableHead className="w-36">Outcome</TableHead>
                  <TableHead className="w-24 pr-3 text-right">Took</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {page.data.calls.map((call) => (
                  <TableRow key={call.id} data-testid="journal-call">
                    <TableCell className="pl-3 text-muted-foreground tabular-nums">{formatWhen(call.started_at)}</TableCell>
                    <TableCell className="whitespace-normal">
                      <div className="flex min-w-0 flex-col gap-1">
                        <span className="flex flex-wrap items-center gap-1.5">
                          {call.surface === 'mcp' ? (
                            <ToolName name={call.operation ?? 'unknown'} />
                          ) : (
                            <span className="font-mono text-sm break-all">{call.operation ?? '–'}</span>
                          )}
                          <Badge variant="secondary" className="font-normal uppercase">
                            {call.surface}
                          </Badge>
                        </span>
                        {call.operation_name ? <span className="text-xs text-muted-foreground">{call.operation_name}</span> : null}
                      </div>
                    </TableCell>
                    <TableCell className="whitespace-normal">
                      <div className="flex min-w-0 flex-col gap-0.5">
                        <span className="text-sm font-medium">{call.role}</span>
                        <span className="truncate text-xs text-muted-foreground" title={call.subject ?? undefined}>
                          {call.subject ? <span className="font-mono">{call.subject.slice(0, 8)}</span> : 'nobody signed in'}
                          {Object.entries(call.recorded ?? {}).map(([key, value]) => (
                            <span key={key}> · {String(value)}</span>
                          ))}
                        </span>
                      </div>
                    </TableCell>
                    <TableCell>
                      <div className="flex flex-col items-start gap-1">
                        <StatusBadge label={STATUS[call.status].label} tone={STATUS[call.status].tone} />
                        {call.error_code ? <span className="font-mono text-xs text-muted-foreground">{call.error_code}</span> : null}
                      </div>
                    </TableCell>
                    <TableCell className="pr-3 text-right tabular-nums">{formatDuration(call.duration_ms)}</TableCell>
                  </TableRow>
                ))}
                {page.data.calls.length === 0 ? (
                  <TableRow className="hover:bg-transparent">
                    <TableCell colSpan={5} className="h-24 text-center text-muted-foreground">
                      Nothing more in this window.
                    </TableCell>
                  </TableRow>
                ) : null}
              </TableBody>
            </Table>
          </div>
          {/* At phone width a call is a list row, as the Approvals inbox does: a
              five-column table would run off the screen. */}
          <ul className="divide-y rounded-lg border md:hidden" data-testid="journal-calls-list">
            {page.data.calls.map((call) => (
              <li key={call.id} className="flex flex-col gap-2 p-3" data-testid="journal-call-item">
                <div className="flex items-start justify-between gap-3">
                  <span className="flex min-w-0 flex-wrap items-center gap-1.5">
                    {call.surface === 'mcp' ? (
                      <ToolName name={call.operation ?? 'unknown'} />
                    ) : (
                      <span className="font-mono text-sm break-all">{call.operation ?? '–'}</span>
                    )}
                    <Badge variant="secondary" className="font-normal uppercase">
                      {call.surface}
                    </Badge>
                  </span>
                  <span className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatDuration(call.duration_ms)}</span>
                </div>
                <div className="flex items-center justify-between gap-3">
                  <span className="min-w-0 truncate text-xs text-muted-foreground">
                    {who(call)} · {formatWhen(call.started_at)}
                  </span>
                  <StatusBadge label={STATUS[call.status].label} tone={STATUS[call.status].tone} />
                </div>
                {call.error_code ? <span className="font-mono text-xs text-muted-foreground">{call.error_code}</span> : null}
              </li>
            ))}
            {page.data.calls.length === 0 ? (
              <li className="p-6 text-center text-sm text-muted-foreground">Nothing more in this window.</li>
            ) : null}
          </ul>
          <Pager
            label={`${page.data.calls.length} ${page.data.calls.length === 1 ? 'call' : 'calls'} ${cursors.length ? `on page ${cursors.length + 1}` : 'on this page'}`}
            back={cursors.length > 0 ? () => setCursors((list) => list.slice(0, -1)) : null}
            next={page.data.next ? () => setCursors((list) => [...list, page.data.next!]) : null}
          />
        </>
      )}
    </section>
  );
}

function who(call: Call): string {
  return [call.role, call.subject?.slice(0, 8), ...Object.values(call.recorded ?? {}).map(String)].filter(Boolean).join(' · ');
}

function Pager({ label, back, next }: { label: string; back: (() => void) | null; next: (() => void) | null }): ReactElement {
  return (
    <div className="flex items-center justify-between gap-3">
      <span className="text-sm text-muted-foreground">{label}</span>
      <div className="flex gap-2">
        <Button variant="outline" size="icon-sm" aria-label="Previous page" disabled={!back} onClick={() => back?.()}>
          <ChevronLeftIcon />
        </Button>
        <Button variant="outline" size="icon-sm" aria-label="Next page" disabled={!next} onClick={() => next?.()}>
          <ChevronRightIcon />
        </Button>
      </div>
    </div>
  );
}

/* ------------------------------------------------------------------ totals */

const GROUPINGS = [
  { value: 'tool', label: 'Tool' },
  { value: 'person', label: 'Person' },
  { value: 'role', label: 'Role' },
  { value: 'day', label: 'Day' },
  { value: 'surface', label: 'Surface' },
];

function Totals({ journal }: { journal: Journal | null }): ReactElement {
  const [days, setDays] = useState('7');
  const [by, setBy] = useState('tool');
  const [cursors, setCursors] = useState<string[]>([]);
  const after = cursors[cursors.length - 1];
  // Both counts end at the same closed instant: the panel's own calls are
  // journalled too, so two open windows asked a moment apart disagree, and a
  // group could read as more than 100% of the total. Choosing a grouping or a
  // window moves the end for both.
  const [asOf, setAsOf] = useState(() => minuteNow());
  const from = rangeStart(days, new Date(asOf));
  const window = { ...(from ? { from } : {}), to: asOf };
  const groupings = [...GROUPINGS, ...(journal?.recorded ?? []).map((name) => ({ value: name, label: name }))];
  const status = useToolCall<{ totals: Total[] }>('call_totals', { by: ['status'], ...window });
  const groups = useToolCall<{ totals: Total[]; next: string | null }>('call_totals', {
    by: [by],
    ...window,
    ...(after ? { after } : {}),
  });
  const all = status.status === 'ready' ? overall(status.data.totals) : null;
  const tiles: { label: string; value: string; note: string }[] = all
    ? [
        { label: 'Calls', value: all.calls.toLocaleString('en-US'), note: 'in this window' },
        { label: 'Answered', value: all.ok.toLocaleString('en-US'), note: share(all.ok, all.calls) },
        { label: 'Refused', value: all.refused.toLocaleString('en-US'), note: share(all.refused, all.calls) },
        { label: 'Average time', value: formatDuration(all.average_ms), note: `${all.error.toLocaleString('en-US')} failed` },
      ]
    : [];

  return (
    <section className="flex flex-col gap-4" aria-labelledby="journal-totals">
      <div className="flex w-full flex-col justify-between gap-4 lg:flex-row lg:items-end">
        <div className="flex flex-col gap-1">
          <h2 id="journal-totals" className="mb-0 heading-sm">
            Totals
          </h2>
          <p className="text-sm text-pretty text-muted-foreground">Counted by the engine, most calls first.</p>
        </div>
        <div className="flex flex-col gap-3 sm:flex-row sm:items-center">
          <Select
            value={by}
            onValueChange={(next) => {
              if (!next) return;
              setBy(String(next));
              setCursors([]);
              setAsOf(minuteNow());
            }}
            items={groupings}
          >
            <SelectTrigger aria-label="Count per" className="w-full sm:w-44" data-testid="journal-by">
              <span className="text-muted-foreground">Per</span>
              <SelectValue className="flex-1" />
            </SelectTrigger>
            <SelectContent>
              {groupings.map((entry) => (
                <SelectItem key={entry.value} value={entry.value}>
                  {entry.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <RangeSelect
            value={days}
            onChange={(next) => {
              setDays(next);
              setCursors([]);
              setAsOf(minuteNow());
            }}
          />
        </div>
      </div>

      {status.status === 'failed' || groups.status === 'failed' ? (
        <ErrorState
          title="The totals could not be counted"
          description={status.status === 'failed' ? status.message : groups.status === 'failed' ? groups.message : ''}
          action={
            <RetryButton
              onRetry={() => {
                status.reload();
                groups.reload();
              }}
            />
          }
        />
      ) : (
        <>
          <div className="grid grid-cols-2 gap-4 lg:grid-cols-4" data-testid="journal-tiles">
            {(tiles.length ? tiles : Array.from({ length: 4 }, () => null)).map((tile, index) => (
              <Card key={tile?.label ?? index} className="gap-1.5">
                <CardHeader>
                  <CardDescription>{tile?.label ?? <Skeleton className="h-4 w-16" />}</CardDescription>
                </CardHeader>
                <CardContent className="flex flex-col gap-1.5">
                  <span className="font-heading text-xl font-semibold tracking-tight tabular-nums sm:text-2xl">
                    {tile?.value ?? <Skeleton className="h-7 w-20" />}
                  </span>
                  <span className="text-xs text-muted-foreground">{tile?.note ?? ' '}</span>
                </CardContent>
              </Card>
            ))}
          </div>

          {groups.status !== 'ready' ? (
            <Skeleton className="h-48 w-full rounded-lg" />
          ) : (
            <>
              <div className="overflow-hidden rounded-lg border">
                <Table data-testid="journal-groups">
                  <TableHeader className="bg-muted/40">
                    <TableRow className="hover:bg-transparent">
                      <TableHead className="pl-3">{groupings.find((entry) => entry.value === by)?.label ?? by}</TableHead>
                      <TableHead className="text-right">Calls</TableHead>
                      <TableHead className="hidden text-right sm:table-cell">Refused</TableHead>
                      <TableHead className="hidden text-right sm:table-cell">Failed</TableHead>
                      <TableHead className="hidden text-right md:table-cell">Average</TableHead>
                      <TableHead className="w-32 pr-3 sm:w-44">Share of calls</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {groups.data.totals.length === 0 ? (
                      <TableRow className="hover:bg-transparent">
                        <TableCell colSpan={6} className="h-24 text-center text-muted-foreground">
                          No calls in this window.
                        </TableCell>
                      </TableRow>
                    ) : (
                      groups.data.totals.map((group, index) => {
                        const key = group[by];
                        const part = all && all.calls ? (group.calls / all.calls) * 100 : 0;
                        return (
                          <TableRow key={`${String(key)}-${index}`} data-testid="journal-group">
                            <TableCell className={cn('pl-3 font-medium', by === 'tool' && 'font-mono')}>
                              {key === null || key === undefined || key === '' ? <span className="text-muted-foreground">none</span> : by === 'day' ? String(key).slice(0, 10) : String(key)}
                            </TableCell>
                            <TableCell className="text-right tabular-nums">{group.calls.toLocaleString('en-US')}</TableCell>
                            <TableCell className="hidden text-right tabular-nums sm:table-cell">{group.refused.toLocaleString('en-US')}</TableCell>
                            <TableCell className="hidden text-right tabular-nums sm:table-cell">{group.error.toLocaleString('en-US')}</TableCell>
                            <TableCell className="hidden text-right tabular-nums md:table-cell">{formatDuration(group.average_ms)}</TableCell>
                            <TableCell className="pr-3">
                              <span className="flex items-center gap-2">
                                <span className="h-1.5 flex-1 overflow-hidden rounded-full bg-muted">
                                  <span className="block h-full rounded-full bg-primary" style={{ width: `${Math.min(part, 100)}%` }} />
                                </span>
                                <span className="w-10 text-right text-xs text-muted-foreground tabular-nums">{Math.round(Math.min(part, 100))}%</span>
                              </span>
                            </TableCell>
                          </TableRow>
                        );
                      })
                    )}
                  </TableBody>
                </Table>
              </div>
              <Pager
                label={`${groups.data.totals.length} ${groups.data.totals.length === 1 ? 'group' : 'groups'}`}
                back={cursors.length > 0 ? () => setCursors((list) => list.slice(0, -1)) : null}
                next={groups.data.next ? () => setCursors((list) => [...list, groups.data.next!]) : null}
              />
            </>
          )}
        </>
      )}
    </section>
  );
}

function share(part: number, whole: number): string {
  return whole ? `${Math.round((part / whole) * 100)}% of calls` : '–';
}

/* ---------------------------------------------------------------- settings */

function SettingsRow({ label, children }: { label: string; children: ReactNode }): ReactElement {
  return (
    <div className="grid grid-cols-1 gap-x-6 gap-y-2 border-t py-5 md:grid-cols-12 md:py-6" data-testid="journal-setting">
      <div className="col-span-4 text-sm font-semibold">{label}</div>
      <div className="col-span-8 text-sm text-muted-foreground">{children}</div>
    </div>
  );
}

function Settings({ state }: { state: ToolCall<Journal> }): ReactElement {
  if (state.status === 'failed') {
    return <ErrorState title="The journal's settings could not be read" description={state.message} action={<RetryButton onRetry={state.reload} />} />;
  }
  if (state.status !== 'ready') {
    return <Skeleton className="h-64 w-full rounded-lg" />;
  }
  const journal = state.data;
  return (
    <section className="flex flex-col" aria-labelledby="journal-settings" data-testid="journal-settings">
      <div className="mb-6 flex flex-col gap-1">
        <h2 id="journal-settings" className="mb-0 heading-sm">
          Settings
        </h2>
        <p className="text-sm text-pretty text-muted-foreground">
          What this deployment declares about its journal, in the <span className="font-mono">journal:</span> section of its{' '}
          <span className="font-mono">mcp.yaml</span>. It changes with a deploy, not here.
        </p>
      </div>
      <SettingsRow label="Kept for">
        {journal.retention_days} {journal.retention_days === 1 ? 'day' : 'days'}; older calls are removed.
      </SettingsRow>
      <SettingsRow label="The person is">
        {journal.subject ? (
          <>
            the session value <span className="font-mono text-foreground">{journal.subject}</span>
          </>
        ) : (
          'not recorded'
        )}
      </SettingsRow>
      <SettingsRow label="Recorded beside each call">
        {journal.recorded.length ? (
          <span className="flex flex-wrap gap-1.5">
            {journal.recorded.map((name) => (
              <Badge key={name} variant="outline" className="font-mono font-normal">
                {name}
              </Badge>
            ))}
          </span>
        ) : (
          'Only the role and the person.'
        )}
      </SettingsRow>
      <SettingsRow label="Who reads it">
        <ul className="flex flex-col gap-1.5">
          {journal.readers.map((reader) => (
            <li key={reader.role} className="flex flex-wrap items-center gap-2">
              <span className="font-medium text-foreground">{reader.role}</span>
              <span>{reader.rows === 'shared' ? `every call${journal.tenanted ? ' in their tenant' : ''}` : 'their own calls only'}</span>
            </li>
          ))}
        </ul>
      </SettingsRow>
      <SettingsRow label="You read">
        {journal.your_rows === 'shared' ? `Every call${journal.tenanted ? ' in your tenant' : ''}.` : 'Your own calls only.'}
      </SettingsRow>
      <SettingsRow label="Journalled">
        {journal.surfaces.map((surface) => surface.toUpperCase()).join(', ')}. What a call asked and what it returned are never kept.
      </SettingsRow>
    </section>
  );
}
