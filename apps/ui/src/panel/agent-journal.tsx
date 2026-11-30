import { useState, type ReactElement, type ReactNode } from 'react';
import { CheckIcon, CircleAlertIcon, LockIcon, ScrollTextIcon, ShieldXIcon, type LucideIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import type { StatusTone } from '../stands/types';
import {
  AgentGate,
  ReadOnlyNote,
  ScopeBadge,
  ScreenTabs,
  StatTiles,
  OperationName,
  ToolName,
  useScreenView,
  useToolCall,
  type StatTile,
  type ToolCall,
} from './agent';
import { formatNumber, formatRelative, toDate } from './format';
import { IdValue } from './ids';
import { FactList, Inspector, InspectorLayout, useInspectorItem, useLargeScreen, type Fact } from './inspector';
import { Page, PageHeader, Section } from './page';
import { Pager, cursorPager, useCursorPages, useStepBackWhenEmpty } from './pager';
import { PersonCell } from './person';
import { StatusBadge } from './presentation';
import { EmptyState, ErrorState, RetryButton } from './states';
import { BreakdownTable, DataTable, ShareBar, type BreakdownColumn, type Column } from './table';
import { ALL_KEPT, RangeSelect, useTimeWindow } from './time-window';
import { When } from './when';

/**
 * Every call made into the deployment, as the journal records it.
 *
 * Three views under one page header, as the section-header block
 * (section-header-3) pairs a title — with a badge saying whose calls these
 * are — and line tabs that become a Select on a phone:
 *
 * - **Calls** follows the table-header block (table-header-2) — a title and
 *   its description on the left, the filters on the right — over the table
 *   block (table-1): when, what, who, how it ended, how long, with the
 *   engine's cursor behind the pager. A row opens the agent workflow block's
 *   inspector (agent-8): the call's ids to copy, its duration, the person
 *   whole, what the journal recorded beside it, and its error code. The open
 *   call is in the URL (`?call=<id>`).
 * - **Totals** follows the dashboard workspace block (workspace-2), as
 *   Numbers does: a row of stat tiles over the breakdown card table, each
 *   group's share of the calls and a total row.
 * - **Settings** follows the description-list block (description-list-1):
 *   what the deployment declares about its journal, one row a fact. It is
 *   read-only — a journal is declared in `mcp.yaml` and changes with a deploy.
 *
 * Everything comes from the engine's `list_calls`, `call_totals` and
 * `describe_journal`, published to the roles `mcp.yaml`'s `journal:` names.
 * Whose calls a role reads — its own, or every call in its tenant — is the
 * engine's answer, never the panel's choice.
 */

const TITLE = 'Calls';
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

/** How a call ended: the one map its badge, its filter and its tile are drawn from. */
export const STATUS: Record<Call['status'], { label: string; tone: StatusTone; icon: LucideIcon }> = {
  ok: { label: 'Answered', tone: 'positive', icon: CheckIcon },
  // Turned down, not pending and not broken: a shield, in the muted tone.
  refused: { label: 'Refused', tone: 'neutral', icon: ShieldXIcon },
  error: { label: 'Failed', tone: 'negative', icon: CircleAlertIcon },
};

function CallStatus({ status }: { status: Call['status'] }): ReactElement {
  const entry = STATUS[status] ?? STATUS.error;
  return <StatusBadge label={entry.label} tone={entry.tone} icon={entry.icon} />;
}

/** A duration as a person reads one. */
export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined) return '–';
  if (ms < 1000) return `${formatNumber(Math.round(ms))} ms`;
  const digits = ms < 10_000 ? 2 : 1;
  return `${formatNumber(ms / 1000, { minimumFractionDigits: digits, maximumFractionDigits: digits })} s`;
}

