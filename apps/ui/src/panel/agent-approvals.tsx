import { useEffect, useRef, useState, type FormEvent, type ReactElement, type ReactNode } from 'react';
import { useSearchParams } from 'react-router';
import {
  CheckIcon,
  CircleAlertIcon,
  CircleDashedIcon,
  ClipboardCheckIcon,
  ClockIcon,
  HourglassIcon,
  InboxIcon,
  ScrollTextIcon,
  SendIcon,
  ShieldCheckIcon,
  TimerOffIcon,
  XIcon,
  type LucideIcon,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Skeleton } from '@/components/ui/skeleton';
import { Spinner } from '@/components/ui/spinner';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import type { StatusTone } from '../stands/types';
import { McpRefusal, mcpErrorMessage } from '../data/mcp-client';
import {
  AgentGate,
  ArgumentChips,
  ArgumentsCode,
  ScreenTabs,
  StatTiles,
  ToolName,
  announcePendingChange,
  callsLink,
  pendingLabel,
  useMcpClient,
  usePendingCount,
  useScreenView,
  useToolCall,
  type PendingCount,
  type StatTile,
} from './agent';
import { ConfirmDialog } from './confirm';
import { TextLink } from './link';
import { formatNumber, formatRelative, formatWhen, toDate } from './format';
import { IdValue } from './ids';
import { useSharedJournal } from './call-outcomes';
import { FactList, Inspector, InspectorLayout, useInspectorItem, useLargeScreen, useStepThrough } from './inspector';
import { notify } from './notify';
import { Page, PageHeader, Section } from './page';
import { Pager, cursorPager, useCursorPages, useStepBackWhenEmpty } from './pager';
import { PersonCell } from './person';
import { StatusBadge } from './presentation';
import { EmptyState, ErrorState, RetryButton } from './states';
import { DataTable, type Column } from './table';
import { When } from './when';

/**
 * Calls an agent asked for that wait for a second person.
 *
 * Two views under the section-header block (section-header-3): line tabs —
 * a Select on a phone — with how many calls wait for the person beside
 * "Waiting for you".
 *
 * The approver's inbox follows the table block (table-1): the call, who
 * asked, why it waits, how long it still waits, and the two decisions on the
 * row, with the engine's cursor behind the pager. A row opens the agent
 * workflow block's inspector (agent-8) with the call whole — its arguments to
 * copy, the person who asked, its id — and the same two decisions; the open
 * call is in the URL (`?request=<id>`). Rejecting asks for the reason in the
 * dialog block (dialog-1), because the engine shows it to the person who
 * asked. The requester's own list follows the activity list block (list-2):
 * one entry per request, grouped by day, with what became of it as a status
 * badge and a rejection's reason quoted. When there is nothing, the
 * empty-section block (empty-section-2) says what will appear.
 *
 * What a role sees is what `tools/list` publishes it: `list_pending_calls`,
 * `approve_call` and `reject_call` to a role an `approval.by` admits,
 * `list_my_calls` to a role a supervised tool is published to. An approval is
 * the engine's `approve_call` — it runs the call once, as the person who
 * asked — and nothing in the panel decides anything on its own.
 */

const TITLE = 'Approvals';
const DESCRIPTION =
  'Calls an agent asked for that wait for a second person before they are made. A call is decided once, and made as the person who asked.';
const PAGE = 20;

interface PendingCall {
  id: string;
  tool: string;
  arguments: Record<string, unknown>;
  requested_by: { role: string; subject: string };
  requested_at: string;
  expires_at: string;
  condition?: string | null;
  /** Why the person asked, in their own words, when their client asked them. */
  reason?: string;
}

interface MyCall {
  id: string;
  tool: string;
  arguments: Record<string, unknown>;
  status: 'pending' | 'dispatched' | 'executed' | 'rejected' | 'failed' | 'expired';
  requested_at: string;
  expires_at: string;
  decided_at?: string | null;
  decided_by?: { role: string; subject?: string | null } | null;
  rejection?: string | null;
  result?: unknown;
  /** The call ran, and what it returned was too large for the engine to keep. */
  result_omitted?: boolean;
  error?: unknown;
  /**
   * Approved, and not sent: the server could not be called with the person's
   * own account. Present only while the call waits for approval again.
   */
  not_made?: { code?: string; message?: string } | null;
  /** Why the person asked, when their client asked them. */
  reason?: string;
}

/**
 * What became of a request, as the person who asked reads it: the one map
 * the timeline's dot, its badge and the filter tabs are drawn from.
 */
