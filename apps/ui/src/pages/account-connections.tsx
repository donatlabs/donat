import {
  Fragment,
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type FormEvent,
  type ReactElement,
  type ReactNode,
  type Ref,
} from 'react';
import {
  AppWindowIcon,
  CheckIcon,
  ClockIcon,
  CopyIcon,
  KeyRoundIcon,
  MoreHorizontalIcon,
  PlusIcon,
  RefreshCwIcon,
  TriangleAlertIcon,
  XIcon,
  type LucideIcon,
} from 'lucide-react';
import { Alert, AlertAction, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockTitle,
} from '@/components/ui/code-block';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { Spinner } from '@/components/ui/spinner';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { FormError } from '../components/auth-card';
import { MCP_PATH } from '../data/mcp-client';
import { GRAPHQL_URL } from '../env';
import {
  DEFAULT_KEY_DAYS,
  KEY_LIFETIMES,
  ROTATION_GRACE,
  createKey,
  endApplication,
  listApplications,
  listKeys,
  revokeKey,
  rotateKey,
  type AccessKey,
  type ConnectedApplication,
  type IssuedKey,
} from '../auth/account-api';
import { expiresInLabel, keyCounts, keyEnded, keyStatus, type KeyStatus } from '../auth/key-status';
import { LoginRefusal, explainFailure } from '../auth/login-api';
import { ConfirmDialog } from '../panel/confirm';
import { formatRelative, formatWhen, toDate } from '../panel/format';
import { IdValue } from '../panel/ids';
import { FactList, Inspector, InspectorLayout, useInspectorItem } from '../panel/inspector';
import { notify } from '../panel/notify';
import { SectionCard } from '../panel/page';
import { StatusBadge } from '../panel/presentation';
import { When } from '../panel/when';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): account-1's section cards and list rows; settings-9's "…" row menu (DropdownMenu, a destructive item after a separator); settings-8's access keys — counts in the card description, "Expires in N days" / "Expired" badges, ended rows muted, the new key in a bordered copy field with a check; settings-11's tabs over a code block with its copy button, for the snippets that connect an AI client; agent-8's inspector for one key, with list-2's vertical timeline for its lifecycle; dialog-1's destructive panel (ConfirmDialog) for ending and revoking.

/**
 * The account's connections beyond this browser, as two section cards of the
 * account page: the applications the person let act as them, and the access
 * keys they issued for programs. Each row says what it is and when it was
 * last used; ending one always asks first.
 */

/* -------------------------------------------------------------- shared rows */

/**
 * One row of a section card's list — account-1's list row: an icon tile, a
 * title with its badge, a muted line, and the row's actions on the right. An
 * `ended` row is drawn muted (settings-8's revoked key).
 */
export function ListRow({
  icon: Icon,
  title,
  badge,
  meta,
  actions,
  ended = false,
  children,
  testId,
}: {
  icon: LucideIcon;
  title: ReactNode;
  badge?: ReactNode;
  meta?: ReactNode;
  actions?: ReactNode;
  ended?: boolean;
  children?: ReactNode;
  testId?: string;
}): ReactElement {
  return (
    <li className={cn('flex items-center gap-3 px-4 py-3.5', ended && 'bg-muted/30')} data-testid={testId}>
      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground">
        <Icon className="size-4" aria-hidden="true" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <h3 className={cn('mb-0 text-sm heading-xs break-all', ended && 'text-muted-foreground')}>{title}</h3>
          {badge}
        </div>
        {meta ? <p className="text-sm text-pretty text-muted-foreground">{meta}</p> : null}
        {children}
      </div>
      {actions ? <div className="flex shrink-0 items-center gap-1">{actions}</div> : null}
    </li>
  );
}

