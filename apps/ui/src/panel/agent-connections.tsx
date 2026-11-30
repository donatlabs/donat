import { useState, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import { AlertCircleIcon, CheckIcon, PlugIcon, Link2Icon } from 'lucide-react';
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
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import { AgentEmpty, AgentGate, AgentPage, ReadOnlyNote, useToolCall } from './agent';
import { ConfirmConnect, ERROR_CODE, connectErrorSentence, pathOf } from './agent-servers';
import { PageHeader } from './page';
import { ErrorState, RetryButton } from './states';

/**
 * The outside apps the processes a person starts use with that person's own
 * account: the connectors block (agent-5) — the list of connections with a
 * status line on the left, the selected one's detail on the right, with the
 * block's connect and disconnect buttons. Read from
 * `describe_my_connections`, which answers for the signed-in person only and
 * calls no provider.
 *
 * A connector instance declared `holder: person` is called with the account
 * of whoever started the process making the request (ADR
 * declarative-saas/102). Where the deployment lets each person connect their
 * own (`connect_url`), connecting is a form posted to the engine's
 * `/connect/<name>`, from this page, after a question that names the person
 * — the Servers screen's — and the person signs in at the app, never here.
 * Disconnecting asks first. Which apps exist, and which processes call them,
 * is `connectors.yaml` and the processes' declarations; nothing about them is
 * edited here.
 */

const TITLE = 'Connections';
const DESCRIPTION =
  'The outside apps your processes use with your own account. A process you start makes its requests there as you, and stops before sending anything when your account is not connected.';

export interface Connection {
  name: string;
  connected: boolean;
  /** The account at the app the person's requests go out as. */
  connected_as?: string | null;
  /** Where the person connects their own account, when the deployment lets them. */
  connect_url?: string | null;
  /** The processes the person may start that use it. */
  used_by?: string[];
}

export function ConnectionsScreen(): ReactElement {
  return (
    <AgentGate screen="connections" title={TITLE} description={DESCRIPTION} testId="agent-connections">
      {() => <Connections />}
    </AgentGate>
  );
}

/**
 * What the engine's connect routes came back with, read off the address. A
 * name counts only when it is one of the person's connections and is
 * connected, and a refusal only when it looks like one of the engine's codes:
 * the address is anybody's to write.
 */
function ConnectOutcome({ connections }: { connections: Connection[] }): ReactElement | null {
  const [params] = useSearchParams();
  const connected = params.get('connected');
  const failed = params.get('connect_error');
  if (connected && connections.some((connection) => connection.name === connected && connection.connected)) {
    return (
      <Alert data-testid="connect-outcome">
        <CheckIcon />
        <AlertTitle>Your account at {connected} is connected</AlertTitle>
        <AlertDescription>The processes you start now reach {connected} as you.</AlertDescription>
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

function Connections(): ReactElement {
  const described = useToolCall<{ connections: Connection[] }>('describe_my_connections', {});
  const [params] = useSearchParams();
  const [selectedName, setSelectedName] = useState<string | null>(params.get('connected') ?? params.get('confirm'));
  const connections = described.status === 'ready' ? described.data.connections : [];
  const selected = connections.find((connection) => connection.name === selectedName) ?? connections[0];
  const asked = connections.find((connection) => connection.name === params.get('confirm') && connection.connect_url);

  return (
    <AgentPage testId="agent-connections">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      <ConnectOutcome connections={connections} />
      {asked ? (
        <ConfirmConnect
          name={asked.name}
          connectUrl={asked.connect_url ?? ''}
          back="/agent/connections"
          uses="only the processes you start use it"
        />
      ) : null}
      <ReadOnlyNote title="Apps are added at deploy time">
        An app and whose account it is called with are declared in{' '}
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">connectors.yaml</code> (
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">holder: person</code>). Here
        you connect or disconnect your own account, and nobody else’s.
      </ReadOnlyNote>
      {described.status === 'failed' ? (
        <ErrorState
          title="Your connections could not be read"
          description={described.message}
          action={<RetryButton onRetry={described.reload} />}
        />
      ) : described.status !== 'ready' ? (
        <div className="flex flex-col gap-2 rounded-xl border p-4" aria-busy="true">
          <Skeleton className="h-12 w-full" />
          <Skeleton className="h-12 w-full" />
        </div>
      ) : connections.length === 0 || !selected ? (
        <AgentEmpty
          testId="connections-empty"
          title="No app uses your own account"
          description="The processes your role starts call no outside app with the account of the person who started them."
          items={[]}
        />
      ) : (
        <div className="grid items-start gap-6 lg:grid-cols-[20rem_minmax(0,1fr)]">
          <Card className="gap-0 py-0">
            <h2 className="mb-0 border-b px-4 py-3 text-sm heading-xs">Your connections</h2>
            <ul className="flex flex-col gap-1 p-1.5" data-testid="connections-list">
              {connections.map((connection) => {
                const active = connection.name === selected.name;
                return (
                  <li key={connection.name}>
                    <button
                      type="button"
                      aria-current={active ? 'true' : undefined}
                      onClick={() => setSelectedName(connection.name)}
                      className={cn(
                        'flex w-full items-center gap-3 rounded-lg p-2 text-left outline-none hover:bg-muted/60 focus-visible:ring-2 focus-visible:ring-ring',
                        active && 'bg-muted hover:bg-muted',
                      )}
                    >
                      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg border bg-background">
                        <Link2Icon className="size-4 text-muted-foreground" />
                      </span>
                      <span className="flex min-w-0 flex-1 flex-col">
                        <span className="truncate text-sm font-medium">{connection.name}</span>
                        <span className="flex min-w-0 items-center gap-1 text-xs text-muted-foreground">
                          {connection.connected ? (
                            <CheckIcon className="size-3.5 shrink-0" />
                          ) : (
                            <PlugIcon className="size-3.5 shrink-0" />
                          )}
                          <span className="truncate">
                            {connection.connected
                              ? `Connected${connection.connected_as ? ` as ${connection.connected_as}` : ''}`
                              : 'Not connected'}
                          </span>
                        </span>
                      </span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </Card>
          <Detail connection={selected} onChanged={described.reload} />
        </div>
      )}
    </AgentPage>
  );
}

function Detail({ connection, onChanged }: { connection: Connection; onChanged: () => void }): ReactElement {
  const used = connection.used_by ?? [];
  return (
    <Card className="gap-0 py-0" data-testid="connection-detail">
      <div className="flex flex-col gap-1 border-b px-4 py-4">
        <div className="flex flex-wrap items-center gap-2">
          <h2 className="mb-0 heading-xs">{connection.name}</h2>
          <Badge variant="outline" data-testid="connection-status">
            {connection.connected ? 'Connected' : 'Not connected'}
          </Badge>
        </div>
        <p className="text-sm text-muted-foreground">
          Requests to {connection.name} go out as your own account there, so it sees and changes only what that account
          may.
        </p>
      </div>
      <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-6 gap-y-2 px-4 py-4 text-sm">
        <dt className="text-muted-foreground">Connected as</dt>
        <dd data-testid="connection-as">{connection.connected ? connection.connected_as ?? 'You' : '–'}</dd>
        <dt className="text-muted-foreground">Used by</dt>
        <dd data-testid="connection-used-by">{used.length > 0 ? used.join(', ') : '–'}</dd>
      </dl>
      <YourAccount connection={connection} onChanged={onChanged} />
    </Card>
  );
}

/** The block's connect panel and disconnect button. */
function YourAccount({ connection, onChanged }: { connection: Connection; onChanged: () => void }): ReactElement {
  const [state, setState] = useState<'idle' | 'busy' | 'failed'>('idle');
  const [asking, setAsking] = useState(false);
  if (!connection.connected) {
    return (
      <div className="flex flex-col items-start gap-4 border-t px-4 py-4" data-testid="connection-connect">
        <p className="text-sm text-muted-foreground">
          Yours is not connected, so a process you start stops at {connection.name} and nothing is sent.
          {connection.connect_url
            ? ` Connect it: you sign in at ${connection.name}, and only a token for your account is kept.`
            : ' Whoever operates this deployment connects it.'}
        </p>
        {connection.connect_url ? (
          <form method="post" action={pathOf(connection.connect_url)}>
            <Button type="submit" data-testid="connection-connect-start">
              <PlugIcon data-icon="inline-start" />
              Connect {connection.name}
            </Button>
          </form>
        ) : null}
      </div>
    );
  }
  return (
    <div
      className="flex flex-col items-start gap-3 border-t px-4 py-4 sm:flex-row sm:items-center sm:justify-between"
      data-testid="connection-connected"
    >
      <p className="text-sm text-muted-foreground">
        Your account is connected: the processes you start reach {connection.name} as{' '}
        {connection.connected_as ? (
          <span className="font-medium text-foreground">{connection.connected_as}</span>
        ) : (
          'you'
        )}
        .{state === 'failed' ? ' It could not be disconnected; try again.' : ''}
      </p>
      {connection.connect_url ? (
        <Button variant="destructive" data-testid="connection-disconnect" onClick={() => setAsking(true)}>
          Disconnect
        </Button>
      ) : null}
      <AlertDialog open={asking} onOpenChange={(open) => !open && state !== 'busy' && setAsking(false)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Disconnect your account at {connection.name}?</AlertDialogTitle>
            <AlertDialogDescription>
              {connection.connected_as ? (
                <span className="block font-medium text-foreground break-words">{connection.connected_as}</span>
              ) : null}
              The processes you start stop at {connection.name} until you connect an account again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={state === 'busy'}>Cancel</AlertDialogCancel>
            <AlertDialogAction
              variant="destructive"
              disabled={state === 'busy'}
              data-testid="connection-disconnect-confirm"
              onClick={() => {
                setState('busy');
                fetch(`${pathOf(connection.connect_url ?? '')}/disconnect`, {
                  method: 'POST',
                  credentials: 'same-origin',
                })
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