export const STATUS: Record<MyCall['status'], { label: string; tone: StatusTone; icon: LucideIcon }> = {
  pending: { label: 'Waiting', tone: 'waiting', icon: HourglassIcon },
  // Sent to a company server with no answer recorded: an event, not a failure.
  dispatched: { label: 'Sent', tone: 'info', icon: SendIcon },
  executed: { label: 'Approved', tone: 'positive', icon: CheckIcon },
  rejected: { label: 'Rejected', tone: 'negative', icon: XIcon },
  failed: { label: 'Failed', tone: 'negative', icon: CircleAlertIcon },
  expired: { label: 'Expired', tone: 'neutral', icon: TimerOffIcon },
};

/**
 * A request's status as `STATUS` draws it, or — for a word this panel does
 * not know yet (a newer engine's `cancelled`) — that word, neutral. Never
 * another status's look: an unknown state read as "Waiting" or "Approved"
 * says something the engine did not.
 */
export function statusOf(status: string): { label: string; tone: StatusTone; icon: LucideIcon } {
  return Object.hasOwn(STATUS, status)
    ? STATUS[status as MyCall['status']]
    : { label: status, tone: 'neutral', icon: CircleDashedIcon };
}

/** Less than this left, and the inbox says so in the destructive colour. */
const SOON_MS = 3_600_000;

export function ApprovalsScreen(): ReactElement {
  return (
    <AgentGate screen="approvals" title={TITLE} description={DESCRIPTION} testId="agent-approvals">
      {(tools) => <Approvals tools={tools} />}
    </AgentGate>
  );
}

type View = 'inbox' | 'mine';

