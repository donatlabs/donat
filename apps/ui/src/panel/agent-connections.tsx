import { useState, type ReactElement } from 'react';
import { Link2Icon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { cn } from '@/lib/utils';
import { AgentGate, useToolCall } from './agent';
import {
  CONNECTION,
  ConfirmConnect,
  ConnectOutcome,
  ConnectRowButton,
  ConnectionBadge,
  ConnectorDetail,
  ConnectorFacts,
  ConnectorsSkeleton,
  ConnectorsView,
  YourAccountConnect,
  YourAccountConnected,
  useAddressedName,
  type DetailHead,
} from './connectors-view';
import { DeclaredIn } from './declared';
import { formatNumber } from './format';
import { IdValue } from './ids';
import { Page, PageHeader } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';

/**
 * The outside apps the processes a person starts use with that person's own
 * account: the connectors block (agent-5) — the list in a `lg:w-88` column,
 * grouped Connected / Not connected with counts, the selected one's detail
 * beside it with the block's connect panel or its Disconnect footer; on a
 * phone one or the other, with Back. Read from `describe_my_connections`,
 * which answers for the signed-in person only and calls no provider.
 *
 * A connector instance declared `holder: person` is called with the account
 * of whoever started the process making the request (ADR
 * declarative-saas/102). The ones not connected are listed first: that is
 * where the person has something to do, and where a process they start would
 * stop. Where the deployment lets each person connect their
 * own (`connect_url`), connecting is a form posted to the engine's
 * `/connect/<name>`, from this page, after a question that names the person,
 * and the person signs in at the app, never here. Disconnecting asks first
 * (dialog-1). The list, the detail and the connect flow are
 * `connectors-view.tsx`, shared with Servers. Which apps exist, and which
 * processes call them, is `connectors.yaml` and the processes' declarations;
 * the header says so once, as a badge, and nothing about them is edited here.
 */

const TITLE = 'Connections';
const DESCRIPTION =
  'The outside apps your processes use with your own account. A process you start makes its requests there as you, and stops before sending anything when your account is not connected. Here you connect or disconnect your own account, and nobody else’s.';

const DECLARED_HOW =
  'Apps, and whose account each is called with (holder: person), are declared in connectors.yaml. They change with a deploy, never here.';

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

function Connections(): ReactElement {
  const described = useToolCall<{ connections: Connection[] }>('describe_my_connections', {});
  const [view, setView] = useState<'list' | 'detail'>('list');
  const connections = described.status === 'ready' ? described.data.connections : [];
  const names = connections.map((connection) => connection.name);
  const confirming = useAddressedName(names, 'confirm');
  const justConnected = useAddressedName(names, 'connected');
  const linked = useAddressedName(names, 'open');
  const asked = connections.find((connection) => connection.name === confirming && connection.connect_url);

  return (
    <Page testId="agent-connections">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        className={cn(view === 'detail' && 'max-lg:sr-only')}
        badge={<DeclaredIn file="connectors.yaml" how={DECLARED_HOW} testId="connections-declared" />}
      />
      <ConnectOutcome
        items={connections}
        connectedDescription={(name) => `The processes you start now reach ${name} as you.`}
      />
      {asked?.connect_url ? (
        <ConfirmConnect
          name={asked.name}
          connectUrl={asked.connect_url}
          back="/agent/connections"
          uses="only the processes you start use it"
        />
      ) : null}
      {described.status === 'failed' ? (
        <ErrorState
          title="Your connections could not be read"
          description={described.message}
          action={<RetryButton onRetry={described.reload} />}
        />
      ) : described.status !== 'ready' ? (
        <ConnectorsSkeleton />
      ) : connections.length === 0 ? (
        <EmptyState
          testId="connections-empty"
          title="No app uses your own account"
          description="The processes your role starts call no outside app with the account of the person who started them."
        />
      ) : (
        <ConnectorsView
          testId="connections-list"
          items={connections}
          groups={[
            { label: notConnectedLabel(connections), has: (connection) => !connection.connected },
            { label: 'Connected', has: (connection) => connection.connected },
          ]}
          opened={asked?.name ?? justConnected ?? linked}
          backLabel="All connections"
          onViewChange={setView}
          row={(connection) => ({
            name: connection.name,
            icon: Link2Icon,
            statusIcon: CONNECTION[connection.connected ? 'connected' : 'not'].icon,
            status: connection.connected
              ? connection.connected_as
                ? `Connected as ${connection.connected_as}`
                : 'Connected'
              : usedByLine(connection),
            action:
              !connection.connected && connection.connect_url ? (
                <ConnectRowButton name={connection.name} testId="connection-row-connect" />
              ) : undefined,
          })}
          detail={(connection, head) => <Detail connection={connection} head={head} onChanged={described.refresh} />}
        />
      )}
    </Page>
  );
}

/**
 * What the not-connected group is called: "Needs your account" when a process
 * the person starts uses one of them — it would stop there — and plainly
 * "Not connected" when none does.
 */
export function notConnectedLabel(connections: readonly Connection[]): string {
  return connections.some((connection) => !connection.connected && (connection.used_by?.length ?? 0) > 0)
    ? 'Needs your account'
    : 'Not connected';
}

function usedByLine(connection: Connection): string {
  const used = connection.used_by?.length ?? 0;
  if (used === 0) return 'Not connected';
  return `Not connected · used by ${formatNumber(used)} ${used === 1 ? 'process' : 'processes'}`;
}

function Detail({
  connection,
  head,
  onChanged,
}: {
  connection: Connection;
  head: DetailHead;
  onChanged: () => void;
}): ReactElement {
  const used = connection.used_by ?? [];
  return (
    <ConnectorDetail
      header={head}
      testId="connection-detail"
      icon={Link2Icon}
      name={connection.name}
      badge={<ConnectionBadge connected={connection.connected} testId="connection-status" />}
      description={`Requests to ${connection.name} go out as your own account there, so it sees and changes only what that account may.`}
    >
      {/* The person's one action, directly under the name. */}
      {connection.connected ? (
        <YourAccountConnected
          testId="connection"
          name={connection.name}
          connectedAs={connection.connected_as}
          connectUrl={connection.connect_url}
          line={`Your account is connected: the processes you start reach ${connection.name} as`}
          consequence={`The processes you start stop at ${connection.name} until you connect an account again.`}
          onChanged={onChanged}
        />
      ) : (
        <YourAccountConnect
          testId="connection"
          name={connection.name}
          connectUrl={connection.connect_url}
          reason={`Yours is not connected, so a process you start stops at ${connection.name} and nothing is sent.`}
        />
      )}
      <ConnectorFacts
        facts={[
          {
            label: 'Connected as',
            testId: 'connection-as',
            value:
              connection.connected && connection.connected_as ? (
                <IdValue value={connection.connected_as} label="account" max={32} testId="connection-connected-as" />
              ) : connection.connected ? (
                'You'
              ) : (
                <span className="text-muted-foreground">—</span>
              ),
          },
          {
            label: 'Used by',
            testId: 'connection-used-by',
            value:
              used.length > 0 ? (
                <span className="flex flex-wrap gap-1.5">
                  {used.map((process) => (
                    <Badge key={process} variant="outline" className="font-mono font-normal">
                      {process}
                    </Badge>
                  ))}
                </span>
              ) : (
                <span className="text-muted-foreground">No process you start</span>
              ),
          },
        ]}
      />
    </ConnectorDetail>
  );
}
