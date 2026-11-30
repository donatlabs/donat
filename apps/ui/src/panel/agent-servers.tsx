import { useEffect, useState, type ReactElement } from 'react';
import { useNavigate, useSearchParams } from 'react-router';
import { AlertCircleIcon, CheckIcon, PencilIcon, PlugIcon, ServerIcon } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import { useAuth } from '../auth/auth-context';
import { AgentEmpty, AgentGate, AgentPage, ReadOnlyNote, ToolName, useToolCall } from './agent';
import { PageHeader } from './page';
import { ErrorState, RetryButton } from './states';

/**
 * The company MCP servers this role reaches through the engine, and the tools
 * of each it is given: the connectors block (agent-5) — the list of
 * connectors with a status line on the left, the selected one's detail and
 * its tools grouped by what they do on the right. Read from
 * `describe_upstreams`, which answers from the pinned catalogue and calls no
 * server.
 *
 * Each server says whose account a call goes out as (`account`): the
 * person's own, the deployment's, or none. For the person's own, it says
 * whether theirs is connected and as which account there; where the
 * deployment lets each person connect their own (`connect_url`), the block's
 * connect and disconnect buttons are drawn. Connecting is a form posted to
 * the engine's `/connect/<server>`, from this page, after a question that
 * names the person — so no other site can start it for them — and the person
 * signs in at the server, never here. Disconnecting asks first, as every
 * destructive action of the panel does.
 *
 * Which servers are published, which of their tools, to which roles, and
 * with which credential is `mcp.yaml` and `donat mcp pin`; the block's
 * permission menus are not drawn.
 */

const TITLE = 'Servers';
const DESCRIPTION =
  'The MCP servers your company already runs, reached through this deployment. Your agent sees only the tools of them your role is given, exactly as they were reviewed.';

export interface UpstreamTool {
  name: string;
  upstream: string;
  title?: string | null;
  description?: string | null;
  reads_only: boolean;
}

/** Whose account at the server a call is made as. */
export type UpstreamAccount = 'yours' | 'deployment' | 'none';

export interface Upstream {
  name: string;
  account?: UpstreamAccount | null;
  /** For `account: yours`: whether the caller's own account is connected. */
  connected?: boolean | null;
  /** Where the caller connects their own account, when the deployment lets them. */
  connect_url?: string | null;
  host?: string | null;
  server?: { name: string; version?: string | null } | null;
  pinned_at?: string | null;
  protocol_version?: string | null;
  tools: UpstreamTool[];
  /** The account at the server the caller's own calls go out as. */
  connected_as?: string | null;
}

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

const CALLED_WITH: Record<UpstreamAccount, string> = {
  yours: 'Your own account there, never your session',
  deployment: 'The deployment’s account, never your session',
  none: 'No credential: the server asks for none',
};

const ACCOUNT_LINE: Record<UpstreamAccount, string> = {
  yours: 'Your account',
  deployment: 'Deployment’s account',
  none: 'No credential',
};

export function ServersScreen(): ReactElement {
  return (
    <AgentGate screen="servers" title={TITLE} description={DESCRIPTION} testId="agent-servers">
      {() => <Servers />}
    </AgentGate>
  );
}

/**
 * What the engine's connect routes came back with, read off the address. A
 * server name counts only when it is one this role reaches and is connected,
 * and a refusal only when it looks like one of the engine's codes: the
 * address is anybody's to write.
 */