/** Overall counts from totals grouped by status: the tiles' numbers. */
export function overall(groups: Total[]): { calls: number; ok: number; refused: number; error: number; average_ms: number | null } {
  const sum = (key: 'calls' | 'ok' | 'refused' | 'error') => groups.reduce((acc, group) => acc + (group[key] ?? 0), 0);
  const calls = sum('calls');
  const weighted = groups.reduce((acc, group) => acc + (group.average_ms ?? 0) * group.calls, 0);
  return { calls, ok: sum('ok'), refused: sum('refused'), error: sum('error'), average_ms: calls ? weighted / calls : null };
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
      { value: 'calls', label: 'Calls', offered: tools.has('list_calls') },
      { value: 'totals', label: 'Totals', offered: tools.has('call_totals') },
      { value: 'settings', label: 'Settings', offered: tools.has('describe_journal') },
    ] as { value: View; label: string; offered: boolean }[]
  ).filter((view) => view.offered);
  const [view, setView] = useScreenView(
    views.map((entry) => entry.value),
    { clear: ['call'] },
  );
  const settings = useToolCall<Journal>('describe_journal', tools.has('describe_journal') ? {} : null);
  const journal = settings.status === 'ready' ? settings.data : null;

  return (
    <Page testId="agent-journal">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        badge={journal ? <ScopeBadge rows={journal.your_rows} tenanted={journal.tenanted} testId="journal-whose" /> : null}
      />
      {views.length > 1 ? (
        <ScreenTabs label="Views" tabs={views} value={view} onChange={setView} testId="journal-views" />
      ) : null}
      {view === 'calls' ? <Calls /> : null}
      {view === 'totals' ? <Totals journal={journal} /> : null}
      {view === 'settings' ? <Settings state={settings} /> : null}
    </Page>
  );
}

/* ------------------------------------------------------------------- calls */

const STATUS_FILTER = [
  { value: ALL, label: 'Any outcome' },
  ...(Object.keys(STATUS) as Call['status'][]).map((status) => ({ value: status, label: STATUS[status].label })),
];

/**
 * What was called: the tool or operation, the surface, and the operation's
 * own name. With `who`, also who made it, as a line under it — the table's
 * Who column, folded in while the inspector takes the room beside the list.
 */
function CallName({ call, who = false }: { call: Call; who?: boolean }): ReactElement {
  return (
    <div className="flex min-w-0 flex-col gap-1">
      <span className="flex min-w-0 items-center gap-1.5">
        {call.surface === 'mcp' ? (
          <ToolName name={call.operation ?? 'unknown'} />
        ) : (
          <OperationName name={call.operation ?? '–'} />
        )}
        <Badge variant="secondary" className="font-normal uppercase">
          {call.surface}
        </Badge>
      </span>
      {call.operation_name ? <span className="truncate text-xs text-muted-foreground">{call.operation_name}</span> : null}
      {who ? (
        <span className="min-w-0 text-xs text-muted-foreground" data-testid="call-who">
          <PersonCell subject={call.subject} role={call.role} />
        </span>
      ) : null}
    </div>
  );
}

/** The values the journal recorded beside a call, in one muted line. */
function recordedText(call: Call): string {
  return Object.values(call.recorded ?? {})
    .map(String)
    .join(' · ');
}

/**
 * The table's columns, all of them or — while a call is open in the
 * inspector beside the list, on a large screen — the ones that still fit:
 * When, the call with who made it under it, and how it ended. Who has a
 * line in the Call cell; Took is in the inspector.
 */
function callColumns(besideInspector: boolean): Column<Call>[] {
  if (!besideInspector) return CALL_COLUMNS;
  return CALL_COLUMNS.filter((column) => column.key !== 'who' && column.key !== 'took').map((column) =>
    column.key === 'call' ? { ...column, cell: (call: Call) => <CallName call={call} who /> } : column,
  );
}

const CALL_COLUMNS: Column<Call>[] = [
  {
    key: 'when',
    header: 'When',
    cell: (call) => <When value={call.started_at} />,
    className: 'w-36 text-muted-foreground',
    phone: 'meta',
  },
  { key: 'call', header: 'Call', cell: (call) => <CallName call={call} />, className: 'whitespace-normal', phone: 'title' },
  {
    key: 'who',
    header: 'Who',
    cell: (call) => (
      <div className="flex min-w-0 flex-col gap-0.5">
        <PersonCell subject={call.subject} role={call.role} />
        {recordedText(call) ? <span className="truncate text-xs text-muted-foreground">{recordedText(call)}</span> : null}
      </div>
    ),
    className: 'max-w-64 whitespace-normal',
    phone: 'meta',
  },
  {
    key: 'outcome',
    header: 'Outcome',
    cell: (call) => (
      <div className="flex flex-col items-end gap-1 md:items-start">
        <CallStatus status={call.status} />
        {call.error_code ? <span className="font-mono text-xs text-muted-foreground">{call.error_code}</span> : null}
      </div>
    ),
    className: 'w-36',
    phone: 'trailing',
  },
  {
    key: 'took',
    header: 'Took',
    cell: (call) => <span className="tabular-nums">{formatDuration(call.duration_ms)}</span>,
    align: 'end',
    className: 'w-24',
    phone: 'meta',
  },
];

