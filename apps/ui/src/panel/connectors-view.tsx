import { useEffect, useId, useRef, useState, type ReactElement, type ReactNode, type Ref } from 'react';
import { useNavigate, useSearchParams } from 'react-router';
import {
  AlertCircleIcon,
  ArrowLeftIcon,
  CheckIcon,
  ChevronRightIcon,
  PlugIcon,
  UnplugIcon,
  type LucideIcon,
} from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import { useAuth } from '../auth/auth-context';
import { ConfirmDialog } from './confirm';
import { Unbroken } from './ids';
import { notify } from './notify';
import { StatusBadge } from './presentation';

/**
 * What the Servers and Connections screens share: the connectors block
 * (agent-5) — a list of connectors in a `lg:w-88 lg:border-r` column with
 * no card around it, the selected one's detail beside it under a
 * `heading-sm` title and a status badge, and on a phone one or the other:
 * a chevron on each row opens the detail, a Back button returns to the list.
 *
 * Also the connect flow both screens run, which keeps one security rule:
 *
 * - connecting is a form posted to the engine's `/connect/<name>` from this
 *   page, after a question that names the signed-in person (`ConfirmConnect`)
 *   — never a link another site could open for them. The panel's own
 *   Connect button asks that question too: it only puts `?confirm=<name>` on
 *   the address, which is where the engine's own `/connect/<name>` sends a
 *   person, and the form is in the question, whose Continue waits until the
 *   person is named;
 * - disconnecting asks first (dialog-1, `ConfirmDialog`) and is a POST to the
 *   same origin;
 * - what the connect routes send back on the address (`connected`,
 *   `confirm`, `connect_error`) counts only for a name the list holds, and a
 *   refusal only when it is shaped like one of the engine's codes: the
 *   address is anybody's to write.
 */

/** The path of an engine URL, so the panel posts to the origin it is on. */
export function pathOf(url: string): string {
  try {
    return new URL(url, window.location.origin).pathname;
  } catch {
    return url;
  }
}

/** What each refusal of the engine's connect routes means, for the person. */
const CONNECT_ERRORS: Record<string, string> = {
  signed_out: 'You were signed out before the server answered. Sign in and connect again.',
  invalid_state: 'The connection was started too long ago, in another browser, or by somebody else. Start it again.',
  not_a_person: 'This sign-in does not name you in a company, so there is no account to connect it to.',
  missing_code: 'The server came back without an answer. Start again.',
  scope_shortfall: 'The server granted less than this deployment needs. Connect again and allow everything it asks for.',
  another_account: 'A different account at this server is already connected for you. Disconnect it first.',
  foreign_token_origin: 'The server answered from somewhere this deployment does not expect. Nothing was stored.',
  unknown_subject: 'The server did not say which account it is. Nothing was stored.',
  connect_failed: 'The account could not be connected. Nothing was stored; try again.',
  cross_origin: 'The request did not come from this panel, so it was refused.',
};

/** What an engine connect error code looks like; anything else is ignored. */
export const ERROR_CODE = /^[a-z0-9_-]{1,72}$/;

export function connectErrorSentence(code: string): string {
  const known = CONNECT_ERRORS[code];
  if (known) return known;
  if (code.startsWith('provider_')) return 'The server turned the connection down. Nothing was stored; you can try again.';
  return 'The account could not be connected. Nothing was stored; try again.';
}

/** Connected or not, the one way: a label and an icon for the badge and the row (positive or neutral). */
export const CONNECTION: Record<'connected' | 'not', { label: string; icon: LucideIcon }> = {
  connected: { label: 'Connected', icon: CheckIcon },
  not: { label: 'Not connected', icon: UnplugIcon },
};

export function ConnectionBadge({ connected, testId }: { connected: boolean; testId?: string }): ReactElement {
  const state = CONNECTION[connected ? 'connected' : 'not'];
  return (
    <StatusBadge label={state.label} tone={connected ? 'positive' : 'neutral'} icon={state.icon} testId={testId} />
  );
}

/** The thing a connector is drawn with: agent-5's logo box. */
export function ConnectorIcon({ icon: Icon, size = 'md' }: { icon: LucideIcon; size?: 'md' | 'lg' }): ReactElement {
  return (
    <span
      className={cn(
        'flex shrink-0 items-center justify-center border bg-background',
        size === 'lg' ? 'size-12 rounded-xl' : 'size-9 rounded-lg',
      )}
    >
      <Icon className={cn('text-muted-foreground', size === 'lg' ? 'size-6' : 'size-4')} aria-hidden="true" />
    </span>
  );
}

