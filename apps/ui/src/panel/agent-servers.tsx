import { useEffect, useState, type ReactElement, type ReactNode } from 'react';
import { CheckIcon, ChevronRightIcon, ServerIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { cn } from '@/lib/utils';
import { AgentGate, StatTiles, ToolName, callsLink, useMcpClient, useToolCall, type StatTile } from './agent';
import {
  averageTime,
  outcomeWords,
  sumTotals,
  useTotalsByTool,
  useWindowStart,
  WEEK_DAYS,
  type CallTotal,
  type JournalledCall,
} from './call-outcomes';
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
import { CopyableValue, IdValue } from './ids';
import { ButtonLink, TextLink } from './link';
import { Page, PageHeader } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { When } from './when';

/**
 * The company MCP servers this role reaches through the engine, and the tools
 * of each it is given: the connectors block (agent-5) — the list of servers
 * with a status line in a `lg:w-88` column, grouped so the ones waiting for
 * the person's own account come first ("Needs your account", then "Ready"),
 * the selected one's detail beside it; on a phone one or the other, with
 * Back. Read from `describe_upstreams`, which answers from the pinned
 * catalogue and calls no server.
 *
 * Each server says whose account a call goes out as (`account`): the
 * person's own, the deployment's, or none. For the person's own, it says
 * whether theirs is connected and as which account there, directly under the
 * name — the person's one action is above the fold. Where the deployment
 * lets each person connect their own (`connect_url`), the block's connect and
 * disconnect buttons are drawn, and a row waiting for the person carries its
 * own Connect. Connecting is a form posted to the engine's
 * `/connect/<server>`, from this page, after a question that names the
 * person — so no other site can start it for them — and the person signs in
 * at the server, never here. Disconnecting asks first (dialog-1). The list,
 * the detail and the connect flow are `connectors-view.tsx`, shared with
 * Connections.
 *
 * Each tool lists the arguments it takes, from the input schema `tools/list`
 * gives the role — the pinned one, as it was reviewed. For a role the
 * deployment's `journal:` names, the journal says how the week's calls went:
 * per server on its row and in its detail, per tool with a link to its calls.
 * Nothing calls a server to find out.
 *
 * Which servers are published, which of their tools, to which roles, and
 * with which credential is `mcp.yaml` and `donat mcp pin`; the header says
 * so once, as a badge, and the block's permission menus are not drawn.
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

/** One argument of a tool, as its JSON Schema describes it. */
export interface ArgumentSchema {
  type?: string | string[];
  description?: string;
  enum?: unknown[];
  items?: ArgumentSchema;
  anyOf?: ArgumentSchema[];
  oneOf?: ArgumentSchema[];
}

/** What a tool takes: the `inputSchema` of `tools/list`. */
export interface InputSchema {
  type?: string;
  properties?: Record<string, ArgumentSchema>;
  required?: string[];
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

const DECLARED_HOW =
  'Servers and their tools are declared in mcp.yaml and reviewed with donat mcp pin. They change with a deploy, never here.';

const CODE = 'rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground';

export function ServersScreen(): ReactElement {
  return (
    <AgentGate screen="servers" title={TITLE} description={DESCRIPTION} testId="agent-servers">
      {(tools) => <Servers tools={tools} />}
    </AgentGate>
  );
}

/** Whether the person still has to connect their own account before a call goes out. */
const waitsForYou = (upstream: Upstream): boolean => upstream.account === 'yours' && upstream.connected === false;

/** "1 tool", "3 tools". */
const toolCount = (n: number): string => `${formatNumber(n)} ${n === 1 ? 'tool' : 'tools'}`;

/** "1 server", "2 servers". */
const serverCount = (n: number): string => `${formatNumber(n)} ${n === 1 ? 'server' : 'servers'}`;

/**
 * Each published tool's input schema, from `tools/list` — the pinned one,
 * the role's own. `null` until it is read; an empty map when it could not
 * be, and the tools are shown without their arguments.
 */
function useInputSchemas(): ReadonlyMap<string, InputSchema> | null {
  const client = useMcpClient();
  const [schemas, setSchemas] = useState<ReadonlyMap<string, InputSchema> | null>(null);
  useEffect(() => {
    let live = true;
    client.listTools().then(
      (tools) => {
        if (!live) return;
        const map = new Map<string, InputSchema>();
        for (const tool of tools as (typeof tools[number] & { inputSchema?: InputSchema })[]) {
          if (tool.inputSchema && typeof tool.inputSchema === 'object') map.set(tool.name, tool.inputSchema);
        }
        setSchemas(map);
      },
      () => live && setSchemas(new Map()),
    );
    return () => {
      live = false;
    };
  }, [client]);
  return schemas;
}

function Servers({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const described = useToolCall<{ upstreams: Upstream[] }>('describe_upstreams', {});
  const [view, setView] = useState<'list' | 'detail'>('list');
  const from = useWindowStart(WEEK_DAYS);
  const totals = useTotalsByTool(tools.has('call_totals'), { surface: 'mcp', from });
  const schemas = useInputSchemas();
  const upstreams = described.status === 'ready' ? described.data.upstreams : [];
  const names = upstreams.map((upstream) => upstream.name);
  const confirming = useAddressedName(names, 'confirm');
  const justConnected = useAddressedName(names, 'connected');
  const linked = useAddressedName(names, 'open');
  const asked = upstreams.find(
    (upstream) => upstream.name === confirming && upstream.account === 'yours' && upstream.connect_url,
  );
  const outcomes = (upstream: Upstream): CallTotal | null =>
    totals ? sumTotals(upstream.tools.map((tool) => totals.get(tool.name))) : null;

  return (
    <Page testId="agent-servers">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        className={cn(view === 'detail' && 'max-lg:sr-only')}
        badge={
          <>
            {described.status === 'ready' ? (
              <Badge variant="secondary" className="tabular-nums" data-testid="servers-count">
                {serverCount(upstreams.length)}
              </Badge>
            ) : null}
            <DeclaredIn file="mcp.yaml" how={DECLARED_HOW} testId="servers-declared" />
          </>
        }
        actions={
          <ButtonLink to="/settings/assistants" variant="ghost" data-testid="servers-connect-assistant">
            How to connect your assistant
          </ButtonLink>
        }
      />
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
          groups={[
            { label: 'Needs your account', has: waitsForYou },
            { label: 'Ready', has: (upstream) => !waitsForYou(upstream) },
          ]}
          opened={asked?.name ?? justConnected ?? linked}
          backLabel="All servers"
          onViewChange={setView}
          row={(upstream) => ({
            name: upstream.name,
            icon: ServerIcon,
            statusIcon: waitsForYou(upstream) ? CONNECTION.not.icon : CheckIcon,
            status: <RowStatus upstream={upstream} outcomes={outcomes(upstream)} />,
            action:
              waitsForYou(upstream) && upstream.connect_url ? (
                <ConnectRowButton name={upstream.name} testId="server-row-connect" />
              ) : undefined,
          })}
          detail={(upstream, head) => (
            <Detail
              upstream={upstream}
              head={head}
              onChanged={described.refresh}
              outcomes={outcomes(upstream)}
              totals={totals}
              schemas={schemas}
              from={from}
              canListCalls={tools.has('list_calls')}
            />
          )}
        />
      )}
    </Page>
  );
}

/**
 * A row's line: what it waits for, or its tools, account and host — and, for
 * a journal reader, how many of the week's calls failed.
 */
function RowStatus({ upstream, outcomes }: { upstream: Upstream; outcomes: CallTotal | null }): ReactElement {
  const line = waitsForYou(upstream)
    ? `Connect your account to use its ${toolCount(upstream.tools.length)}`
    : [toolCount(upstream.tools.length), accountLine(upstream), upstream.host].filter(Boolean).join(' · ');
  return (
    <>
      {line}
      {outcomes && outcomes.error > 0 ? (
        <span className="text-destructive" data-testid="server-row-errors">
          {' · '}
          {formatNumber(outcomes.error)} {outcomes.error === 1 ? 'error' : 'errors'} this week
        </span>
      ) : null}
    </>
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
  outcomes,
  totals,
  schemas,
  from,
  canListCalls,
}: {
  upstream: Upstream;
  head: DetailHead;
  onChanged: () => void;
  outcomes: CallTotal | null;
  totals: ReadonlyMap<string, CallTotal> | null;
  schemas: ReadonlyMap<string, InputSchema> | null;
  from: string;
  canListCalls: boolean;
}): ReactElement {
  const yours = upstream.account === 'yours';
  // The newest failure of each of this server's tools, asked only when the
  // week had one and the role may read calls.
  const failures = useToolCall<{ calls: JournalledCall[] }>(
    'list_calls',
    canListCalls && outcomes && outcomes.error > 0 ? { status: 'error', surface: 'mcp', from, limit: 100 } : null,
  );
  const lastFailure = new Map<string, string | null>();
  if (failures.status === 'ready') {
    for (const call of failures.data.calls) {
      if (call.operation && !lastFailure.has(call.operation)) lastFailure.set(call.operation, call.error_code);
    }
  }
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
      {outcomes ? <WeekOutcomes outcomes={outcomes} /> : null}
      <div className="flex flex-col gap-2">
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
        <p className="text-xs text-pretty text-muted-foreground" data-testid="server-declared">
          Declared in <code className={CODE}>mcp.yaml</code>, reviewed with <code className={CODE}>donat mcp pin</code>.
          A tool its server changes is served as it was reviewed until it is pinned again.
        </p>
      </div>
      <Tools
        upstream={upstream}
        totals={totals}
        schemas={schemas}
        lastFailure={lastFailure}
        canListCalls={canListCalls}
      />
    </ConnectorDetail>
  );
}