function Calls(): ReactElement {
  const time = useTimeWindow({ defaultRange: '7d' });
  const [status, setStatus] = useState(ALL);
  const pages = useCursorPages(`${status}|${time.range}|${time.to}`);
  const open = useInspectorItem('call');
  const page = useToolCall<{ calls: Call[]; next: string | null }>('list_calls', {
    limit: PAGE,
    ...time.args,
    ...(status !== ALL ? { status } : {}),
    ...(pages.after ? { after: pages.after } : {}),
  });
  const rows = page.status === 'ready' ? page.data.calls : undefined;
  useStepBackWhenEmpty(pages, page.status === 'ready' ? { rows: page.data.calls.length, next: page.data.next } : undefined);
  const filtered = status !== ALL || time.range !== ALL_KEPT;
  const clear = () => {
    setStatus(ALL);
    time.setRange(ALL_KEPT);
  };
  const selected = open.item && rows ? (rows.find((call) => call.id === open.item) ?? null) : null;
  const large = useLargeScreen();
  const beside = large && Boolean(open.item);

  return (
    <Section
      id="journal-calls"
      title="Calls"
      description="Newest first. A refused call is one the engine turned down; a failed one broke while it ran. Open a call for its ids."
      actions={
        <>
          <Select value={status} onValueChange={(next) => next && setStatus(String(next))} items={STATUS_FILTER}>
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
          <RangeSelect value={time.range} onChange={time.setRange} testId="journal-range" />
        </>
      }
    >
      {page.status === 'failed' ? (
        <ErrorState title="The journal could not be read" description={page.message} action={<RetryButton onRetry={page.reload} />} />
      ) : rows && rows.length === 0 && !pages.hasPrevious ? (
        filtered ? (
          <EmptyState
            testId="journal-calls-empty"
            filtered
            title="No calls in this window"
            description={`Nothing ${status !== ALL ? `${STATUS[status as Call['status']].label.toLowerCase()} ` : ''}was journalled in ${time.label.toLowerCase()}.`}
            onClear={clear}
            clearLabel="Show everything kept"
          />
        ) : (
          <EmptyState
            testId="journal-calls-empty"
            title="No calls yet"
            description="A call appears here a second or two after it is made, through GraphQL, the REST endpoints or an agent's MCP tools."
            items={[
              { icon: ScrollTextIcon, title: 'One row a call', description: 'Who made it, what it called, how it ended and how long it took.' },
              { icon: LockIcon, title: 'Nothing it asked', description: 'Arguments and results are never kept.' },
            ]}
          />
        )
      ) : (
        <InspectorLayout inspector={open.item ? <CallInspector call={selected} loading={!rows} onClose={open.close} /> : null}>
          <DataTable
            testId="journal-calls"
            label="Calls"
            columns={callColumns(beside)}
            rows={rows}
            rowKey={(call) => call.id}
            onRowClick={(call) => open.open(call.id)}
            selectedKey={open.item}
          />
          {/* Drawn while a page is read too, both ways shut: nothing of a
              window being replaced can be paged from. */}
          <Pager
            label={rows ? `${formatNumber(rows.length)} ${rows.length === 1 ? 'call' : 'calls'} on page ${pages.page}` : 'Reading calls…'}
            {...(rows ? cursorPager(pages, page.status === 'ready' ? page.data.next : null) : { onPrevious: null, onNext: null })}
          />
        </InspectorLayout>
      )}
    </Section>
  );
}