/** A row's menu: settings-9's ghost "…" with its items, a destructive one last. */
function RowActions({
  label,
  items,
  testId,
}: {
  label: string;
  items: { label: string; onSelect: () => void; destructive?: boolean; testId?: string }[];
  testId?: string;
}): ReactElement {
  return (
    <DropdownMenu>
      <DropdownMenuTrigger render={<Button variant="ghost" size="icon-sm" aria-label={label} data-testid={testId} />}>
        <MoreHorizontalIcon />
      </DropdownMenuTrigger>
      <DropdownMenuContent align="end" className="w-40">
        {items.map((item, index) => (
          <Fragment key={item.label}>
            {item.destructive && index > 0 ? <DropdownMenuSeparator /> : null}
            <DropdownMenuItem
              variant={item.destructive ? 'destructive' : 'default'}
              onClick={item.onSelect}
              data-testid={item.testId}
            >
              {item.label}
            </DropdownMenuItem>
          </Fragment>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

/** A list that could not be read: said in the card, with the way to read it again. */
function ListError({ message, onRetry, testId }: { message: string; onRetry: () => void; testId: string }): ReactElement {
  return (
    <div className="px-4 py-4">
      <Alert variant="destructive">
        <AlertDescription data-testid={testId}>{message}</AlertDescription>
        <AlertAction>
          <Button variant="outline" size="sm" onClick={onRetry}>
            Try again
          </Button>
        </AlertAction>
      </Alert>
    </div>
  );
}

function Empty({ children }: { children: string }): ReactElement {
  return <p className="px-4 py-5 text-sm text-muted-foreground">{children}</p>;
}

function Loading(): ReactElement {
  return (
    <div className="flex flex-col gap-3 px-4 py-4" aria-busy="true">
      <Skeleton className="h-9 w-full" />
      <Skeleton className="h-9 w-2/3" />
    </div>
  );
}

/** Whether `used` is meaningfully later than `since` (more than a minute). */
function usedSince(since: string | null, used: string | null): boolean {
  if (!used) return false;
  if (!since) return true;
  return new Date(used).getTime() - new Date(since).getTime() > 60_000;
}

/** A refusal that says the row is already gone (ended or revoked elsewhere). */
function alreadyGone(cause: unknown, code: string): boolean {
  return cause instanceof LoginRefusal && cause.code === code;
}

function lastUsed(at: string | null): ReactNode {
  return at ? (
    <>
      last used <When value={at} style="relative" />
    </>
  ) : (
    'never used yet'
  );
}

/** A row's muted line: its parts, the empty ones left out, between middots. */
function metaLine(parts: ReactNode[]): ReactNode {
  return parts
    .filter((part) => part !== null && part !== undefined && part !== false && part !== '')
    .map((part, index) => (
      <Fragment key={index}>
        {index > 0 ? ' · ' : null}
        {part}
      </Fragment>
    ));
}

/* -------------------------------------------------------------- applications */

export function ConnectedApplicationsCard({
  onLoaded,
}: {
  /** The rows each time they are read: the account page counts them. */
  onLoaded?: (rows: ConnectedApplication[] | null) => void;
} = {}): ReactElement {
  const [rows, setRows] = useState<ConnectedApplication[] | null>(null);
  const [error, setError] = useState('');
  const [ending, setEnding] = useState<ConnectedApplication | null>(null);
  const loaded = useRef(onLoaded);
  loaded.current = onLoaded;

  const load = useCallback(async () => {
    setError('');
    try {
      const answer = await listApplications();
      setRows(answer);
      loaded.current?.(answer);
    } catch (cause: unknown) {
      setError(explainFailure(cause));
      setRows([]);
      loaded.current?.(null);
    }
  }, []);
  useEffect(() => {
    void load();
  }, [load]);

  const end = async () => {
    if (!ending) return;
    try {
      await endApplication(ending.id);
      notify.success(`${ending.clientName} is no longer connected`);
    } catch (cause: unknown) {
      // Ended elsewhere already: the row on screen is what is out of date.
      if (!alreadyGone(cause, 'application_not_found')) throw new Error(explainFailure(cause));
      notify.info(explainFailure(cause));
    }
    await load();
  };

  return (
    <SectionCard
      id="applications"
      flush
      title="Connected applications"
      description="Applications you let act as you, such as an AI assistant. Ending one signs it out on its next request."
    >
      {error ? (
        <ListError message={error} onRetry={() => void load()} testId="applications-error" />
      ) : rows === null ? (
        <Loading />
      ) : rows.length === 0 ? (
        <Empty>No application is connected. When you allow one, it is listed here.</Empty>
      ) : (
        <ul className="divide-y" data-testid="applications">
          {rows.map((app) => (
            <ListRow
              key={app.id}
              testId="application"
              icon={AppWindowIcon}
              title={app.clientName}
              meta={metaLine([
                app.redirectAddress ? `answers go to ${app.redirectAddress}` : null,
                app.connectedAt ? (
                  <>
                    connected <When value={app.connectedAt} />
                  </>
                ) : null,
                // The engine starts `last_used_at` at the connection's own time.
                usedSince(app.connectedAt, app.lastUsedAt) ? lastUsed(app.lastUsedAt) : 'not used since',
              ])}
              actions={
                <Button
                  variant="ghost"
                  size="sm"
                  className="-mr-2 text-destructive hover:bg-destructive/10 hover:text-destructive"
                  aria-label={`End ${app.clientName}`}
                  onClick={() => setEnding(app)}
                >
                  End
                </Button>
              }
            />
          ))}
        </ul>
      )}
      <ConfirmDialog
        open={ending !== null}
        onOpenChange={(open) => !open && setEnding(null)}
        title="End the connection?"
        description={
          <>
            <span className="font-medium break-words text-foreground">{ending?.clientName}</span> stops acting as
            you on its next request. To use it again you allow it again.
          </>
        }
        actionLabel="End connection"
        pendingLabel="Ending…"
        onConfirm={end}
        testId="application-end"
      />
    </SectionCard>
  );
}

/* ------------------------------------------------------------------ keys */

/**
 * A value to copy whole, in settings-8's bordered field: read-only, selected
 * on focus, and a copy button inside it that turns into a check. The copy is
 * also announced (`aria-live`), for whoever cannot see the icon change.
 */
function CopyField({
  label,
  value,
  testId,
  copyTestId,
  buttonRef,
  onCopied,
}: {
  label: string;
  value: string;
  testId?: string;
  copyTestId?: string;
  buttonRef?: Ref<HTMLButtonElement>;
  onCopied?: () => void;
}): ReactElement {
  const id = useId();
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  return (
    <Field>
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      <InputGroup>
        <InputGroupInput
          id={id}
          readOnly
          value={value}
          spellCheck={false}
          className="font-mono text-xs"
          data-testid={testId}
          onFocus={(event) => event.currentTarget.select()}
        />
        <InputGroupAddon align="inline-end">
          <InputGroupButton
            ref={buttonRef}
            size="icon-xs"
            aria-label={copied ? `${label} copied` : `Copy ${label.toLowerCase()}`}
            data-testid={copyTestId}
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(value);
                setCopied(true);
                onCopied?.();
                clearTimeout(timer.current);
                timer.current = setTimeout(() => setCopied(false), 2000);
              } catch {
                notify.info(`Select the ${label.toLowerCase()} and copy it`);
              }
            }}
          >
            {copied ? <CheckIcon /> : <CopyIcon />}
          </InputGroupButton>
        </InputGroupAddon>
      </InputGroup>
      <span className="sr-only" aria-live="polite">
        {copied ? `${label} copied.` : ''}
      </span>
    </Field>
  );
}

/** This deployment's own addresses, as a program outside the browser reaches them. */
function addresses(): { graphql: string; mcp: string } {
  const origin = window.location.origin;
  return { graphql: new URL(GRAPHQL_URL, origin).href, mcp: new URL(MCP_PATH, origin).href };
}

/** A key's name as a client names a server: "Nightly report" → `nightly-report`. */
export function clientName(name: string): string {
  const slug = name
    .normalize('NFKD')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return slug || 'donat';
}

/** Ready-to-paste ways to connect an AI client (or a shell) with a key, each with its own words. */
export function clientSnippets(
  issued: Pick<IssuedKey, 'name' | 'key'>,
  { graphql, mcp }: { graphql: string; mcp: string },
): { id: string; label: string; title: string; text: string }[] {
  const name = clientName(issued.name);
  const bearer = `Bearer ${issued.key}`;
  return [
    {
      id: 'claude-code',
      label: 'Claude Code',
      title: 'Run in a terminal',
      text: `claude mcp add --transport http ${name} ${mcp} --header "Authorization: ${bearer}"`,
    },
    {
      id: 'json',
      label: 'JSON config',
      title: 'Add to the client’s MCP servers',
      text: JSON.stringify({ mcpServers: { [name]: { type: 'http', url: mcp, headers: { Authorization: bearer } } } }, null, 2),
    },
    {
      id: 'curl',
      label: 'curl',
      title: 'One GraphQL request',
      text: `curl ${graphql} -H "Authorization: ${bearer}" -H "Content-Type: application/json" -d '{"query":"{ __typename }"}'`,
    },
  ];
}

/**
 * settings-11's tabs over a code block: one ready-to-paste block per client,
 * each with its copy button. Each holds the key, so copying one counts as
 * keeping it.
 */
function ConnectClient({
  issued,
  where,
  onCopied,
}: {
  issued: IssuedKey;
  where: { graphql: string; mcp: string };
  onCopied: () => void;
}): ReactElement {
  const snippets = clientSnippets(issued, where);
  const [shown, setShown] = useState(snippets[0]!.id);
  const snippet = snippets.find((entry) => entry.id === shown) ?? snippets[0]!;
  return (
    <div className="flex min-w-0 flex-col gap-3" data-testid="key-clients">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <p className="text-sm font-medium text-foreground">Connect an AI client</p>
        <Tabs value={shown} onValueChange={(value) => setShown(String(value))}>
          <TabsList aria-label="Client">
            {snippets.map((entry) => (
              <TabsTrigger key={entry.id} value={entry.id} className="px-2.5" data-testid={`key-client-${entry.id}`}>
                {entry.label}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      </div>
      <CodeBlock size="sm" className="bg-background">
        <CodeBlockHeader>
          <CodeBlockTitle>{snippet.title}</CodeBlockTitle>
          <CodeBlockActions>
            <CodeBlockCopyButton value={snippet.text} onClick={onCopied} data-testid="key-client-copy" />
          </CodeBlockActions>
        </CodeBlockHeader>
        <CodeBlockContent wrap data-testid="key-client-snippet">
          {snippet.text}
        </CodeBlockContent>
      </CodeBlock>
    </div>
  );
}

/**
 * The value of a key just issued, said once, with what a program does with
 * it: the header it sends, and the two addresses it sends it to.
 *
 * Nothing closes this but Done, and Done asks first when nothing was copied:
 * the key goes on working whether or not anybody kept it, and nobody can show
 * it again.
 */
function IssuedValue({
  issued,
  copied,
  onCopied,
  asking,
  onAsk,
  onDone,
}: {
  issued: IssuedKey;
  copied: boolean;
  onCopied: () => void;
  asking: boolean;
  onAsk: (asking: boolean) => void;
  onDone: () => void;
}): ReactElement {
  const copyRef = useRef<HTMLButtonElement>(null);
  const backRef = useRef<HTMLButtonElement>(null);
  const { graphql, mcp } = addresses();
  // Focus starts where the one thing to do is: copying the key.
  useEffect(() => {
    copyRef.current?.focus();
  }, []);
  useEffect(() => {
    if (asking) backRef.current?.focus();
  }, [asking]);
  return (
    <>
      <CopyField
        label="Key"
        value={issued.key}
        testId="key-value"
        copyTestId="key-copy"
        buttonRef={copyRef}
        onCopied={onCopied}
      />
      <FieldGroup className="gap-3 rounded-lg border bg-muted/40 p-3">
        <p className="text-sm font-medium text-foreground">How a program uses it</p>
        <CopyField label="Request header" value={`Authorization: Bearer ${issued.key}`} testId="key-header" onCopied={onCopied} />
        <CopyField label="GraphQL address" value={graphql} testId="key-graphql" />
        <CopyField label="MCP address" value={mcp} testId="key-mcp" />
      </FieldGroup>
      <ConnectClient issued={issued} where={{ graphql, mcp }} onCopied={onCopied} />
      {asking ? (
        <div
          role="group"
          aria-labelledby="key-close-question"
          className="flex gap-3 rounded-lg border border-destructive/30 bg-destructive/5 p-3"
          data-testid="key-close-question"
        >
          <TriangleAlertIcon className="mt-0.5 size-4 shrink-0 text-destructive" aria-hidden="true" />
          <div className="flex flex-col gap-0.5">
            <p id="key-close-question" className="text-sm font-medium text-foreground">
              Close without copying?
            </p>
            <p className="text-sm text-pretty text-muted-foreground">
              The key keeps working until you revoke it, and nobody can show it again.
            </p>
          </div>
        </div>
      ) : null}
      <DialogFooter>
        {asking ? (
          <>
            <Button ref={backRef} type="button" variant="outline" onClick={() => onAsk(false)} data-testid="key-keep-open">
              Go back
            </Button>
            <Button type="button" variant="destructive" onClick={onDone} data-testid="key-close-anyway">
              Close without copying
            </Button>
          </>
        ) : (
          <Button type="button" onClick={() => (copied ? onDone() : onAsk(true))} data-testid="key-done">
            Done
          </Button>
        )}
      </DialogFooter>
    </>
  );
}

/** Marks the history entry `useLeaveGuard` pushes in front of the page's own. */
const LEAVE_GUARD = 'donatLeaveGuard';

function guarded(state: unknown): boolean {
  return typeof state === 'object' && state !== null && (state as Record<string, unknown>)[LEAVE_GUARD] === true;
}

/**
 * While `active`, leaving the page asks first: closing the tab or reloading
 * gets the browser's own question (`beforeunload`), and the browser's Back
 * calls `onLeave` instead of leaving.
 *
 * The panel runs on `<BrowserRouter>`, which has no `useBlocker`, so Back is
 * held the old way: an entry for the same address is pushed in front of the
 * page's own, and when Back pops it the router sees the address it already
 * shows (nothing unmounts), `onLeave` asks, and the entry goes back in front
 * so the next Back is held too. A pop that lands on another such entry (one
 * left behind by StrictMode's mount, unmount, mount) is not a leave. When the
 * guard ends while its entry is still the current one, the entry is popped,
 * so it leaves nothing behind in the history to step through.
 */
function useLeaveGuard(active: boolean, onLeave: () => void): void {
  const leave = useRef(onLeave);
  leave.current = onLeave;
  useEffect(() => {
    if (!active) return;
    const hold = () => {
      const state = window.history.state as Record<string, unknown> | null;
      window.history.pushState({ ...(state ?? {}), [LEAVE_GUARD]: true }, '');
    };
    const onPop = (event: PopStateEvent) => {
      if (guarded(event.state)) return;
      hold();
      leave.current();
    };
    const onUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      // Older browsers ask only when a return value is set.
      event.returnValue = '';
    };
    hold();
    window.addEventListener('popstate', onPop);
    window.addEventListener('beforeunload', onUnload);
    return () => {
      window.removeEventListener('popstate', onPop);
      window.removeEventListener('beforeunload', onUnload);
      if (guarded(window.history.state)) window.history.back();
    };
  }, [active]);
}

/**
 * The dialog a key is issued in, new or replacing another. While a value is on
 * screen it has no close button, a click outside does nothing, and Escape asks
 * the same question Done asks before anything was copied. Until it is copied,
 * the browser's Back asks that question too, and reloading or closing the tab
 * gets the browser's own.
 */
function KeyDialog({
  open,
  issued,
  busy,
  onClose,
  icon: Icon,
  title,
  description,
  testId,
  children,
}: {
  open: boolean;
  issued: IssuedKey | null;
  busy: boolean;
  onClose: () => void;
  icon: LucideIcon;
  title: string;
  description: ReactNode;
  testId: string;
  /** The form, while nothing is issued yet. */
  children: ReactNode;
}): ReactElement {
  const [copied, setCopied] = useState(false);
  const [asking, setAsking] = useState(false);

  const close = () => {
    setCopied(false);
    setAsking(false);
    onClose();
  };

  useLeaveGuard(open && issued !== null && !copied, () => setAsking(true));

  return (
    <Dialog
      open={open}
      disablePointerDismissal={issued !== null}
      onOpenChange={(next) => {
        if (next || busy) return;
        if (issued === null) close();
        // The value is on screen: only Done closes it, and only once it was kept.
        else if (!copied) setAsking(true);
      }}
    >
      <DialogContent
        className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-lg"
        showCloseButton={issued === null}
        data-testid={testId}
      >
        <DialogHeader className="gap-2">
          <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
            <Icon className="size-5" aria-hidden="true" />
          </span>
          <DialogTitle className={cn('mb-0 leading-none heading-xs', issued === null && 'pr-8')}>{title}</DialogTitle>
          <DialogDescription className="text-pretty">{description}</DialogDescription>
        </DialogHeader>
        {issued ? (
          <IssuedValue
            issued={issued}
            copied={copied}
            onCopied={() => {
              setCopied(true);
              setAsking(false);
            }}
            asking={asking}
            onAsk={setAsking}
            onDone={close}
          />
        ) : (
          children
        )}
      </DialogContent>
    </Dialog>
  );
}

/** "Works until Mar 1" — the moment `days` from now, as the key list will show it. */
function worksUntil(days: number, now: number = Date.now()): string {
  return formatWhen(new Date(now + days * 86_400_000), 'date');
}

function NewKeyDialog({
  open,
  onClose,
  onIssued,
}: {
  open: boolean;
  onClose: () => void;
  onIssued: () => void;
}): ReactElement {
  const [name, setName] = useState('');
  const [days, setDays] = useState(String(DEFAULT_KEY_DAYS));
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState<IssuedKey | null>(null);

  const close = () => {
    setName('');
    setDays(String(DEFAULT_KEY_DAYS));
    setError('');
    setIssued(null);
    onClose();
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      setIssued(await createKey({ name: name.trim(), expiresInDays: Number(days) }));
      onIssued();
    } catch (cause: unknown) {
      setError(explainFailure(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <KeyDialog
      open={open}
      issued={issued}
      busy={busy}
      onClose={close}
      icon={KeyRoundIcon}
      testId="key-dialog"
      title={issued ? 'Copy your new key now' : 'New access key'}
      description={
        issued
          ? `“${issued.name}” works until ${formatWhen(issued.expiresAt)}. This is the only time it is shown; if it is lost, issue a new one.`
          : 'A key lets a program with no browser act as you: a script, a scheduled job, a server. It can do what you can do here.'
      }
    >
      <form onSubmit={(event) => void submit(event)} noValidate className="grid gap-4">
        <FieldGroup className="gap-4">
          <Field>
            <FieldLabel htmlFor="key-name">Name</FieldLabel>
            <Input
              id="key-name"
              data-testid="key-name"
              placeholder="Nightly report"
              value={name}
              onChange={(event) => {
                setName(event.target.value);
                setError('');
              }}
            />
            <FieldDescription>What uses it, so you know which one to end.</FieldDescription>
          </Field>
          <Field>
            <FieldLabel htmlFor="key-lifetime">Works for</FieldLabel>
            <Select
              value={days}
              onValueChange={(value) => setDays(String(value))}
              items={KEY_LIFETIMES.map((d) => ({ value: String(d), label: `${d} days` }))}
            >
              <SelectTrigger id="key-lifetime" className="w-full" data-testid="key-lifetime">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                {KEY_LIFETIMES.map((d) => (
                  <SelectItem key={d} value={String(d)}>
                    {d} days
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <FieldDescription data-testid="key-works-until">Works until {worksUntil(Number(days))}.</FieldDescription>
          </Field>
        </FieldGroup>
        <FormError testId="key-error">{error}</FormError>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={close} disabled={busy}>
            Cancel
          </Button>
          <Button type="submit" disabled={busy || !name.trim()} data-testid="key-create">
            {busy ? <Spinner data-icon="inline-start" /> : null}
            {busy ? 'Creating…' : 'Create key'}
          </Button>
        </DialogFooter>
      </form>
    </KeyDialog>
  );
}

/** When a key replaced now with `seconds` of grace stops: "now", or the moment. */
function stopsAt(seconds: number, now: number = Date.now()): string {
  return seconds === 0 ? 'as soon as the new one is made' : formatWhen(new Date(now + seconds * 1000));
}

function RotateKeyDialog({
  target,
  onClose,
  onRotated,
}: {
  target: AccessKey | null;
  onClose: () => void;
  onRotated: () => void;
}): ReactElement {
  const [grace, setGrace] = useState(String(ROTATION_GRACE[2].seconds));
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState<IssuedKey | null>(null);
  // Said after the replacement is made, from the moment it was made.
  const [oldStops, setOldStops] = useState('');

  const close = () => {
    setGrace(String(ROTATION_GRACE[2].seconds));
    setError('');
    setIssued(null);
    onClose();
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!target) return;
    setError('');
    setBusy(true);
    try {
      const seconds = Number(grace);
      const replacement = await rotateKey(target.id, seconds);
      setOldStops(seconds === 0 ? 'has stopped working' : `stops working ${stopsAt(seconds)}`);
      setIssued(replacement);
      onRotated();
    } catch (cause: unknown) {
      setError(explainFailure(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <KeyDialog
      open={target !== null}
      issued={issued}
      busy={busy}
      onClose={close}
      icon={RefreshCwIcon}
      testId="key-rotate-dialog"
      title={issued ? 'Copy the replacement now' : 'Replace this key'}
      description={
        issued
          ? `Give this one to the program; it works until ${formatWhen(issued.expiresAt)}. The old one ${oldStops}.`
          : `A new key for “${target?.name ?? ''}”. The old one can go on working for a while, so the program can switch without a gap.`
      }
    >
      <form onSubmit={(event) => void submit(event)} noValidate className="grid gap-4">
        <Field>
          <FieldLabel htmlFor="key-grace">The old key keeps working</FieldLabel>
          <Select
            value={grace}
            onValueChange={(value) => setGrace(String(value))}
            items={ROTATION_GRACE.map((g) => ({ value: String(g.seconds), label: g.label }))}
          >
            <SelectTrigger id="key-grace" className="w-full" data-testid="key-grace">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              {ROTATION_GRACE.map((g) => (
                <SelectItem key={g.seconds} value={String(g.seconds)}>
                  {g.label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
          <FieldDescription data-testid="key-grace-until">
            The old key stops {stopsAt(Number(grace))}.
          </FieldDescription>
        </Field>
        <FormError testId="key-rotate-error">{error}</FormError>
        <DialogFooter>
          <Button type="button" variant="outline" onClick={close} disabled={busy}>
            Cancel
          </Button>
          <Button type="submit" disabled={busy} data-testid="key-rotate-confirm">
            {busy ? <Spinner data-icon="inline-start" /> : null}
            {busy ? 'Replacing…' : 'Replace key'}
          </Button>
        </DialogFooter>
      </form>
    </KeyDialog>
  );
}

/** settings-8's expiry column, as a badge beside the key's name. */
function KeyBadge({ status, expiresAt }: { status: KeyStatus; expiresAt: string | null }): ReactElement {
  switch (status.kind) {
    case 'revoked':
      return (
        <Badge variant="outline" className="text-muted-foreground">
          <XIcon />
          Revoked
        </Badge>
      );
    case 'expired':
      return (
        <Badge variant="destructive">
          <ClockIcon />
          Expired
        </Badge>
      );
    case 'ending':
      return <StatusBadge label={`Stops ${formatWhen(status.at)}`} tone="waiting" />;
    case 'expiring':
      return (
        <Badge variant="outline" className="tabular-nums" title={formatWhen(expiresAt)}>
          <ClockIcon />
          {expiresInLabel(status.days)}
        </Badge>
      );
    default:
      return <StatusBadge label="Active" tone="positive" />;
  }
}

/** Under this many days to go, the lifecycle flags a key's expiry as soon. */
const SOON_DAYS = 7;

interface LifecycleStep {
  key: string;
  label: string;
  at: string | null;
  /** Said instead of a moment ("Never used yet"). */
  none?: string;
  flag?: { label: string; tone: 'waiting' | 'negative' };
}

/**
 * A key's life in the order it happens, from the fields the engine keeps:
 * made, last used, revoked or — a replaced key — stops, and expires. A
 * moment still to come is the future, drawn hollow; an expiry less than a
 * week away is flagged "soon", one gone "expired".
 */
export function keyLifecycle(key: AccessKey, now: number = Date.now()): LifecycleStep[] {
  const time = (value: string | null) => (value ? new Date(value).getTime() : Number.NaN);
  const steps: LifecycleStep[] = [{ key: 'created', label: 'Created', at: key.createdAt }];
  if (key.lastUsedAt) steps.push({ key: 'used', label: 'Last used', at: key.lastUsedAt });
  if (key.revokeAt) {
    steps.push({ key: 'revoked', label: time(key.revokeAt) > now ? 'Stops (replaced)' : 'Revoked', at: key.revokeAt });
  }
  const expires = time(key.expiresAt);
  steps.push({
    key: 'expires',
    label: expires > now ? 'Expires' : 'Expired',
    at: key.expiresAt,
    ...(expires <= now
      ? { flag: { label: 'expired', tone: 'negative' as const } }
      : expires - now < SOON_DAYS * 86_400_000
        ? { flag: { label: 'soon', tone: 'waiting' as const } }
        : {}),
  });
  // In time order; a key never used says so right after it was made.
  const ordered = steps.sort((a, b) => (time(a.at) || 0) - (time(b.at) || 0));
  if (!key.lastUsedAt) {
    const made = ordered.findIndex((step) => step.key === 'created');
    ordered.splice(made + 1, 0, { key: 'used', label: 'Last used', at: null, none: 'Never used yet' });
  }
  return ordered;
}

/** list-2's vertical timeline, small: a dot a step, a line between, the moment and how long ago. */
function Lifecycle({ steps, now }: { steps: LifecycleStep[]; now: number }): ReactElement {
  return (
    <ol className="flex flex-col" aria-label="Lifecycle" data-testid="key-lifecycle">
      {steps.map((step, index) => {
        const at = toDate(step.at);
        const future = at ? at.getTime() > now : false;
        const last = index === steps.length - 1;
        return (
          <li key={step.key} className="relative flex gap-3 pb-4 last:pb-0" data-testid={`key-step-${step.key}`}>
            {!last ? <span aria-hidden="true" className="absolute top-4 bottom-0 left-1 w-px bg-border" /> : null}
            <span
              aria-hidden="true"
              className={cn(
                'relative mt-1.5 size-2 shrink-0 rounded-full border border-foreground/60',
                at && !future ? 'bg-foreground/60' : 'bg-background',
              )}
            />
            <div className="flex min-w-0 flex-col gap-0.5 text-sm">
              <span className="flex flex-wrap items-center gap-1.5 font-medium">
                {step.label}
                {step.flag ? <StatusBadge label={step.flag.label} tone={step.flag.tone} icon={null} /> : null}
              </span>
              {at ? (
                <span className="text-xs text-muted-foreground">
                  <When value={step.at} /> · {formatRelative(at, new Date(now))}
                </span>
              ) : (
                <span className="text-xs text-muted-foreground">{step.none ?? '—'}</span>
              )}
            </div>
          </li>
        );
      })}
    </ol>
  );
}

/**
 * One key, whole, beside the list: agent-8's inspector — its name and state,
 * its id to copy, its lifecycle, and Replace and Revoke while it works.
 */
function KeyInspector({
  target,
  onClose,
  onReplace,
  onRevoke,
}: {
  target: AccessKey | null;
  onClose: () => void;
  onReplace: (key: AccessKey) => void;
  onRevoke: (key: AccessKey) => void;
}): ReactElement {
  if (!target) {
    return (
      <Inspector open onClose={onClose} title="Access key" icon={KeyRoundIcon} testId="key-inspector">
        <p className="text-sm text-pretty text-muted-foreground">
          This key is not among yours: it may have ended more than 30 days ago. Close this.
        </p>
      </Inspector>
    );
  }
  const now = Date.now();
  const status = keyStatus(target, now);
  const ended = keyEnded(status);
  return (
    <Inspector open onClose={onClose} title={target.name} description="Access key" icon={KeyRoundIcon} testId="key-inspector">
      <FactList
        facts={[
          { label: 'Status', value: <KeyBadge status={status} expiresAt={target.expiresAt} /> },
          { label: 'Key ID', value: <IdValue value={target.id} label="key id" max={36} /> },
        ]}
      />
      <div className="flex flex-col gap-3 border-t pt-4">
        <h3 className="mb-0 text-xs text-muted-foreground">Lifecycle</h3>
        <Lifecycle steps={keyLifecycle(target, now)} now={now} />
      </div>
      {ended ? null : (
        <div className="flex gap-2 border-t pt-4">
          {status.kind === 'ending' ? null : (
            <Button variant="outline" size="sm" onClick={() => onReplace(target)} data-testid="key-inspector-replace">
              <RefreshCwIcon data-icon="inline-start" />
              Replace
            </Button>
          )}
          <Button variant="outline" size="sm" onClick={() => onRevoke(target)} data-testid="key-inspector-revoke">
            Revoke
          </Button>
        </div>
      )}
    </Inspector>
  );
}

export function AccessKeysCard({
  onLoaded,
}: {
  /** The rows each time they are read: the account page counts the live ones. */
  onLoaded?: (rows: AccessKey[] | null) => void;
} = {}): ReactElement {
  const [rows, setRows] = useState<AccessKey[] | null>(null);
  const [error, setError] = useState('');
  const [creating, setCreating] = useState(false);
  const [rotating, setRotating] = useState<AccessKey | null>(null);
  const [revoking, setRevoking] = useState<AccessKey | null>(null);
  // The key open beside the list (`?key=<id>`): Back closes it, a link opens it.
  const inspected = useInspectorItem('key');
  const loaded = useRef(onLoaded);
  loaded.current = onLoaded;

  const load = useCallback(async () => {
    setError('');
    try {
      const answer = await listKeys();
      setRows(answer);
      loaded.current?.(answer);
    } catch (cause: unknown) {
      setError(explainFailure(cause));
      setRows([]);
      loaded.current?.(null);
    }
  }, []);
  useEffect(() => {
    void load();
  }, [load]);

  const revoke = async () => {
    if (!revoking) return;
    try {
      await revokeKey(revoking.id);
      notify.success(`“${revoking.name}” no longer works`);
    } catch (cause: unknown) {
      if (!alreadyGone(cause, 'key_not_found')) throw new Error(explainFailure(cause));
      notify.info(explainFailure(cause));
    }
    await load();
  };

  const now = Date.now();
  const counts = rows && !error ? keyCounts(rows, now) : null;

  return (
    <SectionCard
      id="keys"
      flush
      title="Access keys"
      description={
        counts && rows && rows.length > 0
          ? `${counts.active} active${counts.ended ? `, ${counts.ended} ended in the last 30 days` : ''}. A key is shown once, when it is made.`
          : 'Keys you issued for programs that act as you. A key is shown once, when it is made.'
      }
      action={
        <Button variant="outline" size="sm" onClick={() => setCreating(true)} data-testid="key-new">
          <PlusIcon data-icon="inline-start" />
          New key
        </Button>
      }
    >
      {error ? (
        <ListError message={error} onRetry={() => void load()} testId="keys-error" />
      ) : rows === null ? (
        <Loading />
      ) : rows.length === 0 ? (
        <Empty>No keys yet. Issue one for a script or a scheduled job that has to act as you.</Empty>
      ) : (
        <div className={cn(inspected.item && 'lg:p-4')}>
          <InspectorLayout
            inspector={
              inspected.item ? (
                <KeyInspector
                  target={rows.find((key) => key.id === inspected.item) ?? null}
                  onClose={inspected.close}
                  onReplace={setRotating}
                  onRevoke={setRevoking}
                />
              ) : null
            }
          >
            <ul className="divide-y" data-testid="keys">
              {rows.map((key) => {
                const status = keyStatus(key, now);
                const ended = keyEnded(status);
                const items = [
                  ...(status.kind === 'ending' ? [] : [{ label: 'Replace', onSelect: () => setRotating(key), testId: 'key-menu-replace' }]),
                  { label: 'Revoke', onSelect: () => setRevoking(key), destructive: true, testId: 'key-menu-revoke' },
                ];
                return (
                  <ListRow
                    key={key.id}
                    testId="key"
                    icon={KeyRoundIcon}
                    title={
                      <button
                        type="button"
                        onClick={() => inspected.open(key.id)}
                        aria-current={inspected.item === key.id ? 'true' : undefined}
                        className="rounded-sm text-left outline-none hover:underline hover:underline-offset-4 focus-visible:ring-2 focus-visible:ring-ring/50"
                        data-testid="key-open"
                      >
                        {key.name}
                      </button>
                    }
                    ended={ended}
                    badge={<KeyBadge status={status} expiresAt={key.expiresAt} />}
                    meta={metaLine([
                      key.createdAt ? (
                        <>
                          created <When value={key.createdAt} style="date" />
                        </>
                      ) : null,
                      status.kind === 'revoked' && key.revokeAt ? (
                        <>
                          revoked <When value={key.revokeAt} style="date" />
                        </>
                      ) : status.kind === 'expired' && key.expiresAt ? (
                        <>
                          expired <When value={key.expiresAt} style="date" />
                        </>
                      ) : status.kind !== 'ending' && key.expiresAt ? (
                        <>
                          works until <When value={key.expiresAt} style="date" />
                        </>
                      ) : null,
                      lastUsed(key.lastUsedAt),
                    ])}
                    actions={ended ? null : <RowActions label={`Actions for ${key.name}`} items={items} testId="key-actions" />}
                  />
                );
              })}
            </ul>
          </InspectorLayout>
        </div>
      )}
      <NewKeyDialog open={creating} onClose={() => setCreating(false)} onIssued={() => void load()} />
      <RotateKeyDialog target={rotating} onClose={() => setRotating(null)} onRotated={() => void load()} />
      <ConfirmDialog
        open={revoking !== null}
        onOpenChange={(open) => !open && setRevoking(null)}
        title="Revoke this key?"
        description={
          <>
            <span className="font-medium break-words text-foreground">“{revoking?.name}”</span>: whatever uses it is
            refused from its next request. This cannot be undone.
          </>
        }
        actionLabel="Revoke key"
        pendingLabel="Revoking…"
        onConfirm={revoke}
        testId="key-revoke-dialog"
      />
    </SectionCard>
  );
}