function Approvals({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const decides = tools.has('list_pending_calls');
  const asks = tools.has('list_my_calls');
  // One count for the tab and the inbox's tiles: the same first page the
  // sidebar's badge asks for, so asking it here costs nothing while that is
  // in flight.
  const pending = usePendingCount(decides);
  // A requester's calls are a link away only where the role reads everybody's:
  // reading its own only, the link would land on a list that says they made none.
  const journal = useSharedJournal(decides);
  const views: { value: View; label: string; count?: string }[] = [
    ...(decides
      ? [
          {
            value: 'inbox' as const,
            label: 'Waiting for you',
            count: pending ? `${pending.count}${pending.more ? '+' : ''}` : undefined,
          },
        ]
      : []),
    ...(asks ? [{ value: 'mine' as const, label: 'My requests' }] : []),
  ];
  const [view, setView] = useScreenView(
    views.map((entry) => entry.value),
    { clear: ['request'] },
  );
  return (
    <Page testId="agent-approvals">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      {views.length > 1 ? (
        <ScreenTabs label="Approvals" tabs={views} value={view} onChange={setView} testId="approvals-views" />
      ) : null}
      {view === 'inbox' ? (
        <Inbox
          canApprove={tools.has('approve_call')}
          canReject={tools.has('reject_call')}
          readsCalls={journal.calls}
          pending={pending}
        />
      ) : null}
      {view === 'mine' ? <MyRequests /> : null}
    </Page>
  );
}

/* ------------------------------------------------------------------- inbox */

/** How many of a person's own requests are asked for; `list_my_calls` has no cursor. */
const MINE_LIMIT = 100;

/** What `reject_call` keeps of a reason, in UTF-8 bytes (the engine's limit). */
const MAX_REASON_BYTES = 512;

/** How long a call still waits: "in 3 hours", the moment itself on hover, red under an hour. */
function WaitsUntil({ at }: { at: string }): ReactElement {
  const when = toDate(at);
  const soon = when !== undefined && when.getTime() - Date.now() < SOON_MS;
  return (
    <When
      value={at}
      style="relative"
      className={soon ? 'font-medium text-destructive' : 'text-muted-foreground'}
      testId="approvals-expires"
    />
  );
}

/** Whether a call stops waiting within the hour. */
function expiresSoon(call: PendingCall, now: number = Date.now()): boolean {
  const when = toDate(call.expires_at);
  return when !== undefined && when.getTime() - now < SOON_MS;
}

/** The filter the inbox's tiles set, kept in the URL (`?waits=soon`). */
const WAITS_PARAM = 'waits';

function Inbox({
  canApprove,
  canReject,
  readsCalls,
  pending,
}: {
  canApprove: boolean;
  canReject: boolean;
  /** The role reads the call journal: a requester's recent calls are a link away. */
  readsCalls: boolean;
  /** How many wait, as the tab and the sidebar count them. */
  pending: PendingCount | null;
}): ReactElement {
  const client = useMcpClient();
  const pages = useCursorPages();
  const open = useInspectorItem('request');
  const large = useLargeScreen();
  const [search, setSearch] = useSearchParams();
  const page = useToolCall<{ calls: PendingCall[]; next: string | null }>('list_pending_calls', {
    limit: PAGE,
    ...(pages.after ? { after: pages.after } : {}),
  });
  const [busy, setBusy] = useState<string | null>(null);
  const [rejecting, setRejecting] = useState<PendingCall | null>(null);
  const [approving, setApproving] = useState<PendingCall | null>(null);
  const loaded = page.status === 'ready' ? page.data.calls : undefined;
  const onlySoon = search.get(WAITS_PARAM) === 'soon';
  const soon = loaded ? loaded.filter((call) => expiresSoon(call)) : [];
  const rows = loaded && onlySoon ? soon : loaded;
  // A page past the first that a decision emptied is a dead end: step back.
  useStepBackWhenEmpty(pages, page.status === 'ready' ? { rows: page.data.calls.length, next: page.data.next } : undefined);

  // A decision answers after a wait, and the person may have opened another
  // call or left the inbox meanwhile: what is open is read when the answer
  // comes, not when the button was pressed, and nothing is closed once the
  // inbox is gone (its URL is no longer the inbox's to change).
  const latest = useRef(open);
  latest.current = open;
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  // Calls decided here, until the page read again no longer lists them: j and
  // k step over them rather than open a call that waits no more.
  const [done, setDone] = useState<ReadonlySet<string>>(() => new Set());
  useStepThrough(
    (rows ?? []).map((call) => call.id).filter((id) => !done.has(id)),
    open.item,
    open.open,
  );

  const decided = (call: PendingCall) => {
    if (mounted.current) setDone((current) => new Set(current).add(call.id));
    if (mounted.current && latest.current.item === call.id) latest.current.close();
    page.reload();
    announcePendingChange();
  };

  const approve = async (call: PendingCall) => {
    setBusy(call.id);
    try {
      await client.callTool('approve_call', { id: call.id });
      notify.success('Approved and made', `${call.tool} ran once, as the person who asked.`);
    } catch (error) {
      const failed =
        error instanceof McpRefusal &&
        typeof error.structured === 'object' &&
        error.structured !== null &&
        (error.structured as { status?: unknown }).status === 'failed';
      notify.error(failed ? 'Approved, and the call failed' : 'The call could not be approved', mcpErrorMessage(error));
    } finally {
      setBusy(null);
      decided(call);
    }
  };

  const setOnlySoon = (on: boolean) =>
    setSearch(
      (current) => {
        const next = new URLSearchParams(current);
        if (on) next.set(WAITS_PARAM, 'soon');
        else next.delete(WAITS_PARAM);
        return next;
      },
      { replace: true },
    );

  /**
   * The two decisions. On a row, where the call is a line among others,
   * Approve asks first — it makes a write as somebody else; in the
   * inspector, where the call is shown whole, it is one click.
   */
  const actions = (call: PendingCall, { confirm }: { confirm: boolean }) => (
    <div className="flex justify-end gap-2">
      {canReject ? (
        <Button
          variant="outline"
          size="sm"
          disabled={busy !== null}
          onClick={() => setRejecting(call)}
          aria-label={`Reject ${call.tool} asked at ${formatWhen(call.requested_at)}`}
        >
          Reject
        </Button>
      ) : null}
      {canApprove ? (
        <Button
          size="sm"
          disabled={busy !== null}
          onClick={() => (confirm ? setApproving(call) : void approve(call))}
          aria-label={`Approve ${call.tool} asked at ${formatWhen(call.requested_at)}`}
        >
          {busy === call.id ? <Spinner data-icon="inline-start" /> : null}
          Approve
        </Button>
      ) : null}
    </div>
  );

  if (page.status === 'failed') {
    return (
      <ErrorState
        title="The calls waiting for you could not be loaded"
        description={page.message}
        action={<RetryButton onRetry={page.reload} />}
      />
    );
  }
  if (loaded && loaded.length === 0 && !pages.hasPrevious && !(page.status === 'ready' && page.data.next)) {
    return (
      <EmptyState
        testId="approvals-inbox-empty"
        title="Nothing waits for your approval"
        description="When an agent asks for a call the deployment says needs your role's approval, it waits here until you decide or it expires."
        items={[
          {
            icon: ShieldCheckIcon,
            title: 'You decide once',
            description: 'Approving makes the call as the person who asked; rejecting tells them why.',
          },
          {
            icon: ClockIcon,
            title: 'A call does not wait forever',
            description: 'One nobody decides expires, and is not made.',
          },
        ]}
      />
    );
  }

  // The inbox is oldest first: the first call of the first page is the one
  // that has waited longest of all.
  const oldest = loaded?.[0];
  const tiles: StatTile[] = [
    {
      key: 'all',
      label: 'Waiting for you',
      value: pending ? (pendingLabel(pending) ?? '0') : null,
      note: pending?.more ? `The first ${pending.count} are counted` : 'Oldest first',
      icon: InboxIcon,
    },
    {
      key: 'soon',
      label: 'Expire within an hour',
      value: loaded ? formatNumber(soon.length) : null,
      note: 'On this page',
      alert: soon.length > 0,
      icon: TimerOffIcon,
    },
    {
      key: 'oldest',
      label: pages.hasPrevious ? 'Oldest on this page' : 'Waiting longest',
      value: loaded ? oldest ? <When value={oldest.requested_at} style="relative" /> : '–' : null,
      note: oldest ? oldest.tool : 'Nothing waits on this page',
      icon: HourglassIcon,
    },
  ];

  const columns: Column<PendingCall>[] = [
    {
      key: 'call',
      header: 'Call',
      cell: (call) => (
        <div className="flex min-w-0 flex-col gap-1.5 font-normal">
          <span>
            <ToolName name={call.tool} />
          </span>
          <ArgumentChips args={call.arguments} />
          <Reason reason={call.reason} clamp />
        </div>
      ),
      className: 'w-[34%] whitespace-normal',
      phone: 'title',
    },
    {
      key: 'asked',
      header: 'Asked by',
      cell: (call) => (
        <div className="flex min-w-0 flex-col gap-1">
          <PersonCell subject={call.requested_by.subject} role={call.requested_by.role} />
          <When value={call.requested_at} className="text-xs text-muted-foreground" />
        </div>
      ),
      className: 'w-48 whitespace-normal',
      phone: 'meta',
    },
    {
      key: 'why',
      header: 'Why it waits',
      cell: (call) => (
        <span className="line-clamp-3 text-muted-foreground">{call.condition ?? 'The deployment supervises this tool.'}</span>
      ),
      className: 'whitespace-normal',
      from: 'lg',
    },
    { key: 'until', header: 'Waits until', cell: (call) => <WaitsUntil at={call.expires_at} />, className: 'w-32', phone: 'trailing' },
    {
      key: 'decide',
      header: <span className="sr-only">Decide</span>,
      cell: (call) => actions(call, { confirm: true }),
      className: 'w-44',
      phone: 'line',
    },
  ];
  const selected = open.item && loaded ? (loaded.find((call) => call.id === open.item) ?? null) : null;
  // While a call is open beside the list on a large screen, the table keeps
  // what tells the calls apart — the call, and how long it waits — and the
  // inspector says the rest: who asked, why it waits, and the decision.
  const beside = large && Boolean(open.item);
  const shown = beside ? columns.filter((column) => column.key === 'call' || column.key === 'until') : columns;

  return (
    <div className="flex flex-col gap-4">
      <StatTiles
        tiles={tiles}
        label="Calls waiting for you"
        testId="approvals-tiles"
        tileTestId="approvals-tile"
        selected={onlySoon ? 'soon' : 'all'}
        onSelect={(key) => {
          if (key === 'soon') setOnlySoon(!onlySoon);
          else if (key === 'all') setOnlySoon(false);
          else if (oldest) open.open(oldest.id);
        }}
      />
      <InspectorLayout
        inspector={
          open.item ? (
            <RequestInspector
              call={selected}
              loading={!loaded}
              onClose={open.close}
              readsCalls={readsCalls}
              actions={selected ? actions(selected, { confirm: false }) : null}
            />
          ) : null
        }
      >
        <DataTable
          testId="approvals-inbox"
          label="Calls waiting for you"
          columns={shown}
          rows={rows}
          rowKey={(call) => call.id}
          skeletonRows={3}
          onRowClick={(call) => open.open(call.id)}
          selectedKey={open.item}
          empty={
            onlySoon
              ? {
                  title: 'No call on this page expires within an hour',
                  description: 'Every call here waits longer than that.',
                  action: (
                    <Button variant="outline" size="sm" onClick={() => setOnlySoon(false)}>
                      <XIcon data-icon="inline-start" />
                      Show every call
                    </Button>
                  ),
                }
              : { title: 'Nothing left on this page', description: 'Every call here was decided or expired.' }
          }
        />
        {loaded ? (
          <Pager
            label={`${loaded.length} waiting on page ${pages.page}`}
            {...cursorPager(pages, page.status === 'ready' ? page.data.next : null)}
          />
        ) : null}
      </InspectorLayout>

      <RejectDialog
        call={rejecting}
        onClose={() => setRejecting(null)}
        onRejected={(call) => {
          setRejecting(null);
          decided(call);
        }}
      />
      <ConfirmDialog
        open={approving !== null}
        onOpenChange={(next) => !next && setApproving(null)}
        destructive={false}
        icon={CheckIcon}
        title="Approve and make this call?"
        description={
          approving ? (
            <>It runs once, now, as the person who asked — with their role and their account, not yours.</>
          ) : null
        }
        actionLabel="Approve"
        pendingLabel="Approving…"
        onConfirm={async () => {
          if (approving) await approve(approving);
        }}
        testId="approve-dialog"
      >
        {approving ? <CallBox call={approving} /> : null}
      </ConfirmDialog>
    </div>
  );
}

/** The call a decision is about, in dialog-1's bordered box: the tool, its arguments, who asked. */
function CallBox({ call }: { call: PendingCall }): ReactElement {
  return (
    <div className="flex flex-col gap-2 rounded-lg border bg-background px-3 py-2.5" data-testid="decision-call">
      <ToolName name={call.tool} />
      <ArgumentChips args={call.arguments} />
      <span className="flex min-w-0 items-center gap-1.5 text-xs text-muted-foreground">
        Asked by <PersonCell subject={call.requested_by.subject} role={call.requested_by.role} />
      </span>
    </div>
  );
}

/**
 * One waiting call, whole: agent-8's inspector, in the order a review reads
 * it — who asked, when and until when, and why it waits; then the person's
 * own reason; then the arguments as code — with the two decisions kept under
 * it in the inspector's footer.
 */
function RequestInspector({
  call,
  loading,
  onClose,
  readsCalls,
  actions,
}: {
  call: PendingCall | null;
  loading: boolean;
  onClose: () => void;
  readsCalls: boolean;
  actions: ReactNode;
}): ReactElement {
  if (!call) {
    return (
      <Inspector open onClose={onClose} title="Call" icon={ClipboardCheckIcon} testId="approvals-inspector">
        {loading ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <p className="text-sm text-pretty text-muted-foreground">
            This call no longer waits on the page shown: it was decided, it expired, or it is on another page.
          </p>
        )}
      </Inspector>
    );
  }
  const asked = toDate(call.requested_at);
  return (
    <Inspector
      open
      onClose={onClose}
      title={call.tool}
      description={asked ? `Asked ${formatRelative(asked)}` : undefined}
      icon={ClipboardCheckIcon}
      footer={actions}
      testId="approvals-inspector"
    >
      <FactList
        facts={[
          {
            label: 'Asked by',
            value: (
              <span className="flex flex-col items-start gap-1">
                <PersonCell subject={call.requested_by.subject} role={call.requested_by.role} />
                {readsCalls ? (
                  <TextLink
                    to={callsLink({ subject: call.requested_by.subject, range: '24h' })}
                    className="inline-flex items-center gap-1 text-xs"
                    data-testid="approvals-requester-calls"
                  >
                    <ScrollTextIcon className="size-3.5" aria-hidden="true" />
                    See their recent calls
                  </TextLink>
                ) : null}
              </span>
            ),
          },
          { label: 'Asked', value: <When value={call.requested_at} /> },
          {
            label: 'Waits until',
            value: (
              <span className="flex flex-col">
                <When value={call.expires_at} />
                <WaitsUntil at={call.expires_at} />
              </span>
            ),
          },
          { label: 'Why it waits', value: call.condition ?? 'The deployment supervises this tool.' },
        ]}
      />
      <Reason reason={call.reason} />
      <ArgumentsCode args={call.arguments} />
      <FactList facts={[{ label: 'Request id', value: <IdValue value={call.id} label="request id" max={32} /> }]} />
    </Inspector>
  );
}