/** One call, whole: agent-8's inspector, with every id copyable. */
function CallInspector({ call, loading, onClose }: { call: Call | null; loading: boolean; onClose: () => void }): ReactElement {
  if (!call) {
    return (
      <Inspector open onClose={onClose} title="Call" icon={ScrollTextIcon} testId="journal-inspector">
        {loading ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <p className="text-sm text-pretty text-muted-foreground">
            This call is not on the page shown. Choose another window or page, or close this.
          </p>
        )}
      </Inspector>
    );
  }
  const at = toDate(call.started_at);
  const facts: Fact[] = [
    { label: 'Outcome', value: <CallStatus status={call.status} /> },
    { label: 'Called', value: <CallName call={call} /> },
    {
      label: 'Started',
      value: (
        <span className="flex flex-col">
          <When value={call.started_at} />
          {at ? <span className="text-xs text-muted-foreground">{formatRelative(at)}</span> : null}
        </span>
      ),
    },
    {
      label: 'Took',
      value: (
        <span className="tabular-nums">
          {formatDuration(call.duration_ms)}
          {call.duration_ms >= 1000 ? ` (${formatNumber(call.duration_ms)} ms)` : ''}
        </span>
      ),
    },
    { label: 'Role', value: call.role },
    { label: 'Person', value: <PersonCell subject={call.subject} /> },
    ...Object.entries(call.recorded ?? {}).map(([name, value]) => ({
      label: name,
      value: <span className="font-mono text-xs">{String(value)}</span>,
    })),
    ...(call.error_code
      ? [{ label: 'Error code', value: <IdValue value={call.error_code} label="error code" max={32} /> }]
      : []),
    { label: 'Call id', value: <IdValue value={call.id} label="call id" max={32} /> },
    {
      label: 'Request id',
      value: call.request_id ? (
        <IdValue value={call.request_id} label="request id" max={32} />
      ) : (
        <span className="text-muted-foreground">Not recorded</span>
      ),
    },
  ];
  return (
    <Inspector
      open
      onClose={onClose}
      title={call.operation ?? 'Call'}
      description={`${call.surface.toUpperCase()} · ${STATUS[call.status]?.label ?? call.status}`}
      icon={ScrollTextIcon}
      testId="journal-inspector"
    >
      <FactList facts={facts} />
    </Inspector>
  );
}

/* ------------------------------------------------------------------ totals */

const GROUPINGS = [
  { value: 'tool', label: 'Tool' },
  { value: 'person', label: 'Person' },
  { value: 'role', label: 'Role' },
  { value: 'day', label: 'Day (UTC)' },
  { value: 'surface', label: 'Surface' },
];

function share(part: number, whole: number): string {
  return whole ? `${Math.round((part / whole) * 100)}% of calls` : '–';
}

function GroupKey({ by, value }: { by: string; value: unknown }): ReactElement {
  if (value === null || value === undefined || value === '') return <span className="text-muted-foreground">none</span>;
  if (by === 'day') return <span className="tabular-nums">{utcDay(value)}</span>;
  if (by === 'person') return <PersonCell subject={String(value)} />;
  return <span className={cn(by === 'tool' && 'font-mono')}>{String(value)}</span>;
}

