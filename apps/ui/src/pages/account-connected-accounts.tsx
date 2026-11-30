import type { ReactElement } from 'react';
import { Link2Icon, ServerIcon } from 'lucide-react';
import { Skeleton } from '@/components/ui/skeleton';
import { useAgentTools, useToolCall } from '../panel/agent';
import { ConnectionBadge } from '../panel/connectors-view';
import { ButtonLink } from '../panel/link';
import { SectionCard } from '../panel/page';
import { ListRow } from './account-connections';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): settings-9's list card — a section card of account-1 list rows, each with its state as a badge and a trailing link, like "Connected applications" above it.

/**
 * Every outside account of the person's own, in one card of their account
 * page: the company MCP servers their agent reaches as them
 * (`describe_upstreams`, `account: yours`) and the apps the processes they
 * start reach as them (`describe_my_connections`). Each row says whether it
 * is connected and as which account there, and links to the screen where it
 * is connected or disconnected — this card is the person's index, the two
 * agent screens stay where that is done.
 *
 * Drawn only for a role given either tool, and only once there is something
 * to list: a role given neither, or one with no account of its own anywhere,
 * sees no card at all. Both tools answer for the signed-in person only and
 * call no server.
 */

interface OwnUpstream {
  name: string;
  account?: string | null;
  connected?: boolean | null;
  connected_as?: string | null;
}

interface OwnConnection {
  name: string;
  connected: boolean;
  connected_as?: string | null;
}

/** One of the person's own accounts, whichever tool said so. */
export interface OwnAccount {
  kind: 'server' | 'connection';
  name: string;
  connected: boolean;
  connectedAs: string | null;
}

/** Where a row is managed: its screen, with it selected. */
export function manageHref(account: OwnAccount): string {
  const screen = account.kind === 'server' ? '/agent/servers' : '/agent/connections';
  return `${screen}?${new URLSearchParams({ open: account.name }).toString()}`;
}

/** The rows, not connected first, each kind in the order its tool gave them. */
export function ownAccounts(upstreams: readonly OwnUpstream[], connections: readonly OwnConnection[]): OwnAccount[] {
  const rows: OwnAccount[] = [
    ...upstreams
      .filter((upstream) => upstream.account === 'yours')
      .map((upstream) => ({
        kind: 'server' as const,
        name: upstream.name,
        connected: upstream.connected === true,
        connectedAs: upstream.connected_as ?? null,
      })),
    ...connections.map((connection) => ({
      kind: 'connection' as const,
      name: connection.name,
      connected: connection.connected,
      connectedAs: connection.connected_as ?? null,
    })),
  ];
  return [...rows.filter((row) => !row.connected), ...rows.filter((row) => row.connected)];
}

const USED_BY: Record<OwnAccount['kind'], string> = {
  server: 'Your agent’s calls',
  connection: 'Processes you start',
};

export function ConnectedAccountsCard(): ReactElement | null {
  const tools = useAgentTools();
  const ready = tools.status === 'ready';
  const servers = useToolCall<{ upstreams: OwnUpstream[] }>(
    'describe_upstreams',
    ready && tools.tools.has('describe_upstreams') ? {} : null,
  );
  const apps = useToolCall<{ connections: OwnConnection[] }>(
    'describe_my_connections',
    ready && tools.tools.has('describe_my_connections') ? {} : null,
  );
  if (!ready || (servers.status === 'idle' && apps.status === 'idle')) return null;
  const loading = servers.status === 'loading' || apps.status === 'loading';
  // A tool that could not be read leaves its rows out; the other's still show.
  const rows = ownAccounts(
    servers.status === 'ready' ? servers.data.upstreams : [],
    apps.status === 'ready' ? apps.data.connections : [],
  );
  if (!loading && rows.length === 0) return null;
  return (
    <SectionCard
      id="connected-accounts"
      flush
      title="Connected accounts"
      description="Your own accounts at outside servers and apps: your agent’s calls and the processes you start go out as them. Connect or disconnect one where it is used."
      testId="connected-accounts"
    >
      {loading ? (
        <div className="flex flex-col gap-3 px-4 py-4" aria-busy="true">
          <Skeleton className="h-9 w-full" />
          <Skeleton className="h-9 w-2/3" />
        </div>
      ) : (
        <ul className="divide-y" data-testid="connected-accounts-list">
          {rows.map((row) => (
            <ListRow
              key={`${row.kind}:${row.name}`}
              testId="connected-account"
              icon={row.kind === 'server' ? ServerIcon : Link2Icon}
              title={row.name}
              badge={<ConnectionBadge connected={row.connected} />}
              meta={
                row.connected && row.connectedAs ? `${USED_BY[row.kind]} · as ${row.connectedAs}` : USED_BY[row.kind]
              }
              actions={
                <ButtonLink
                  to={manageHref(row)}
                  variant="ghost"
                  size="sm"
                  className="-mr-2"
                  aria-label={`Manage ${row.name}`}
                  data-testid="connected-account-manage"
                >
                  Manage
                </ButtonLink>
              }
            />
          ))}
        </ul>
      )}
    </SectionCard>
  );
}