function ConnectOutcome({ upstreams }: { upstreams: Upstream[] }): ReactElement | null {
  const [params] = useSearchParams();
  const connected = params.get('connected');
  const failed = params.get('connect_error');
  if (connected && upstreams.some((upstream) => upstream.name === connected && upstream.connected)) {
    return (
      <Alert data-testid="connect-outcome">
        <CheckIcon />
        <AlertTitle>Your account at {connected} is connected</AlertTitle>
        <AlertDescription>Your agent’s calls to {connected} now go out as you.</AlertDescription>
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

/** The signed-in person's address, to say whose account is being connected. */
export function useSignedInEmail(): string | null {
  const auth = useAuth();
  const [email, setEmail] = useState<string | null>(null);
  useEffect(() => {
    let cancelled = false;
    void auth.session().then((session) => {
      if (!cancelled) setEmail(session.user?.email ?? session.user?.name ?? null);
    });
    return () => {
      cancelled = true;
    };
  }, [auth]);
  return email;
}

/**
 * The question the engine's `/connect/<name>` sends a person to before
 * anything starts: it names who is signed in, and only a form posted from
 * here goes on to the sign-in at `name`. Shared by the Servers screen and
 * the Connections screen; `back` is where Cancel returns to.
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
          It is connected for {email ? <span className="font-medium text-foreground">{email}</span> : 'you'}, the person
          signed in here. You sign in at {name}; only a token for that account is kept, and {uses}. If you did not ask
          for this, cancel.
        </span>
        <span className="flex flex-wrap gap-2">
          <form method="post" action={pathOf(connectUrl)}>
            <Button type="submit" data-testid="connect-confirm-continue">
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

function Servers(): ReactElement {
  const described = useToolCall<{ upstreams: Upstream[] }>('describe_upstreams', {});
  const [params] = useSearchParams();
  const [selectedName, setSelectedName] = useState<string | null>(params.get('connected') ?? params.get('confirm'));
  const upstreams = described.status === 'ready' ? described.data.upstreams : [];
  const selected = upstreams.find((upstream) => upstream.name === selectedName) ?? upstreams[0];

  return (
    <AgentPage testId="agent-servers">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      <ConnectOutcome upstreams={upstreams} />
      {(() => {
        const asked = upstreams.find(
          (upstream) => upstream.name === params.get('confirm') && upstream.account === 'yours' && upstream.connect_url,
        );
        return asked ? <ConfirmConnect name={asked.name} connectUrl={asked.connect_url ?? ''} back="/agent/servers" /> : null;
      })()}
      <ReadOnlyNote title="Servers are added at deploy time">
        A server and its tools are declared in{' '}
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">mcp.yaml</code> and reviewed
        with <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">donat mcp pin</code>. A tool
        whose server changes it is served as it was reviewed until it is pinned again.
      </ReadOnlyNote>
      {described.status === 'failed' ? (
        <ErrorState
          title="The servers could not be read"
          description={described.message}
          action={<RetryButton onRetry={described.reload} />}
        />
      ) : described.status !== 'ready' ? (
        <div className="flex flex-col gap-2 rounded-xl border p-4" aria-busy="true">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : upstreams.length === 0 || !selected ? (
        <AgentEmpty
          testId="servers-empty"
          title="No server is published to your role"
          description="Your role is given no tool of a company MCP server."
          items={[]}
        />
      ) : (
        <div className="grid items-start gap-6 lg:grid-cols-[20rem_minmax(0,1fr)]">
          <Card className="gap-0 py-0">
            <h2 className="mb-0 border-b px-4 py-3 text-sm heading-xs">Servers you reach</h2>
            <ul className="flex flex-col gap-1 p-1.5" data-testid="servers-list">
              {upstreams.map((upstream) => {
                const active = upstream.name === selected.name;
                return (
                  <li key={upstream.name}>
                    <button
                      type="button"
                      aria-current={active ? 'true' : undefined}
                      onClick={() => setSelectedName(upstream.name)}
                      className={cn(
                        'flex w-full items-center gap-3 rounded-lg p-2 text-left outline-none hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring',
                        active && 'bg-muted hover:bg-muted',
                      )}
                    >
                      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background">
                        <ServerIcon className="size-4 text-muted-foreground" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate text-sm font-medium">{upstream.name}</span>
                        <span className="flex min-w-0 items-center gap-1 text-xs text-muted-foreground">
                          {upstream.account === 'yours' && upstream.connected === false ? (
                            <PlugIcon className="size-3.5 shrink-0" />
                          ) : (
                            <CheckIcon className="size-3.5 shrink-0" />
                          )}
                          <span className="truncate">
                            {upstream.tools.length} {upstream.tools.length === 1 ? 'tool' : 'tools'}
                            {upstream.account ? ` · ${accountLine(upstream)}` : ''}
                            {upstream.host ? ` · ${upstream.host}` : ''}
                          </span>
                        </span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </Card>
          <Detail upstream={selected} onChanged={described.reload} />
        </div>
      )}
    </AgentPage>
  );
}

function accountLine(upstream: Upstream): string {
  if (upstream.account === 'yours' && upstream.connected != null) {
    return upstream.connected ? 'Your account, connected' : 'Your account, not connected';
  }
  return upstream.account ? ACCOUNT_LINE[upstream.account] : '';
}

/**
 * The block's connect panel and disconnect button, for a server called with
 * each person's own account.
 */
function YourAccount({ upstream, onChanged }: { upstream: Upstream; onChanged: () => void }): ReactElement | null {
  const [state, setState] = useState<'idle' | 'busy' | 'failed'>('idle');
  const [asking, setAsking] = useState(false);
  if (upstream.account !== 'yours') return null;
  if (!upstream.connected) {
    return (
      <div className="flex flex-col items-start gap-4 border-t px-4 py-4" data-testid="server-connect">
        <p className="text-sm text-muted-foreground">
          Each person’s calls go out as their own account at {upstream.name}, so it sees and changes only what that
          account may. Yours is not connected, so a call is refused and nothing is sent.
          {upstream.connect_url
            ? ` Connect it: you sign in at ${upstream.name}, and only a token for your account is kept.`
            : ' Whoever operates this deployment connects it.'}
        </p>
        {upstream.connect_url ? (
          <form method="post" action={pathOf(upstream.connect_url)}>
            <Button type="submit" data-testid="server-connect-start">
              <PlugIcon data-icon="inline-start" />
              Connect {upstream.name}
            </Button>
          </form>
        ) : null}
      </div>
    );
  }
  return (
    <div
      className="flex flex-col items-start gap-3 border-t px-4 py-4 sm:flex-row sm:items-center sm:justify-between"
      data-testid="server-connected"
    >
      <p className="text-sm text-muted-foreground">
        Your account is connected: your agent’s calls to {upstream.name} go out as{' '}
        {upstream.connected_as ? (
          <span className="font-medium text-foreground" data-testid="server-connected-as">
            {upstream.connected_as}
          </span>
        ) : (
          'you'
        )}
        .
        {state === 'failed' ? ' It could not be disconnected; try again.' : ''}
      </p>
      {upstream.connect_url ? (
        <Button variant="destructive" data-testid="server-disconnect" onClick={() => setAsking(true)}>
          Disconnect
        </Button>
      ) : null}
      <AlertDialog open={asking} onOpenChange={(open) => !open && state !== 'busy' && setAsking(false)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Disconnect your account at {upstream.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              {upstream.connected_as ? (
                <span className="block font-medium text-foreground break-words">{upstream.connected_as}</span>
              ) : null}
              Your agent’s calls to {upstream.name} are refused until you connect an account again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={state === 'busy'}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={state === 'busy'}
              data-testid="server-disconnect-confirm"
              onClick={() => {
                setState('busy');
                fetch(`${pathOf(upstream.connect_url ?? '')}/disconnect`, { method: 'POST', credentials: 'same-origin' })
                  .then((response) => {
                    if (!response.ok) throw new Error(String(response.status));
                    setState('idle');
                    setAsking(false);
                    onChanged();
                  })
                  .catch(() => {
                    setState('failed');
                    setAsking(false);
                  });
              }}
            >
              {state === 'busy' ? 'Disconnecting…' : 'Disconnect'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </div>
  );
}

function Detail({ upstream, onChanged }: { upstream: Upstream; onChanged: () => void }): ReactElement {
  const groups: { label: string; tools: UpstreamTool[] }[] = [
    { label: 'Read', tools: upstream.tools.filter((tool) => tool.reads_only) },
    { label: 'Write', tools: upstream.tools.filter((tool) => !tool.reads_only) },
  ].filter((group) => group.tools.length > 0);
  return (
    <Card className="gap-0 py-0" data-testid="server-detail">
      <div className="flex flex-col gap-1 border-b px-4 py-4">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="mb-0 heading-xs">{upstream.name}</h2>
          {upstream.account === 'yours' && upstream.connected != null ? (
            <Badge variant="outline" data-testid="server-connection">
              {upstream.connected ? 'Connected' : 'Not connected'}
            </Badge>
          ) : null}
        </div>
        <p className="text-sm text-muted-foreground">
          {upstream.server
            ? `It says it is ${upstream.server.name}${upstream.server.version ? ` ${upstream.server.version}` : ''}`
            : 'A company MCP server'}
          {upstream.host ? `, at ${upstream.host}` : ''}.
        </p>
      </div>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-2 px-4 py-4 text-sm">
        <dt className="text-muted-foreground">Reviewed</dt>
        <dd data-testid="server-pinned">{upstream.pinned_at ? upstream.pinned_at.slice(0, 10) : 'Not pinned'}</dd>
        <dt className="text-muted-foreground">Protocol</dt>
        <dd className="font-mono text-xs leading-5">{upstream.protocol_version ?? '–'}</dd>
        <dt className="text-muted-foreground">Called with</dt>
        <dd data-testid="server-account">
          {upstream.account ? CALLED_WITH[upstream.account] : 'The deployment’s credential, never your session'}
        </dd>
      </dl>
      {upstream.account === 'yours' && upstream.connected == null ? (
        <p className="border-t px-4 py-3 text-sm text-muted-foreground" data-testid="server-account-note">
          Each person’s calls go out as their own account at {upstream.name}, so it sees and changes only what that
          account may. If yours is not connected, a call is refused and nothing is sent; whoever operates this
          deployment connects it.
        </p>
      ) : null}
      <YourAccount upstream={upstream} onChanged={onChanged} />
      <Separator />
      <div className="flex flex-col gap-4 px-4 py-4">
        <h3 className="mb-0 text-sm font-medium">Tools your role is given</h3>
        {groups.map((group) => (
          <section key={group.label} className="flex flex-col gap-2" aria-label={group.label}>
            <h4 className="mb-0 flex items-center gap-1.5 text-xs text-muted-foreground">
              {group.label === 'Write' ? <PencilIcon className="size-3.5" /> : <CheckIcon className="size-3.5" />}
              {group.label}
            </h4>
            <ul className="divide-y rounded-lg border" data-testid={`server-tools-${group.label.toLowerCase()}`}>
              {group.tools.map((tool) => (
                <li key={tool.name} className="flex flex-col gap-1 p-3">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-sm font-medium">{tool.title ?? tool.name}</span>
                    <ToolName name={tool.name} />
                    {tool.reads_only ? null : (
                      <Badge variant="outline" className="font-normal">
                        Changes data there
                      </Badge>
                    )}
                  </div>
                  {tool.description ? (
                    <p className="text-sm text-pretty text-muted-foreground">{tool.description}</p>
                  ) : null}
                  <p className="text-xs text-muted-foreground">
                    Its name there: <span className="font-mono">{tool.upstream}</span>
                  </p>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </Card>
  );
}