/**
 * The week's calls to a server, from the journal: workspace-2's stat tiles,
 * the same four the Calls screen counts with.
 */
function WeekOutcomes({ outcomes }: { outcomes: CallTotal }): ReactElement {
  const tiles: StatTile[] = [
    { key: 'calls', label: 'Calls', value: formatNumber(outcomes.calls), note: 'in the last 7 days' },
    { key: 'refused', label: 'Refused', value: formatNumber(outcomes.refused), note: 'turned down by the engine' },
    {
      key: 'error',
      label: 'Failed',
      value: formatNumber(outcomes.error),
      note: outcomes.error > 0 ? 'broke while it ran' : 'none broke',
      alert: outcomes.error > 0,
    },
    { key: 'average', label: 'Average time', value: averageTime(outcomes.average_ms), note: 'per call' },
  ];
  return <StatTiles tiles={tiles} label="Calls in the last 7 days" testId="server-outcomes" />;
}

/**
 * The tools the role is given, as agent-5's permissions list: one bordered
 * list, a muted header for each group with its count, Read before Write.
 */
function Tools({
  upstream,
  totals,
  schemas,
  lastFailure,
  canListCalls,
}: {
  upstream: Upstream;
  totals: ReadonlyMap<string, CallTotal> | null;
  schemas: ReadonlyMap<string, InputSchema> | null;
  lastFailure: ReadonlyMap<string, string | null>;
  canListCalls: boolean;
}): ReactElement {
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
                  <li key={tool.name} className="flex flex-col gap-1 px-4 py-2.5" data-testid="server-tool">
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
                    {totals ? (
                      <ToolOutcomes
                        tool={tool.name}
                        total={totals.get(tool.name)}
                        lastFailure={lastFailure.has(tool.name) ? outcomeWords(lastFailure.get(tool.name)) : undefined}
                        canListCalls={canListCalls}
                      />
                    ) : canListCalls ? (
                      <TextLink to={callsLink({ tool: tool.name })} className="self-start text-xs" data-testid="server-tool-calls">
                        See its calls
                      </TextLink>
                    ) : null}
                    {schemas ? <Arguments schema={schemas.get(tool.name)} /> : null}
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

/** A tool's week from the journal, in one muted line, and the way to its calls. */
function ToolOutcomes({
  tool,
  total,
  lastFailure,
  canListCalls,
}: {
  tool: string;
  total: CallTotal | undefined;
  lastFailure?: string;
  canListCalls: boolean;
}): ReactElement {
  const calls = total?.calls ?? 0;
  const parts: ReactNode[] = [`${formatNumber(calls)} ${calls === 1 ? 'call' : 'calls'} this week`];
  if (total && total.refused > 0) parts.push(`${formatNumber(total.refused)} refused`);
  if (total && total.error > 0) {
    parts.push(
      <span key="error" className="text-destructive">
        {formatNumber(total.error)} failed
      </span>,
    );
  }
  if (lastFailure) parts.push(`last failure: ${lastFailure}`);
  return (
    <p className="flex flex-wrap items-center gap-x-1 text-xs text-muted-foreground" data-testid="server-tool-outcomes">
      {parts.map((part, index) => (
        <span key={index}>
          {index > 0 ? '· ' : null}
          {part}
        </span>
      ))}
      {canListCalls && calls > 0 ? (
        <TextLink to={callsLink({ tool })} className="ml-1" data-testid="server-tool-calls">
          See its calls
        </TextLink>
      ) : null}
    </p>
  );
}

/** A schema's type as a person reads it: "string", "one of a, b", "list of string". */
export function argumentType(schema: ArgumentSchema): string {
  if (Array.isArray(schema.enum) && schema.enum.length > 0) {
    return `one of ${schema.enum.map((value) => (typeof value === 'string' ? value : JSON.stringify(value))).join(', ')}`;
  }
  const alternatives = schema.anyOf ?? schema.oneOf;
  if (alternatives?.length) {
    return [...new Set(alternatives.map(argumentType))].filter((type) => type !== 'null').join(' or ') || 'any';
  }
  const types = (Array.isArray(schema.type) ? schema.type : schema.type ? [schema.type] : []).filter(
    (type) => type !== 'null',
  );
  if (types.length === 0) return 'any';
  return types
    .map((type) => (type === 'array' ? (schema.items ? `list of ${argumentType(schema.items)}` : 'list') : type))
    .join(' or ');
}

/**
 * What a tool takes, behind a disclosure: description-list-2's rows — each
 * argument's name in code, its type, whether it is required, and what it is
 * for. A tool that takes nothing says so in a line.
 */
function Arguments({ schema }: { schema: InputSchema | undefined }): ReactElement | null {
  const [open, setOpen] = useState(false);
  if (!schema) return null;
  const required = new Set(schema.required ?? []);
  const entries = Object.entries(schema.properties ?? {});
  if (entries.length === 0) {
    return (
      <p className="text-xs text-muted-foreground" data-testid="server-tool-arguments">
        Takes no arguments.
      </p>
    );
  }
  return (
    <Collapsible open={open} onOpenChange={setOpen} data-testid="server-tool-arguments">
      <CollapsibleTrigger
        className="-ml-1 flex items-center gap-1 rounded-sm px-1 text-xs font-medium text-foreground outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring/50"
        data-testid="server-tool-arguments-toggle"
      >
        <ChevronRightIcon className={cn('size-3.5 transition-transform', open && 'rotate-90')} aria-hidden="true" />
        Arguments ({formatNumber(entries.length)})
      </CollapsibleTrigger>
      <CollapsibleContent>
        <dl className="mt-2 flex flex-col divide-y rounded-lg border text-xs" data-testid="server-tool-argument-list">
          {entries.map(([name, property]) => (
            <div key={name} className="grid grid-cols-1 gap-x-4 gap-y-1 px-3 py-2 md:grid-cols-12">
              <dt className="flex min-w-0 flex-wrap items-center gap-1.5 md:col-span-5">
                <code className="font-mono text-foreground break-all">{name}</code>
                {required.has(name) ? (
                  <Badge variant="outline" className="h-4 px-1.5 text-[0.625rem] font-normal">
                    required
                  </Badge>
                ) : null}
              </dt>
              <dd className="min-w-0 text-muted-foreground md:col-span-7">
                <span className="font-mono">{argumentType(property)}</span>
                {property.description ? <span className="block text-pretty">{property.description}</span> : null}
              </dd>
            </div>
          ))}
        </dl>
      </CollapsibleContent>
    </Collapsible>
  );
}
