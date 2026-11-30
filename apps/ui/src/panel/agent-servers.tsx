import { useState, type ReactElement } from 'react';
import { CheckIcon, ServerIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { cn } from '@/lib/utils';
import { AgentGate, ReadOnlyNote, ToolName, useToolCall } from './agent';
import {
  CONNECTION,
  ConfirmConnect,
  ConnectOutcome,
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
import { CopyableValue, IdValue } from './ids';
import { Page, PageHeader } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { When } from './when';

/**
 * The company MCP servers this role reaches through the engine, and the tools
 * of each it is given: the connectors block (agent-5) — the list of servers
 * with a status line in a `lg:w-88` column, the selected one's detail beside
 * it with its tools in one bordered list grouped Read / Write with counts; on
 * a phone one or the other, with Back. Read from `describe_upstreams`, which
 * answers from the pinned catalogue and calls no server.
 *
 * Each server says whose account a call goes out as (`account`): the
 * person's own, the deployment's, or none. For the person's own, it says
 * whether theirs is connected and as which account there; where the
 * deployment lets each person connect their own (`connect_url`), the block's
 * connect and disconnect buttons are drawn. Connecting is a form posted to
 * the engine's `/connect/<server>`, from this page, after a question that
 * names the person — so no other site can start it for them — and the person
 * signs in at the server, never here. Disconnecting asks first (dialog-1).
 * The list, the detail and the connect flow are `connectors-view.tsx`,
 * shared with Connections.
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

const CODE = 'rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground';

export function ServersScreen(): ReactElement {
  return (
    <AgentGate screen="servers" title={TITLE} description={DESCRIPTION} testId="agent-servers">
      {() => <Servers />}
    </AgentGate>
  );
}

/** Whether the person still has to connect their own account before a call goes out. */
const waitsForYou = (upstream: Upstream): boolean => upstream.account === 'yours' && upstream.connected === false;

function Servers(): ReactElement {
  const described = useToolCall<{ upstreams: Upstream[] }>('describe_upstreams', {});
  const [view, setView] = useState<'list' | 'detail'>('list');
  const upstreams = described.status === 'ready' ? described.data.upstreams : [];
  const names = upstreams.map((upstream) => upstream.name);
  const confirming = useAddressedName(names, 'confirm');
  const justConnected = useAddressedName(names, 'connected');
  const asked = upstreams.find(
    (upstream) => upstream.name === confirming && upstream.account === 'yours' && upstream.connect_url,
  );

  return (
    <Page testId="agent-servers">
      <PageHeader title={TITLE} description={DESCRIPTION} className={cn(view === 'detail' && 'max-lg:sr-only')} />
      <div className={cn(view === 'detail' && 'max-lg:hidden')}>
        <ReadOnlyNote title="Servers are added at deploy time">
          A server and its tools are declared in <code className={CODE}>mcp.yaml</code> and reviewed with{' '}
          <code className={CODE}>donat mcp pin</code>. A tool whose server changes it is served as it was reviewed until
          it is pinned again.
        </ReadOnlyNote>
      </div>
      <ConnectOutcome
        items={upstreams}
        connectedDescription={(name) => `Your agent’s calls to ${name} now go out as you.`}
      />
      {asked?.connect_url ? (
        <ConfirmConnect name={asked.name} connectUrl={asked.connect_url} back="/agent/servers" />
      ) : null}
      {described.status === 'failed' ? (
        <ErrorState
          title="The servers could not be read"
          description={described.message}
          action={<RetryButton onRetry={described.reload} />}
        />
      ) : described.status !== 'ready' ? (
        <ConnectorsSkeleton />
      ) : upstreams.length === 0 ? (
        <EmptyState
          testId="servers-empty"
          title="No server is published to your role"
          description="Your role is given no tool of a company MCP server. Whoever runs this deployment publishes them."
        />
      ) : (
        <ConnectorsView
          testId="servers-list"
          items={upstreams}
          groups={[{ label: 'Servers you reach', has: () => true }]}
          opened={asked?.name ?? justConnected}
          backLabel="All servers"
          onViewChange={setView}
          row={(upstream) => ({
            name: upstream.name,
            icon: ServerIcon,
            statusIcon: waitsForYou(upstream) ? CONNECTION.not.icon : CheckIcon,
            status: [
              `${upstream.tools.length} ${upstream.tools.length === 1 ? 'tool' : 'tools'}`,
              accountLine(upstream),
              upstream.host,
            ]
              .filter(Boolean)
              .join(' · '),
          })}
          detail={(upstream, head) => <Detail upstream={upstream} head={head} onChanged={described.refresh} />}
        />
      )}
    </Page>
  );
}

function accountLine(upstream: Upstream): string {
  if (upstream.account === 'yours' && upstream.connected != null) {
    return upstream.connected ? 'Your account, connected' : 'Your account, not connected';
  }
  return upstream.account ? ACCOUNT_LINE[upstream.account] : '';
}

function Detail({
  upstream,
  head,
  onChanged,
}: {
  upstream: Upstream;
  head: DetailHead;
  onChanged: () => void;
}): ReactElement {
  const yours = upstream.account === 'yours';
  return (
    <ConnectorDetail
      header={head}
      testId="server-detail"
      icon={ServerIcon}
      name={upstream.name}
      badge={
        yours && upstream.connected != null ? (
          <ConnectionBadge connected={upstream.connected} testId="server-connection" />
        ) : null
      }
      description={
        <>
          {upstream.server
            ? `It says it is ${upstream.server.name}${upstream.server.version ? ` ${upstream.server.version}` : ''}`
            : 'A company MCP server'}
          {upstream.host ? `, at ${upstream.host}` : ''}.
        </>
      }
    >
      <ConnectorFacts
        facts={[
          {
            label: 'Reviewed',
            testId: 'server-pinned',
            value: upstream.pinned_at ? <When value={upstream.pinned_at} style="date" /> : 'Not pinned',
          },
          ...(upstream.host
            ? [{ label: 'Host', testId: 'server-host', value: <CopyableValue value={upstream.host} label="host" /> }]
            : []),
          {
            label: 'Protocol',
            value: upstream.protocol_version ? (
              <span className="font-mono text-xs">{upstream.protocol_version}</span>
            ) : (
              <span className="text-muted-foreground">—</span>
            ),
          },
          {
            label: 'Called with',
            testId: 'server-account',
            value: upstream.account ? CALLED_WITH[upstream.account] : 'The deployment’s credential, never your session',
          },
          ...(yours && upstream.connected && upstream.connected_as
            ? [
                {
                  label: 'Connected as',
                  value: (
                    <IdValue
                      value={upstream.connected_as}
                      label="account"
                      max={32}
                      testId="server-connected-as"
                    />
                  ),
                },
              ]
            : []),
        ]}
      />
      {yours && upstream.connected == null ? (
        <p className="text-sm text-pretty text-muted-foreground" data-testid="server-account-note">
          Each person’s calls go out as their own account at {upstream.name}, so it sees and changes only what that
          account may. If yours is not connected, a call is refused and nothing is sent; whoever operates this
          deployment connects it.
        </p>
      ) : null}
      {yours && upstream.connected === false ? (
        <YourAccountConnect
          testId="server"
          name={upstream.name}
          connectUrl={upstream.connect_url}
          reason={`Each person’s calls go out as their own account at ${upstream.name}, so it sees and changes only what that account may. Yours is not connected, so a call is refused and nothing is sent.`}
        />
      ) : null}
      <Tools upstream={upstream} />
      {yours && upstream.connected ? (
        <YourAccountConnected
          testId="server"
          name={upstream.name}
          connectedAs={upstream.connected_as}
          connectUrl={upstream.connect_url}
          line={`Your account is connected: your agent’s calls to ${upstream.name} go out as`}
          consequence={`Your agent’s calls to ${upstream.name} are refused until you connect an account again.`}
          onChanged={onChanged}
        />
      ) : null}
    </ConnectorDetail>
  );
}

/**
 * The tools the role is given, as agent-5's permissions list: one bordered
 * list, a muted header for each group with its count, Read before Write.
 */
function Tools({ upstream }: { upstream: Upstream }): ReactElement {
  const groups = [
    { key: 'read', label: 'Read', tools: upstream.tools.filter((tool) => tool.reads_only) },
    { key: 'write', label: 'Write', tools: upstream.tools.filter((tool) => !tool.reads_only) },
  ].filter((group) => group.tools.length > 0);
  return (
    <section aria-labelledby="server-tools-title" className="flex flex-col gap-3">
      <div className="flex flex-col gap-2">
        <h3 id="server-tools-title" className="mb-0 heading-sm">
          Tools your role is given
        </h3>
        <p className="text-sm text-pretty text-muted-foreground">
          Served exactly as they were reviewed. A write tool changes data at {upstream.name}.
        </p>
      </div>
      {groups.length === 0 ? (
        <EmptyState title="No tool of this server is given to your role" />
      ) : (
        <div className="divide-y overflow-hidden rounded-xl border" data-testid="server-tools">
          {groups.map((group) => (
            <div key={group.key} role="group" aria-labelledby={`server-tools-${group.key}-title`}>
              <div className="flex items-center gap-3 bg-muted/40 px-4 py-2">
                <h4 id={`server-tools-${group.key}-title`} className="mb-0 text-sm font-medium">
                  {group.label}
                  <span className="ml-1.5 text-xs font-normal text-muted-foreground tabular-nums">
                    {group.tools.length}
                  </span>
                </h4>
              </div>
              <ul className="divide-y" data-testid={`server-tools-${group.key}`}>
                {group.tools.map((tool) => (
                  <li key={tool.name} className="flex flex-col gap-1 px-4 py-2.5">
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
            </div>
          ))}
        </div>
      )}
    </section>
  );
}
