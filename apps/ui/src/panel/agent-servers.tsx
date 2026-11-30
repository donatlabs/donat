import { useState, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import { AlertCircleIcon, CheckIcon, PencilIcon, PlugIcon, ServerIcon } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button, buttonVariants } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { Separator } from '@/components/ui/separator';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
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
 * whether theirs is connected; where the deployment lets each person connect
 * their own (`connect_url`), the block's connect and disconnect buttons are
 * drawn, and lead to the engine's `/connect/<server>` routes — the person
 * signs in at the server, never here.
 *
 * Read-only. Which servers are published, which of their tools, to which
 * roles, and with which credential is `mcp.yaml` and `donat mcp pin`: there
 * is nothing to connect or disconnect from a screen, so the block's connect
 * buttons and permission menus are not drawn.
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

/** What the engine's connect routes came back with, read off the address. */
function ConnectOutcome(): ReactElement | null {
  const [params] = useSearchParams();
  const connected = params.get('connected');
  const failed = params.get('connect_error');
  if (connected) {
    return (
      <Alert data-testid="connect-outcome">
        <CheckIcon />
        <AlertTitle>Your account at {connected} is connected</AlertTitle>
        <AlertDescription>Your agent’s calls to {connected} now go out as you.</AlertDescription>
      </Alert>
    );
  }
  if (failed) {
    return (
      <Alert variant="destructive" data-testid="connect-outcome">
        <AlertCircleIcon />
        <AlertTitle>Your account was not connected</AlertTitle>
        <AlertDescription>
          The server answered <span className="font-mono">{failed}</span>. Nothing was stored; you can try again.
        </AlertDescription>
      </Alert>
    );
  }
  return null;
}

function Servers(): ReactElement {
  const described = useToolCall<{ upstreams: Upstream[] }>('describe_upstreams', {});
  const [params] = useSearchParams();
  const [selectedName, setSelectedName] = useState<string | null>(params.get('connected'));
  const upstreams = described.status === 'ready' ? described.data.upstreams : [];
  const selected = upstreams.find((upstream) => upstream.name === selectedName) ?? upstreams[0];

  return (
    <AgentPage testId="agent-servers">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      <ConnectOutcome />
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
          <a href={upstream.connect_url} className={cn(buttonVariants())} data-testid="server-connect-link">
            <PlugIcon data-icon="inline-start" />
            Connect {upstream.name}
          </a>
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
        Your account is connected: your agent’s calls to {upstream.name} go out as you.
        {state === 'failed' ? ' It could not be disconnected; try again.' : ''}
      </p>
      {upstream.connect_url ? (
        <Button
          variant="outline"
          className="text-destructive hover:text-destructive"
          disabled={state === 'busy'}
          data-testid="server-disconnect"
          onClick={() => {
            setState('busy');
            fetch(`${upstream.connect_url}/disconnect`, { method: 'POST', credentials: 'same-origin' })
              .then((response) => {
                if (!response.ok) throw new Error(String(response.status));
                setState('idle');
                onChanged();
              })
              .catch(() => setState('failed'));
          }}
        >
          Disconnect
        </Button>
      ) : null}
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