/**
 * Which of the listed names the address points at, under `param`. A name the
 * list does not hold is nobody's: the address is anybody's to write.
 * `open` only selects one — a link from elsewhere in the panel (Your
 * account's connected accounts) to its detail; it starts nothing.
 */
export function useAddressedName(names: readonly string[], param: 'connected' | 'confirm' | 'open'): string | null {
  const [params] = useSearchParams();
  const named = params.get(param);
  return named && names.includes(named) ? named : null;
}

/**
 * What the engine's connect routes came back with, read off the address. A
 * name counts only when the list holds it and it is connected, and a refusal
 * only when it looks like one of the engine's codes.
 */
export function ConnectOutcome({
  items,
  connectedDescription,
}: {
  items: readonly { name: string; connected?: boolean | null }[];
  /** What changes now that `name` is connected, in one sentence. */
  connectedDescription: (name: string) => string;
}): ReactElement | null {
  const [params] = useSearchParams();
  const connected = params.get('connected');
  const failed = params.get('connect_error');
  if (connected && items.some((item) => item.name === connected && item.connected)) {
    return (
      <Alert data-testid="connect-outcome">
        <CheckIcon />
        <AlertTitle>Your account at {connected} is connected</AlertTitle>
        <AlertDescription>{connectedDescription(connected)}</AlertDescription>
      </Alert>
    );
  }
  if (failed && ERROR_CODE.test(failed)) {
    return (
      <Alert variant="destructive" data-testid="connect-outcome">
        <AlertCircleIcon />
        <AlertTitle>Your account was not connected</AlertTitle>
        <AlertDescription>
          {connectErrorSentence(failed)} <span className="font-mono text-xs">({failed})</span>
        </AlertDescription>
      </Alert>
    );
  }
  return null;
}

/**
 * The signed-in person's address, to say whose account is being connected:
 * `undefined` while the session is read, `null` when it names nobody.
 */