/**
 * Why, in one line, for the person who asked: the dialog block (dialog-1) —
 * an icon, a title and what happens, the call itself in a bordered box, the
 * reason, and Cancel and the decision on the muted footer.
 */
function RejectDialog({
  call,
  onClose,
  onRejected,
}: {
  call: PendingCall | null;
  onClose: () => void;
  onRejected: (call: PendingCall) => void;
}): ReactElement {
  const client = useMcpClient();
  const [reason, setReason] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  const close = () => {
    if (busy) return;
    setReason('');
    setError('');
    onClose();
  };
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!call) return;
    const said = reason.trim();
    // The engine keeps one line of at most 512 bytes; a character is up to
    // four of them, so `maxLength` alone lets a reason through it refuses.
    const bytes = new TextEncoder().encode(said).length;
    if (bytes > MAX_REASON_BYTES) {
      setError(`Shorten the reason: the engine keeps ${MAX_REASON_BYTES} bytes of it, and this one is ${bytes}.`);
      return;
    }
    setBusy(true);
    setError('');
    try {
      await client.callTool('reject_call', { id: call.id, reason: said });
      notify.success('Rejected', 'The call was not made. The person who asked is shown your reason.');
      setReason('');
      onRejected(call);
    } catch (cause) {
      setError(mcpErrorMessage(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog open={call !== null} onOpenChange={(open) => !open && close()}>
      <DialogContent className="sm:max-w-md" data-testid="reject-dialog">
        <form onSubmit={submit} className="grid gap-4" noValidate>
          <DialogHeader className="gap-2">
            <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-destructive/10 text-destructive">
              <XIcon className="size-5" aria-hidden />
            </span>
            <DialogTitle className="mb-0 pr-8 leading-none heading-xs">Reject this call?</DialogTitle>
            <DialogDescription className="text-pretty">
              It is not made, and your reason is shown to the person who asked.
            </DialogDescription>
          </DialogHeader>
          {call ? <CallBox call={call} /> : null}
          <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor="reject-reason">Reason</FieldLabel>
            <Input
              id="reject-reason"
              data-testid="reject-reason"
              autoComplete="off"
              maxLength={MAX_REASON_BYTES}
              value={reason}
              disabled={busy}
              aria-invalid={error ? true : undefined}
              onChange={(event) => {
                setReason(event.target.value);
                setError('');
              }}
            />
            {error ? (
              <FieldError data-testid="reject-error">{error}</FieldError>
            ) : (
              <FieldDescription>One line, in words the person who asked will understand.</FieldDescription>
            )}
          </Field>
          <DialogFooter>
            <Button type="button" variant="outline" onClick={close} disabled={busy}>
              Cancel
            </Button>
            <Button type="submit" variant="destructive" disabled={busy || !reason.trim()} data-testid="reject-submit">
              {busy ? <Spinner data-icon="inline-start" /> : null}
              Reject
            </Button>
          </DialogFooter>
        </form>
      </DialogContent>
    </Dialog>
  );
}

/* ------------------------------------------------------------- my requests */

/** The day a request is listed under: Today, Yesterday, or the date in the reader's words. */
export function dayLabel(iso: string, now: Date = new Date()): string {
  const at = toDate(iso);
  if (!at) return iso;
  const day = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  const days = Math.round((day(now) - day(at)) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return new Intl.DateTimeFormat(undefined, {
    weekday: 'long',
    month: 'short',
    day: 'numeric',
    ...(at.getFullYear() === now.getFullYear() ? {} : { year: 'numeric' }),
  }).format(at);
}

/** What a failure or a result carries, in one line. */
function said(value: unknown): string {
  if (typeof value === 'string') return value;
  if (value && typeof value === 'object' && 'message' in value && typeof value.message === 'string') {
    return value.message;
  }
  return JSON.stringify(value);
}

function RequestStatus({ status }: { status: MyCall['status'] }): ReactElement {
  const entry = statusOf(status);
  return <StatusBadge label={entry.label} tone={entry.tone} icon={entry.icon} />;
}

function MyRequests(): ReactElement {
  const mine = useToolCall<{ calls: MyCall[] }>('list_my_calls', { limit: MINE_LIMIT });
  const [filter, setFilter] = useState<'all' | MyCall['status']>('all');

  if (mine.status === 'failed') {
    return (
      <ErrorState
        title="Your requests could not be loaded"
        description={mine.message}
        action={<RetryButton onRetry={mine.reload} />}
      />
    );
  }
  if (mine.status !== 'ready') {
    return (
      <div className="flex flex-col gap-6" aria-busy="true">
        {Array.from({ length: 3 }, (_, index) => (
          <div key={index} className="flex gap-3">
            <Skeleton className="size-8 shrink-0 rounded-full" />
            <div className="flex flex-1 flex-col gap-2 pt-1">
              <Skeleton className="h-4 w-2/3" />
              <Skeleton className="h-3 w-1/3" />
            </div>
          </div>
        ))}
      </div>
    );
  }
  const calls = mine.data.calls;
  if (calls.length === 0) {
    return (
      <EmptyState
        testId="approvals-mine-empty"
        title="You have asked for nothing that waits"
        description="When your agent asks for a call the deployment says needs a second person, it is not made at once. It is listed here with what became of it."
        items={[
          {
            icon: HourglassIcon,
            title: 'It waits for a decision',
            description: 'A person of the role the deployment names decides it.',
          },
          {
            icon: InboxIcon,
            title: 'You see the outcome here',
            description: 'What an approved call returned, or why it was rejected.',
          },
        ]}
      />
    );
  }

  const statuses = (Object.keys(STATUS) as MyCall['status'][]).filter((status) =>
    calls.some((call) => call.status === status),
  );
  // A filter whose status no request has any more (after a refresh) shows them all, never an empty list with no tab chosen.
  const shown = filter === 'all' || statuses.includes(filter) ? filter : 'all';
  const visible = calls.filter((call) => shown === 'all' || call.status === shown);
  const groups: { label: string; items: MyCall[] }[] = [];
  for (const call of visible) {
    const label = dayLabel(call.requested_at);
    const group = groups.find((entry) => entry.label === label);
    if (group) group.items.push(call);
    else groups.push({ label, items: [call] });
  }

  return (
    <Section
      id="approvals-mine"
      title="My requests"
      testId="approvals-mine"
      description={
        calls.length >= MINE_LIMIT
          ? `Your latest ${MINE_LIMIT}, newest first. Older requests are not shown here.`
          : 'Newest first. Only your own requests are listed.'
      }
      actions={
        <Tabs value={shown} onValueChange={(value) => setFilter(value as 'all' | MyCall['status'])}>
          <TabsList aria-label="Filter requests" className="scrollbar-none max-w-full scroll-fade-x justify-start overflow-x-auto">
            <TabsTrigger value="all" className="flex-none gap-1.5 px-2.5">
              All
              <span className="text-xs text-muted-foreground tabular-nums">{calls.length}</span>
            </TabsTrigger>
            {statuses.map((status) => (
              <TabsTrigger key={status} value={status} className="flex-none gap-1.5 px-2.5">
                {STATUS[status].label}
                <span className="text-xs text-muted-foreground tabular-nums">
                  {calls.filter((call) => call.status === status).length}
                </span>
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      }
    >
      <div className="flex flex-col gap-6">
        {groups.map((group) => (
          <section key={group.label} aria-label={group.label} className="flex flex-col gap-1">
            <h3 className="mb-3 text-xs text-muted-foreground heading-xs">{group.label}</h3>
            <ol className="flex flex-col">
              {group.items.map((call, index) => {
                const status = statusOf(call.status);
                const Icon = status.icon;
                const last = index === group.items.length - 1;
                return (
                  <li key={call.id} className="relative flex gap-3 pb-6 last:pb-2" data-testid="approvals-mine-item">
                    {!last ? (
                      <span aria-hidden="true" className="absolute top-10 bottom-1 left-4 w-px -translate-x-1/2 bg-border" />
                    ) : null}
                    <span
                      aria-hidden="true"
                      className={cn(
                        'relative flex size-8 shrink-0 items-center justify-center rounded-full border bg-background text-muted-foreground',
                        status.tone === 'negative' && 'border-destructive/30 text-destructive',
                      )}
                    >
                      <Icon className="size-4" />
                    </span>
                    <div className="flex min-w-0 flex-1 flex-col gap-2 pt-1">
                      <div className="flex flex-col gap-x-3 gap-y-1 sm:flex-row sm:items-center sm:justify-between">
                        <p className="flex flex-wrap items-center gap-x-1.5 gap-y-1 text-sm text-pretty text-muted-foreground">
                          <span className="font-medium text-foreground">You</span> asked to run <ToolName name={call.tool} />
                          <RequestStatus status={call.status} />
                        </p>
                        <When value={call.requested_at} style="time" className="shrink-0 text-xs text-muted-foreground" />
                      </div>
                      <ArgumentChips args={call.arguments} />
                      <Reason reason={call.reason} />
                      <Outcome call={call} />
                    </div>
                  </li>
                );
              })}
            </ol>
          </section>
        ))}
      </div>
    </Section>
  );
}

/**
 * Why the person asked, as they said it when their client asked them to
 * confirm the call (spec 017). It is what their client sent, shown as data:
 * a client that answers for its user could have written it. In a row it is
 * cut at three lines; the inspector says it whole.
 */
function Reason({ reason, clamp = false }: { reason?: string; clamp?: boolean }): ReactElement | null {
  if (!reason) return null;
  return (
    <p className={cn('text-sm text-pretty whitespace-pre-line', clamp && 'line-clamp-3')} data-testid="approval-reason">
      <span className="text-muted-foreground">Reason: </span>
      {reason}
    </p>
  );
}

/** Who decided, the person whole when the engine names them. */
function DecidedBy({ by }: { by: MyCall['decided_by'] }): ReactElement | null {
  if (!by) return null;
  return (
    <span className="flex min-w-0 flex-wrap items-center gap-1.5 text-xs text-muted-foreground" data-testid="approval-decided-by">
      Decided by
      {by.subject ? <PersonCell subject={by.subject} role={by.role} /> : <span className="text-foreground">{by.role}</span>}
    </span>
  );
}

function Outcome({ call }: { call: MyCall }): ReactElement | null {
  if (call.status === 'pending') {
    if (call.not_made?.message) {
      return (
        <div
          className="rounded-lg border border-destructive/30 bg-destructive/5 px-3.5 py-3 text-sm leading-relaxed text-pretty dark:bg-destructive/10"
          data-testid="approval-not-made"
        >
          <span className="font-medium text-destructive">Approved, and not sent: </span>
          {call.not_made.message}
        </div>
      );
    }
    return (
      <p className="text-xs text-muted-foreground">
        Waits for a decision until <When value={call.expires_at} />.
      </p>
    );
  }
  if (call.status === 'dispatched') {
    // Approved and sent to a company MCP server, with no answer recorded: it
    // will not be sent again (at most once).
    return (
      <div className="flex flex-col gap-1.5">
        <p className="text-xs text-pretty text-muted-foreground" data-testid="approval-dispatched">
          Approved and sent; no answer was recorded, and it will not be sent again.
        </p>
        <DecidedBy by={call.decided_by} />
      </div>
    );
  }
  if (call.status === 'rejected') {
    return (
      <div className="flex flex-col gap-1.5">
        <div className="rounded-lg border bg-muted/30 px-3.5 py-3 text-sm leading-relaxed text-pretty">
          <span className="text-muted-foreground">Rejected: </span>
          {call.rejection}
        </div>
        <DecidedBy by={call.decided_by} />
      </div>
    );
  }
  if (call.status === 'failed') {
    return (
      <div className="flex flex-col gap-1.5">
        <div className="rounded-lg border border-destructive/30 bg-destructive/5 px-3.5 py-3 text-sm leading-relaxed text-pretty dark:bg-destructive/10">
          <span className="font-medium text-destructive">Approved, and refused when it ran: </span>
          {call.error ? said(call.error) : 'the engine gave no reason.'}
        </div>
        <DecidedBy by={call.decided_by} />
      </div>
    );
  }
  if (call.status === 'expired') {
    return (
      <p className="text-xs text-muted-foreground">
        Nobody decided before <When value={call.expires_at} />; it was not made.
      </p>
    );
  }
  // A status this panel does not know says nothing more than its badge.
  if (call.status !== 'executed') return null;
  const returned = returnedOf(call.result);
  return (
    <div className="flex flex-col gap-2">
      <p className="text-xs text-muted-foreground">
        Approved{call.decided_at ? <> <When value={call.decided_at} /></> : null} and made once, as you.
      </p>
      <DecidedBy by={call.decided_by} />
      {returned ? (
        <div className="flex flex-col gap-1.5 rounded-lg border bg-muted/30 px-3.5 py-3">
          <span className="text-xs text-muted-foreground">It returned</span>
          <ArgumentChips args={returned} />
        </div>
      ) : call.result_omitted ? (
        <p className="text-xs text-muted-foreground" data-testid="result-omitted">
          What it returned was too large to keep; the change itself was made.
        </p>
      ) : null}
    </div>
  );
}

/**
 * What an approved call returned, as fields: a saved operation answers under
 * its root field (`{ mark_pet_sold: { … } }`), which says nothing a reader
 * needs, so a single root is opened.
 */
export function returnedOf(result: unknown): Record<string, unknown> | null {
  if (!result || typeof result !== 'object' || Array.isArray(result)) return null;
  const entries = Object.entries(result as Record<string, unknown>);
  const only = entries.length === 1 ? entries[0]![1] : undefined;
  if (only && typeof only === 'object' && !Array.isArray(only)) return only as Record<string, unknown>;
  return Object.fromEntries(entries);
}
