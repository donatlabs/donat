import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import {
  CheckIcon,
  ChevronLeftIcon,
  ChevronRightIcon,
  CircleAlertIcon,
  ClockIcon,
  HourglassIcon,
  InboxIcon,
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
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import type { StatusTone } from '../stands/types';
import { McpRefusal, mcpErrorMessage } from '../data/mcp-client';
import {
  AgentEmpty,
  AgentGate,
  AgentPage,
  ArgumentChips,
  ToolName,
  formatWhen,
  useMcpClient,
  useToolCall,
} from './agent';
import { notify } from './notify';
import { PageHeader } from './page';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';

/**
 * Calls an agent asked for that wait for a second person.
 *
 * The approver's inbox follows the table block (table-1): a bordered table
 * with a muted header, the call, who asked, why it waits, until when, and the
 * two decisions on the row, with a pager that follows the engine's cursor.
 * Rejecting asks for the reason in the dialog block (dialog-1), because the
 * engine shows it to the person who asked. The requester's own list follows
 * the activity list block (list-2): one entry per request, grouped by day,
 * with what became of it as a status badge and a rejection's reason quoted.
 * When there is nothing, the empty-section block (empty-section-2) says what
 * will appear.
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

/** What became of a request, as the person who asked reads it. */
export const STATUS: Record<MyCall['status'], { label: string; tone: StatusTone; icon: LucideIcon }> = {
  pending: { label: 'Waiting', tone: 'waiting', icon: HourglassIcon },
  dispatched: { label: 'Sent', tone: 'neutral', icon: SendIcon },
  executed: { label: 'Approved', tone: 'positive', icon: CheckIcon },
  rejected: { label: 'Rejected', tone: 'negative', icon: XIcon },
  failed: { label: 'Failed', tone: 'negative', icon: CircleAlertIcon },
  expired: { label: 'Expired', tone: 'neutral', icon: TimerOffIcon },
};

export function ApprovalsScreen(): ReactElement {
  return (
    <AgentGate screen="approvals" title={TITLE} description={DESCRIPTION} testId="agent-approvals">
      {(tools) => <Approvals tools={tools} />}
    </AgentGate>
  );
}

function Approvals({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const decides = tools.has('list_pending_calls');
  const asks = tools.has('list_my_calls');
  const [tab, setTab] = useState<'inbox' | 'mine'>(decides ? 'inbox' : 'mine');
  return (
    <AgentPage testId="agent-approvals">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      {decides && asks ? (
        <Tabs value={tab} onValueChange={(value) => setTab(value as 'inbox' | 'mine')}>
          <TabsList variant="line" className="w-full justify-start gap-4 rounded-none border-b">
            <TabsTrigger value="inbox" className="flex-none px-0">
              Waiting for you
            </TabsTrigger>
            <TabsTrigger value="mine" className="flex-none px-0">
              My requests
            </TabsTrigger>
          </TabsList>
        </Tabs>
      ) : null}
      {decides && (tab === 'inbox' || !asks) ? (
        <Inbox canApprove={tools.has('approve_call')} canReject={tools.has('reject_call')} />
      ) : null}
      {asks && (tab === 'mine' || !decides) ? <MyRequests /> : null}
    </AgentPage>
  );
}

/* ------------------------------------------------------------------- inbox */

/** How many of a person's own requests are asked for; `list_my_calls` has no cursor. */
const MINE_LIMIT = 100;

/** What `reject_call` keeps of a reason, in UTF-8 bytes (the engine's limit). */
const MAX_REASON_BYTES = 512;

function Inbox({ canApprove, canReject }: { canApprove: boolean; canReject: boolean }): ReactElement {
  const client = useMcpClient();
  // The cursors of the pages before this one; the last is this page's `after`.
  const [cursors, setCursors] = useState<string[]>([]);
  const after = cursors[cursors.length - 1];
  const page = useToolCall<{ calls: PendingCall[]; next: string | null }>('list_pending_calls', {
    limit: PAGE,
    ...(after ? { after } : {}),
  });
  const [busy, setBusy] = useState<string | null>(null);
  const [rejecting, setRejecting] = useState<PendingCall | null>(null);

  // A page past the first that a decision emptied, with nothing after it, is
  // a dead end: step back to the page before rather than say "try the next
  // page" beside a Next that cannot be pressed.
  const deadEnd =
    page.status === 'ready' && page.data.calls.length === 0 && !page.data.next && cursors.length > 0;
  useEffect(() => {
    if (deadEnd) setCursors((list) => list.slice(0, -1));
  }, [deadEnd]);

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
      page.reload();
    }
  };

  if (page.status === 'failed') {
    return (
      <ErrorState
        title="The calls waiting for you could not be loaded"
        description={page.message}
        action={<RetryButton onRetry={page.reload} />}
      />
    );
  }
  if (page.status !== 'ready') {
    return (
      <div className="flex flex-col gap-2 rounded-lg border p-4" aria-busy="true">
        {Array.from({ length: 3 }, (_, index) => (
          <Skeleton key={index} className="h-10 w-full" />
        ))}
      </div>
    );
  }
  const { calls, next } = page.data;
  if (calls.length === 0 && cursors.length === 0 && !next) {
    return (
      <AgentEmpty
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

  const actions = (call: PendingCall) => (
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
          onClick={() => void approve(call)}
          aria-label={`Approve ${call.tool} asked at ${formatWhen(call.requested_at)}`}
        >
          {busy === call.id ? <Spinner data-icon="inline-start" /> : null}
          Approve
        </Button>
      ) : null}
    </div>
  );

  return (
    <div className="flex flex-col gap-4">
      <div className="hidden overflow-hidden rounded-lg border md:block">
        <Table data-testid="approvals-inbox">
          <TableHeader className="bg-muted/40">
            <TableRow className="hover:bg-transparent">
              <TableHead className="w-[34%] pl-3">Call</TableHead>
              <TableHead className="w-40">Asked by</TableHead>
              <TableHead className="hidden lg:table-cell">Why it waits</TableHead>
              <TableHead className="w-36">Waits until</TableHead>
              <TableHead className="w-44 pr-3">
                <span className="sr-only">Decide</span>
              </TableHead>
            </TableRow>
          </TableHeader>
          <TableBody>
            {calls.length === 0 ? (
              <TableRow className="hover:bg-transparent">
                <TableCell colSpan={5} className="h-24 text-center whitespace-normal text-muted-foreground">
                  Nothing on this page can still be made as it was asked. Try the next page.
                </TableCell>
              </TableRow>
            ) : (
              calls.map((call) => (
                <TableRow key={call.id}>
                  <TableCell className="pl-3 whitespace-normal">
                    <div className="flex min-w-0 flex-col gap-1.5">
                      <span>
                        <ToolName name={call.tool} />
                      </span>
                      <ArgumentChips args={call.arguments} />
                      <Reason reason={call.reason} />
                    </div>
                  </TableCell>
                  <TableCell>
                    <Requester who={call.requested_by} at={call.requested_at} />
                  </TableCell>
                  <TableCell className="hidden whitespace-normal text-muted-foreground lg:table-cell">
                    {call.condition ?? 'The deployment supervises this tool.'}
                  </TableCell>
                  <TableCell className="text-muted-foreground tabular-nums">{formatWhen(call.expires_at)}</TableCell>
                  <TableCell className="pr-3">{actions(call)}</TableCell>
                </TableRow>
              ))
            )}
          </TableBody>
        </Table>
      </div>

      <ul className="divide-y rounded-lg border md:hidden" data-testid="approvals-inbox-list">
        {calls.map((call) => (
          <li key={call.id} className="flex flex-col gap-3 p-3">
            <div className="flex items-start justify-between gap-3">
              <ToolName name={call.tool} />
              <span className="text-xs text-muted-foreground tabular-nums">until {formatWhen(call.expires_at)}</span>
            </div>
            <ArgumentChips args={call.arguments} />
            <Reason reason={call.reason} />
            {call.condition ? <p className="text-sm text-pretty text-muted-foreground">{call.condition}</p> : null}
            <div className="flex items-center justify-between gap-3">
              <Requester who={call.requested_by} at={call.requested_at} />
              {actions(call)}
            </div>
          </li>
        ))}
      </ul>

      <div className="flex flex-wrap items-center justify-between gap-3">
        <p className="text-sm text-muted-foreground tabular-nums">
          {calls.length} waiting {cursors.length ? `on page ${cursors.length + 1}` : 'on this page'}
        </p>
        <div className="flex gap-1.5">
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
            disabled={!next}
            onClick={() => next && setCursors((list) => [...list, next])}
          >
            <ChevronRightIcon />
          </Button>
        </div>
      </div>

      <RejectDialog
        call={rejecting}
        onClose={() => setRejecting(null)}
        onRejected={() => {
          setRejecting(null);
          page.reload();
        }}
      />
    </div>
  );
}