export function useSignedInEmail(): string | null | undefined {
  const auth = useAuth();
  const [email, setEmail] = useState<string | null | undefined>(undefined);
  useEffect(() => {
    let cancelled = false;
    void auth.session().then(
      (session) => {
        if (!cancelled) setEmail(session.user?.email ?? session.user?.name ?? null);
      },
      () => {
        if (!cancelled) setEmail(null);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [auth]);
  return email;
}

/**
 * The question the engine's `/connect/<name>` — and the panel's own Connect
 * button — sends a person to before anything starts: it names who is signed
 * in, and only a form posted from here goes on to the sign-in at `name`.
 * Continue waits until the session has been read, so the question is never
 * answered before it names anybody. `back` is where Cancel returns to.
 */
export function ConfirmConnect({
  name,
  connectUrl,
  back,
  uses = 'only your own calls use it',
}: {
  name: string;
  connectUrl: string;
  back: string;
  uses?: string;
}): ReactElement {
  const email = useSignedInEmail();
  const navigate = useNavigate();
  return (
    <Alert data-testid="connect-confirm">
      <PlugIcon />
      <AlertTitle>Connect your account at {name}?</AlertTitle>
      <AlertDescription className="flex flex-col items-start gap-3">
        <span>
          It is connected for{' '}
          {email ? (
            <span className="font-medium text-foreground" data-testid="connect-confirm-person">
              {email}
            </span>
          ) : email === undefined ? (
            <Skeleton className="inline-block h-4 w-36 align-middle" aria-label="Reading who is signed in" />
          ) : (
            'you'
          )}
          , the person signed in here. You sign in at {name}; only a token for that account is kept, and {uses}. If you
          did not ask for this, cancel.
        </span>
        <span className="flex flex-wrap gap-2">
          <form method="post" action={pathOf(connectUrl)}>
            <Button type="submit" disabled={email === undefined} data-testid="connect-confirm-continue">
              <PlugIcon data-icon="inline-start" />
              Continue to {name}
            </Button>
          </form>
          {/* A button, not a link: the alert underlines the links in its text. */}
          <Button variant="outline" data-testid="connect-confirm-cancel" onClick={() => void navigate(back)}>
            Cancel
          </Button>
        </span>
      </AlertDescription>
    </Alert>
  );
}

/** What a list row says under the name: a status icon and a line, cut by CSS. */
export interface ConnectorRow {
  name: string;
  icon: LucideIcon;
  statusIcon: LucideIcon;
  status: ReactNode;
  /**
   * At the row's trailing edge from `lg` up, beside the row rather than in it
   * (a button is never inside another): agent-5's inline Connect.
   */
  action?: ReactNode;
}

/** What the detail's head needs from the view: Back, and the title's id and ref. */
export interface DetailHead {
  back: ReactNode;
  titleId: string;
  titleRef: Ref<HTMLHeadingElement>;
}

/** A labelled part of the list (agent-5's "Connected 4"); empty ones are not drawn. */
export interface ConnectorGroup<T> {
  label: string;
  has: (item: T) => boolean;
}

/**
 * agent-5's list and detail. On `lg` both show side by side; below it the
 * list shows until a row is chosen, then the detail with a Back button.
 * `opened` names the item the address asked about (`connected`, `confirm`):
 * it is selected, and on a phone its detail is what shows first.
 */
export function ConnectorsView<T extends { name: string }>({
  items,
  groups,
  row,
  detail,
  opened,
  backLabel,
  onViewChange,
  testId,
}: {
  items: readonly T[];
  groups: ConnectorGroup<T>[];
  row: (item: T) => ConnectorRow;
  /** The selected item's detail, drawn with `ConnectorDetail` and the head it is given. */
  detail: (item: T, head: DetailHead) => ReactNode;
  opened: string | null;
  backLabel: string;
  /** Told which half a phone shows, so the page can make room for the detail. */
  onViewChange?: (view: 'list' | 'detail') => void;
  /** The list's test id; the detail names its own. */
  testId: string;
}): ReactElement {
  const id = useId();
  const [chosen, setChosen] = useState<string | null>(null);
  const [view, setView] = useState<'list' | 'detail' | null>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const rowRefs = useRef(new Map<string, HTMLButtonElement>());
  const focus = useRef<'title' | 'row' | null>(null);

  const sections = groups
    .map((group) => ({ label: group.label, items: items.filter(group.has) }))
    .filter((section) => section.items.length > 0);
  const shown = sections.flatMap((section) => section.items);
  const selected =
    shown.find((item) => item.name === chosen) ?? shown.find((item) => item.name === opened) ?? shown[0];
  const phone = view ?? (opened && selected?.name === opened ? 'detail' : 'list');

  // A row's own Connect names another item on the address: it is the one shown.
  useEffect(() => {
    if (opened) setChosen(opened);
  }, [opened]);

  useEffect(() => {
    onViewChange?.(phone);
  }, [onViewChange, phone]);
  // Gone (a failed refresh, nothing left to list): the page is whole again.
  useEffect(() => () => onViewChange?.('list'), [onViewChange]);

  // Moving between the halves on a phone takes the focus along.
  useEffect(() => {
    if (focus.current === 'title') titleRef.current?.focus();
    if (focus.current === 'row' && selected) rowRefs.current.get(selected.name)?.focus();
    focus.current = null;
  }, [phone, selected]);

  const back = (
    <Button
      variant="ghost"
      size="sm"
      className="-ml-2 self-start lg:hidden"
      data-testid={`${testId}-back`}
      onClick={() => {
        focus.current = 'row';
        setView('list');
      }}
    >
      <ArrowLeftIcon data-icon="inline-start" />
      {backLabel}
    </Button>
  );

  return (
    <div className="flex min-w-0 flex-col border-t lg:flex-row">
      <div
        className={cn(
          'flex w-full flex-col gap-4 pt-4 lg:w-88 lg:shrink-0 lg:border-r lg:pr-4 lg:pb-4',
          phone === 'detail' && 'max-lg:hidden',
        )}
        data-testid={testId}
        data-view={phone === 'list' ? 'shown' : 'hidden'}
      >
        {sections.map((section, index) => (
          <section key={section.label} aria-labelledby={`${id}-${index}`} className="flex flex-col gap-1">
            <h2
              id={`${id}-${index}`}
              className="mb-0 flex items-center gap-1.5 px-2 text-sm font-medium text-muted-foreground"
            >
              {section.label}
              <span className="tabular-nums">{section.items.length}</span>
            </h2>
            <ul className="flex flex-col gap-0.5">
              {section.items.map((item) => {
                const drawn = row(item);
                const StatusIcon = drawn.statusIcon;
                const active = item.name === selected?.name;
                return (
                  <li key={item.name} className="flex items-center gap-1">
                    <button
                      type="button"
                      ref={(node) => {
                        if (node) rowRefs.current.set(item.name, node);
                        else rowRefs.current.delete(item.name);
                      }}
                      aria-current={active ? 'true' : undefined}
                      onClick={() => {
                        setChosen(item.name);
                        focus.current = 'title';
                        setView('detail');
                      }}
                      className={cn(
                        'flex w-full min-w-0 flex-1 items-center gap-3 rounded-lg p-2 text-left outline-none hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring',
                        active && 'lg:bg-muted lg:hover:bg-muted',
                      )}
                    >
                      <ConnectorIcon icon={drawn.icon} />
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate text-sm font-medium">{item.name}</span>
                        <span className="flex min-w-0 items-center gap-1 text-xs text-muted-foreground">
                          <StatusIcon className="size-3.5 shrink-0" aria-hidden="true" />
                          <span className="truncate">{drawn.status}</span>
                        </span>
                      </span>
                      <ChevronRightIcon className="size-4 shrink-0 text-muted-foreground lg:hidden" aria-hidden="true" />
                    </button>
                    {drawn.action ? <span className="shrink-0 max-lg:hidden">{drawn.action}</span> : null}
                  </li>
                );
              })}
            </ul>
          </section>
        ))}
      </div>
      {selected ? (
        <div
          className={cn('min-w-0 flex-1 py-6 lg:pl-8', phone === 'list' && 'max-lg:hidden')}
          data-view={phone === 'detail' ? 'shown' : 'hidden'}
        >
          <div className="mx-auto flex w-full max-w-2xl flex-col gap-6">
            {detail(selected, { back, titleId: `${id}-detail`, titleRef })}
          </div>
        </div>
      ) : null}
    </div>
  );
}

/**
 * The head of a connector's detail: Back (phones only), the logo box, the
 * name as a `heading-sm` with its status badge, and a line under it.
 */
export function ConnectorDetail({
  header,
  icon,
  name,
  badge,
  description,
  children,
  testId,
}: {
  header: DetailHead;
  icon: LucideIcon;
  name: string;
  badge?: ReactNode;
  description: ReactNode;
  children: ReactNode;
  testId: string;
}): ReactElement {
  return (
    <section aria-labelledby={header.titleId} className="flex flex-col gap-6" data-testid={testId}>
      {header.back}
      <div className="flex items-start gap-4">
        <ConnectorIcon icon={icon} size="lg" />
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <h2
              id={header.titleId}
              ref={header.titleRef}
              tabIndex={-1}
              className="mb-0 heading-sm break-words outline-none"
            >
              {name}
            </h2>
            {badge}
          </div>
          <p className="text-sm text-pretty text-muted-foreground">{description}</p>
        </div>
      </div>
      {children}
    </section>
  );
}

/** A connector's facts, as a description list in a bordered box. */
export function ConnectorFacts({
  facts,
}: {
  facts: { label: string; value: ReactNode; testId?: string }[];
}): ReactElement {
  return (
    <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-6 gap-y-3 rounded-xl border p-4 text-sm">
      {facts.map((fact) => (
        <div key={fact.label} className="contents">
          <dt className="text-muted-foreground">{fact.label}</dt>
          <dd className="min-w-0" data-testid={fact.testId}>
            {fact.value}
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** A loading list and detail, the shape of what comes. */
export function ConnectorsSkeleton(): ReactElement {
  return (
    <div className="flex flex-col border-t lg:flex-row" aria-busy="true" data-testid="connectors-loading">
      <div className="flex w-full flex-col gap-2 pt-4 lg:w-88 lg:shrink-0 lg:border-r lg:pr-4">
        <Skeleton className="h-4 w-24" />
        {[0, 1, 2].map((key) => (
          <div key={key} className="flex items-center gap-3 p-2">
            <Skeleton className="size-9 rounded-lg" />
            <div className="flex flex-1 flex-col gap-1.5">
              <Skeleton className="h-4 w-28" />
              <Skeleton className="h-3 w-40" />
            </div>
          </div>
        ))}
      </div>
      <div className="hidden min-w-0 flex-1 flex-col gap-6 py-6 lg:flex lg:pl-8">
        <div className="flex items-start gap-4">
          <Skeleton className="size-12 rounded-xl" />
          <div className="flex flex-1 flex-col gap-2">
            <Skeleton className="h-6 w-40" />
            <Skeleton className="h-4 w-72" />
          </div>
        </div>
        <Skeleton className="h-24 w-full rounded-xl" />
      </div>
    </div>
  );
}

/**
 * Ask the question that names the person before connecting `name`: put
 * `?confirm=<name>` on the address — where the engine's own `/connect/<name>`
 * sends a person — and drop what an earlier attempt left there.
 */
export function useAskToConnect(): (name: string) => void {
  const [, setSearch] = useSearchParams();
  return (name: string) =>
    setSearch((current) => {
      const next = new URLSearchParams(current);
      next.delete('connected');
      next.delete('connect_error');
      next.set('confirm', name);
      return next;
    });
}

/**
 * agent-5's Connect on a list row: a small text button at the row's trailing
 * edge, asking the same question as the detail's Connect.
 */
export function ConnectRowButton({ name, testId }: { name: string; testId?: string }): ReactElement {
  const ask = useAskToConnect();
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      aria-label={`Connect ${name}`}
      data-testid={testId}
      onClick={() => ask(name)}
    >
      Connect
    </Button>
  );
}

/**
 * The person's own account at a connector, while it is not connected:
 * agent-5's connect panel — why it matters and, where the deployment lets
 * them, a Connect button. It starts nothing by itself: it asks the question
 * that names the person (`?confirm=<name>`, `ConfirmConnect`), whose form is
 * what posts to the engine.
 */
export function YourAccountConnect({
  name,
  connectUrl,
  reason,
  testId,
}: {
  name: string;
  connectUrl?: string | null;
  /** Why it matters that it is not connected, before the offer to connect. */
  reason: string;
  /** `server` or `connection`: prefixes the panel's test ids. */
  testId: string;
}): ReactElement {
  const ask = useAskToConnect();
  return (
    <div className="flex flex-col items-start gap-4 rounded-xl border p-5" data-testid={`${testId}-connect`}>
      <p className="text-sm text-pretty text-muted-foreground">
        {reason}
        {connectUrl
          ? ` Connect it: you sign in at ${name}, and only a token for your account is kept.`
          : ' Whoever operates this deployment connects it.'}
      </p>
      {connectUrl ? (
        <Button
          type="button"
          data-testid={`${testId}-connect-start`}
          onClick={() => ask(name)}
        >
          <PlugIcon data-icon="inline-start" />
          Connect {name}
        </Button>
      ) : null}
    </div>
  );
}

/**
 * The person's own account at a connector, once connected: agent-5's
 * connection row, drawn directly under the head — as which account calls go
 * out, and Disconnect where the deployment lets them, so the person's one
 * action is above the fold. Disconnecting asks first (dialog-1), is a POST to the same origin,
 * and is said with a toast when done; a failure is said in the dialog, which
 * stays open to try again.
 */
export function YourAccountConnected({
  name,
  connectedAs,
  connectUrl,
  line,
  consequence,
  onChanged,
  testId,
}: {
  name: string;
  connectedAs?: string | null;
  connectUrl?: string | null;
  /** "Your account is connected: your agent's calls to jira go out as" — the account follows. */
  line: string;
  /** What stops once it is disconnected. */
  consequence: string;
  onChanged: () => void;
  /** `server` or `connection`: prefixes the panel's test ids. */
  testId: string;
}): ReactElement {
  const [asking, setAsking] = useState(false);
  return (
    <div
      className="flex flex-col gap-4 rounded-xl border p-4 sm:flex-row sm:items-center sm:justify-between"
      data-testid={`${testId}-connected`}
    >
      <p className="min-w-0 text-sm text-pretty text-muted-foreground">
        {line}{' '}
        {connectedAs ? <Unbroken value={connectedAs} className="font-medium text-foreground" testId={`${testId}-account-as`} /> : 'you'}.
      </p>
      {connectUrl ? (
        <Button
          variant="outline"
          className="shrink-0 self-start text-destructive hover:text-destructive sm:self-auto"
          data-testid={`${testId}-disconnect`}
          onClick={() => setAsking(true)}
        >
          <UnplugIcon data-icon="inline-start" />
          Disconnect
        </Button>
      ) : null}
      {connectUrl ? (
        <ConfirmDialog
          open={asking}
          onOpenChange={setAsking}
          icon={UnplugIcon}
          title={`Disconnect your account at ${name}?`}
          description={
            <>
              {connectedAs ? <Unbroken value={connectedAs} className="block font-medium text-foreground" /> : null}
              {consequence}
            </>
          }
          actionLabel={`Disconnect ${name}`}
          pendingLabel="Disconnecting…"
          testId={`${testId}-disconnect-dialog`}
          onConfirm={async () => {
            const failed = `Your account at ${name} could not be disconnected`;
            const response = await fetch(`${pathOf(connectUrl)}/disconnect`, {
              method: 'POST',
              credentials: 'same-origin',
            }).catch(() => {
              throw new Error(`${failed}: the engine could not be reached. Try again.`);
            });
            if (!response.ok) {
              throw new Error(`${failed} (${response.status}). Try again.`);
            }
            notify.success(`Your account at ${name} is disconnected`, consequence);
            onChanged();
          }}
        />
      ) : null}
    </div>
  );
}