function Totals({ journal }: { journal: Journal | null }): ReactElement {
  // Both counts end at the same pinned instant (`useTimeWindow`): the panel's
  // own calls are journalled too, so two open windows asked a moment apart
  // disagree, and a group could read as more than 100% of the total.
  const time = useTimeWindow({ defaultRange: '7d' });
  const [by, setBy] = useState('tool');
  const pages = useCursorPages(`${by}|${time.range}|${time.to}`);
  const groupings = [...GROUPINGS, ...(journal?.recorded ?? []).map((name) => ({ value: name, label: name }))];
  const status = useToolCall<{ totals: Total[] }>('call_totals', { by: ['status'], ...time.args });
  const groups = useToolCall<{ totals: Total[]; next: string | null }>('call_totals', {
    by: [by],
    ...time.args,
    ...(pages.after ? { after: pages.after } : {}),
  });
  const all = status.status === 'ready' ? overall(status.data.totals) : null;
  const tiles: StatTile[] = [
    { key: 'calls', label: 'Calls', value: all ? formatNumber(all.calls) : null, note: 'in this window' },
    { key: 'ok', label: 'Answered', value: all ? formatNumber(all.ok) : null, note: all ? share(all.ok, all.calls) : undefined },
    { key: 'refused', label: 'Refused', value: all ? formatNumber(all.refused) : null, note: all ? share(all.refused, all.calls) : undefined },
    {
      key: 'average',
      label: 'Average time',
      value: all ? formatDuration(all.average_ms) : null,
      note: all ? `${formatNumber(all.error)} failed` : undefined,
      alert: Boolean(all && all.error > 0),
    },
  ];
  const label = groupings.find((entry) => entry.value === by)?.label ?? by;
  const columns: BreakdownColumn<Total>[] = [
    { key: 'group', header: label, cell: (group) => <GroupKey by={by} value={group[by]} />, className: 'font-medium' },
    { key: 'calls', header: 'Calls', numeric: true, cell: (group) => formatNumber(group.calls), total: all ? formatNumber(all.calls) : undefined },
    {
      key: 'refused',
      header: 'Refused',
      numeric: true,
      from: 'sm',
      cell: (group) => formatNumber(group.refused),
      total: all ? formatNumber(all.refused) : undefined,
    },
    {
      key: 'failed',
      header: 'Failed',
      numeric: true,
      from: 'sm',
      cell: (group) => formatNumber(group.error),
      total: all ? formatNumber(all.error) : undefined,
    },
    {
      key: 'average',
      header: 'Average',
      numeric: true,
      from: 'md',
      cell: (group) => formatDuration(group.average_ms),
      total: all ? formatDuration(all.average_ms) : undefined,
    },
    {
      key: 'share',
      header: 'Share of calls',
      className: 'w-32 sm:w-44',
      cell: (group) => <ShareBar share={all && all.calls ? group.calls / all.calls : 0} />,
    },
  ];

  return (
    <Section
      id="journal-totals"
      title="Totals"
      description="Counted by the engine, most calls first."
      actions={
        <>
          <Select
            value={by}
            onValueChange={(next) => next && setBy(String(next))}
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
          <RangeSelect value={time.range} onChange={time.setRange} testId="journal-range" />
        </>
      }
    >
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
          <StatTiles tiles={tiles} label="Calls in this window" testId="journal-tiles" />
          <BreakdownTable
            testId="journal-groups"
            title={`Per ${label.toLowerCase()}`}
            description={`${time.label}, as the engine counted it.`}
            columns={columns}
            rows={groups.status === 'ready' ? groups.data.totals : undefined}
            rowKey={(group) => `${String(group[by])}`}
            empty="No calls in this window."
            footer={
              groups.status === 'ready' && (pages.hasPrevious || groups.data.next) ? (
                <Pager
                  label={`${formatNumber(groups.data.totals.length)} ${groups.data.totals.length === 1 ? 'group' : 'groups'} on page ${pages.page}`}
                  {...cursorPager(pages, groups.data.next)}
                />
              ) : undefined
            }
          />
        </>
      )}
    </Section>
  );
}

/* ---------------------------------------------------------------- settings */

function SettingsRow({ label, children }: { label: string; children: ReactNode }): ReactElement {
  return (
    <div className="grid grid-cols-1 gap-x-6 gap-y-2 border-t py-5 md:grid-cols-12 md:py-6" data-testid="journal-setting">
      <dt className="col-span-4 text-sm font-semibold">{label}</dt>
      <dd className="col-span-8 text-sm text-muted-foreground">{children}</dd>
    </div>
  );
}

function Settings({ state }: { state: ToolCall<Journal> }): ReactElement {
  if (state.status === 'failed') {
    return <ErrorState title="The journal's settings could not be read" description={state.message} action={<RetryButton onRetry={state.reload} />} />;
  }
  const journal = state.status === 'ready' ? state.data : null;
  return (
    <>
      <ReadOnlyNote title="The journal is set at deploy time">
        These are the <span className="font-mono">journal:</span> section of this deployment’s{' '}
        <span className="font-mono">mcp.yaml</span>. They change with a deploy, not here.
      </ReadOnlyNote>
      <Section id="journal-settings" title="Settings" description="What this deployment declares about its journal." testId="journal-settings">
        {!journal ? (
          <div className="flex flex-col gap-3" aria-busy="true">
            {Array.from({ length: 4 }, (_, index) => (
              <Skeleton key={index} className="h-6 w-full" />
            ))}
          </div>
        ) : (
          <dl className="flex flex-col">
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
          </dl>
        )}
      </Section>
    </>
  );
}