function Requester({ who, at }: { who: { role: string; subject: string }; at: string }): ReactElement {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="text-sm font-medium">{who.role}</span>
      <span className="truncate text-xs text-muted-foreground" title={who.subject}>
        <span className="font-mono">{who.subject.slice(0, 8)}</span> · {formatWhen(at)}
      </span>
    </div>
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
  onRejected: () => void;
}): ReactElement {
  const client = useMcpClient();
  const [reason, setReason] = useState('');
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);

  const close = () => {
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
      onRejected();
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
          {call ? (
            <div className="flex flex-col gap-2 rounded-lg border bg-background px-3 py-2.5">
              <span className="flex items-center justify-between gap-2">
                <ToolName name={call.tool} />
                <span className="text-xs text-muted-foreground">asked by {call.requested_by.role}</span>
              </span>
              <ArgumentChips args={call.arguments} />
            </div>
          ) : null}
          <Field data-invalid={error ? true : undefined}>
            <FieldLabel htmlFor="reject-reason">Reason</FieldLabel>
            <Input
              id="reject-reason"
              data-testid="reject-reason"
              autoComplete="off"
              maxLength={MAX_REASON_BYTES}
              value={reason}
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
            <Button type="button" variant="outline" onClick={close}>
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

/** The day a request is listed under: Today, Yesterday, or the date. */
export function dayLabel(iso: string, now: Date = new Date()): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const day = (date: Date) => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
  const days = Math.round((day(now) - day(at)) / 86_400_000);
  if (days === 0) return 'Today';
  if (days === 1) return 'Yesterday';
  return at.toLocaleDateString('en-US', { weekday: 'long', month: 'short', day: 'numeric' });
}

/** What a failure or a result carries, in one line. */
function said(value: unknown): string {
  if (typeof value === 'string') return value;
  if (value && typeof value === 'object' && 'message' in value && typeof value.message === 'string') {
    return value.message;
  }
  return JSON.stringify(value);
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
      <div className="flex flex-col gap-4" aria-busy="true">
        {Array.from({ length: 3 }, (_, index) => (
          <Skeleton key={index} className="h-14 w-full" />
        ))}
      </div>
    );
  }
  const calls = mine.data.calls;
  if (calls.length === 0) {
    return (
      <AgentEmpty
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
  const visible = calls.filter((call) => filter === 'all' || call.status === filter);
  const groups: { label: string; items: MyCall[] }[] = [];
  for (const call of visible) {
    const label = dayLabel(call.requested_at);
    const group = groups.find((entry) => entry.label === label);
    if (group) group.items.push(call);
    else groups.push({ label, items: [call] });
  }

  return (
    <section aria-labelledby="approvals-mine" className="flex flex-col gap-6" data-testid="approvals-mine">
      <div className="flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between">
        <div className="flex flex-col gap-1">
          <h2 id="approvals-mine" className="mb-0 heading-sm">
            My requests
          </h2>
          <p className="text-sm text-pretty text-muted-foreground">
            {calls.length >= MINE_LIMIT
              ? `Your latest ${MINE_LIMIT}, newest first. Older requests are not shown here.`
              : 'Newest first. Only your own requests are listed.'}
          </p>
        </div>
        <Tabs value={filter} onValueChange={(value) => setFilter(value as 'all' | MyCall['status'])}>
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
      </div>

      {groups.map((group) => (
        <section key={group.label} aria-label={group.label} className="flex flex-col gap-1">
          <h3 className="mb-3 text-xs text-muted-foreground heading-xs">{group.label}</h3>
          <ol className="flex flex-col">
            {group.items.map((call, index) => {
              const status = STATUS[call.status] ?? STATUS.pending;
              const Icon = status.icon;
              const last = index === group.items.length - 1;
              return (
                <li key={call.id} className="relative flex gap-3 pb-6 last:pb-2" data-testid="approvals-mine-item">
                  {!last ? (
                    <span aria-hidden="true" className="absolute top-10 bottom-1 left-4 w-px -translate-x-1/2 bg-border" />
                  ) : null}
                  <span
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
                        <StatusBadge label={status.label} tone={status.tone} />
                      </p>
                      <time className="shrink-0 text-xs text-muted-foreground tabular-nums">{formatWhen(call.requested_at)}</time>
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
    </section>
  );
}

/**
 * Why the person asked, as they said it when their client asked them to
 * confirm the call (spec 017). It is what their client sent, shown as data:
 * a client that answers for its user could have written it.
 */
function Reason({ reason }: { reason?: string }): ReactElement | null {
  if (!reason) return null;
  return (
    <p className="text-sm text-pretty whitespace-pre-line" data-testid="approval-reason">
      <span className="text-muted-foreground">Reason: </span>
      {reason}
    </p>
  );
}

function Outcome({ call }: { call: MyCall }): ReactElement | null {
  const by = call.decided_by?.role;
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
    return <p className="text-xs text-muted-foreground">Waits for a decision until {formatWhen(call.expires_at)}.</p>;
  }
  if (call.status === 'dispatched') {
    // Approved and sent to a company MCP server, with no answer recorded: it
    // will not be sent again (at most once).
    return (
      <p className="text-xs text-pretty text-muted-foreground" data-testid="approval-dispatched">
        Approved{by ? ` by ${by}` : ''} and sent; no answer was recorded, and it will not be sent again.
      </p>
    );
  }
  if (call.status === 'rejected') {
    return (
      <div className="rounded-lg border bg-muted/30 px-3.5 py-3 text-sm leading-relaxed text-pretty">
        <span className="text-muted-foreground">Rejected{by ? ` by ${by}` : ''}: </span>
        {call.rejection}
      </div>
    );
  }
  if (call.status === 'failed') {
    return (
      <div className="rounded-lg border border-destructive/30 bg-destructive/5 px-3.5 py-3 text-sm leading-relaxed text-pretty dark:bg-destructive/10">
        <span className="font-medium text-destructive">Approved{by ? ` by ${by}` : ''}, and refused when it ran: </span>
        {call.error ? said(call.error) : 'the engine gave no reason.'}
      </div>
    );
  }
  if (call.status === 'expired') {
    return <p className="text-xs text-muted-foreground">Nobody decided before {formatWhen(call.expires_at)}; it was not made.</p>;
  }
  const returned = returnedOf(call.result);
  return (
    <div className="flex flex-col gap-2">
      <p className="text-xs text-muted-foreground">
        Approved{by ? ` by ${by}` : ''} {call.decided_at ? formatWhen(call.decided_at) : ''} and made once, as you.
      </p>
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
