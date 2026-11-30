import { useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { UsersRoundIcon, type LucideIcon } from 'lucide-react';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockTitle,
} from '@/components/ui/code-block';
import {
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from '@/components/ui/sidebar';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { useAuth } from '@/auth/auth-context';
import { GRAPHQL_URL } from '@/env';
import { USERS_TABLE } from '@/stands/people';
import { Page, PageHeader } from './page';
import { StatusBadge, YesNoBadge } from './presentation';
import { useRefreshable } from './refresh';
import { ErrorState, RetryButton } from './states';

/**
 * Provisioning: whether an identity provider may create, change and remove
 * this deployment's people over SCIM 2.0 (ADR api-surfaces/032), where it
 * sends them, and what it may do. Built from the webhooks settings block
 * (settings-11): the header, the endpoint card with its URL to copy and its
 * status, the table of what is served, and the code blocks that set it up.
 *
 * Read-only. Whether SCIM is served is `scim.yaml`, a deploy-time file; the
 * provider's key is issued by `donat auth key`. The screen reads the
 * engine's public `/scim/v2/ServiceProviderConfig`, which says what is
 * served and which groups are declared (ADR api-surfaces/035) and holds
 * nothing about anybody. How many people each group has is read through
 * GraphQL, under the role viewing the screen: a role that cannot read the
 * users table is shown no count.
 */

const TITLE = 'Provisioning';
const DESCRIPTION =
  'Your identity provider can create, rename, deactivate and remove the people of this deployment over SCIM 2.0, as one role and only within that role’s permissions.';

/** Where `ServiceProviderConfig` says what it says about groups. */
export const GROUPS_EXTENSION = 'urn:donat:params:scim:schemas:extension:2.0:ServiceProviderConfig';

/** A group `scim.yaml` declares: what the provider calls it, and the role it gives. */
export interface DeclaredGroup {
  id: string;
  displayName: string;
  role: string;
}

interface ServiceProviderConfig {
  patch?: { supported?: boolean };
  bulk?: { supported?: boolean };
  filter?: { supported?: boolean; maxResults?: number };
  changePassword?: { supported?: boolean };
  sort?: { supported?: boolean };
  [GROUPS_EXTENSION]?: { groups?: { supported?: boolean; declared?: DeclaredGroup[] } };
}

/** The groups a config declares; none from an engine that predates them. */
export function declaredGroups(config: ServiceProviderConfig): DeclaredGroup[] {
  const declared = config[GROUPS_EXTENSION]?.groups?.declared;
  return Array.isArray(declared)
    ? declared.filter((group) => typeof group?.role === 'string' && typeof group?.displayName === 'string')
    : [];
}

/**
 * More than this many people in a group is shown as "1,000+": counting needs
 * `allow_aggregations`, which nothing here can assume, so the screen reads ids
 * up to one past the limit.
 */
export const COUNT_LIMIT = 1000;

/**
 * One query for every group's members, by role, each a variable — and a
 * `ceiling` field asking for the same number of anybody, which shows the most
 * rows the viewing role's select permission hands back in one answer.
 */
export function groupCountsQuery(groups: DeclaredGroup[]): { query: string; variables: Record<string, string> } {
  const variables: Record<string, string> = {};
  const parameters: string[] = [];
  const fields: string[] = [`ceiling: ${USERS_TABLE}(limit: ${COUNT_LIMIT + 1}) { user_id }`];
  groups.forEach((group, index) => {
    variables[`r${index}`] = group.role;
    parameters.push(`$r${index}: String!`);
    fields.push(`g${index}: ${USERS_TABLE}(where: { user_role: { _eq: $r${index} } }, limit: ${COUNT_LIMIT + 1}) { user_id }`);
  });
  return { query: `query ProvisioningGroups(${parameters.join(', ')}) { ${fields.join(' ')} }`, variables };
}

/** A group's people as a cell: exact, "1,000+", or "at least N" where the count may be capped. */
export interface GroupCount {
  n: number;
  /** The count equals the most rows the role is ever handed: there may be more. */
  capped: boolean;
}

/**
 * Each group's count from a {@link groupCountsQuery} answer. When `ceiling`
 * came back short, the role's select permission may carry a `limit`: a group
 * whose count reaches it may have more people than the role was shown.
 */
export function countsOf(data: Record<string, unknown[] | undefined>, groups: number): GroupCount[] {
  const ceiling = (data.ceiling ?? []).length;
  const limited = ceiling <= COUNT_LIMIT;
  return Array.from({ length: groups }, (_, index) => {
    const n = (data[`g${index}`] ?? []).length;
    return { n, capped: limited && n > 0 && n >= ceiling };
  });
}

/** Why the counts could not be read, said accurately. */
export type Unreadable = 'table' | 'column' | 'other';

/** The engine's refusal, as which of the reasons it is. */
export function unreadableReason(errors: unknown[] | undefined): Unreadable {
  const message = errors
    ?.map((error) => (error && typeof error === 'object' ? String((error as { message?: unknown }).message ?? '') : ''))
    .join(' ');
  if (!message) return 'other';
  if (message.includes('user_role')) return 'column';
  if (message.includes(USERS_TABLE)) return 'table';
  return 'other';
}

type Counts =
  | { status: 'loading' }
  | { status: 'counted'; counts: GroupCount[] }
  | { status: 'unreadable'; reason: Unreadable };

/** How many people have each group's role, as the viewing role may see them. */
function useGroupCounts(groups: DeclaredGroup[]): Counts {
  const auth = useAuth();
  const [counts, setCounts] = useState<Counts>({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const quiet = useRef(false);
  const key = groups.map((group) => group.role).join('\n');
  useEffect(() => {
    const keep = quiet.current;
    quiet.current = false;
    if (groups.length === 0) return;
    let live = true;
    setRefreshing(keep);
    if (!keep) setCounts({ status: 'loading' });
    const request = auth.authorize();
    fetch(GRAPHQL_URL, {
      method: 'POST',
      credentials: request.credentials,
      headers: { 'content-type': 'application/json', ...request.headers },
      body: JSON.stringify(groupCountsQuery(groups)),
    })
      .then(async (response) => {
        const body = (await response.json()) as { data?: Record<string, unknown[]>; errors?: unknown[] };
        if (!live) return;
        setRefreshing(false);
        if (!response.ok || body.errors?.length || !body.data) {
          return setCounts({ status: 'unreadable', reason: unreadableReason(body.errors) });
        }
        setCounts({ status: 'counted', counts: countsOf(body.data, groups.length) });
      })
      .catch(() => {
        if (!live) return;
        setRefreshing(false);
        setCounts({ status: 'unreadable', reason: 'other' });
      });
    return () => {
      live = false;
    };
    // `key` stands for the groups: a new array of the same groups is no change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [auth, key, attempt]);
  const refresh = useCallback(() => {
    quiet.current = true;
    setAttempt((n) => n + 1);
  }, []);
  useRefreshable(refresh, (groups.length > 0 && counts.status === 'loading') || refreshing);
  return counts;
}

type Config =
  | { status: 'loading' }
  | { status: 'off' }
  | { status: 'on'; config: ServiceProviderConfig }
  | { status: 'failed'; message: string };

export const SCIM_YAML = `# scim.yaml, beside the deployment's metadata
role: provisioner        # the role the provider's access key is issued for
# default_role: employee # optional: a declared role the provider may insert
# groups:                # optional: the directory's groups, each a declared role
#   - { name: Engineering, role: engineer }`;

export const KEY_COMMAND =
  'donat auth user --email scim@example.com --role provisioner\ndonat auth key --email scim@example.com --name identity-provider';

async function readConfig(): Promise<Config> {
  try {
    const response = await fetch('/scim/v2/ServiceProviderConfig', { headers: { accept: 'application/scim+json' } });
    if (response.status === 404) return { status: 'off' };
    if (!response.ok) return { status: 'failed', message: `The engine answered ${response.status}.` };
    return { status: 'on', config: (await response.json()) as ServiceProviderConfig };
  } catch (error: unknown) {
    return { status: 'failed', message: error instanceof Error ? error.message : String(error) };
  }
}

function useServiceProviderConfig(): Config & { reload: () => void } {
  const [state, setState] = useState<Config>({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const quiet = useRef(false);
  useEffect(() => {
    let live = true;
    const keep = quiet.current;
    quiet.current = false;
    setRefreshing(keep);
    if (!keep) setState({ status: 'loading' });
    void readConfig().then((next) => {
      if (!live) return;
      setState(next);
      setRefreshing(false);
    });
    return () => {
      live = false;
    };
  }, [attempt]);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  // The header's Refresh reads it again, keeping the screen until it has.
  const refresh = useCallback(() => {
    quiet.current = true;
    setAttempt((n) => n + 1);
  }, []);
  useRefreshable(refresh, state.status === 'loading' || refreshing);
  return { ...state, reload };
}

export function ProvisioningScreen(): ReactElement {
  const config = useServiceProviderConfig();
  const endpoint = `${window.location.origin}/scim/v2`;
  return (
    <Page testId="provisioning">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      {config.status === 'failed' ? (
        <ErrorState
          title="Whether provisioning is on could not be read"
          description={config.message}
          action={<RetryButton onRetry={config.reload} />}
        />
      ) : config.status === 'loading' ? (
        <div className="flex flex-col gap-3 rounded-xl border p-4" aria-busy="true">
          <Skeleton className="h-6 w-48" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : (
        <div className="grid items-start gap-6 lg:grid-cols-[20rem_minmax(0,1fr)]">
          <Card className="gap-0 py-0" data-testid="provisioning-endpoint">
            <h2 className="mb-0 flex items-center justify-between gap-2 border-b px-4 py-3 text-sm heading-xs">
              SCIM endpoint
              {config.status === 'on' ? (
                <StatusBadge label="On" tone="positive" />
              ) : (
                <StatusBadge label="Off" tone="neutral" />
              )}
            </h2>
            <div className="flex flex-col gap-3 p-4">
              {config.status === 'on' ? (
                <>
                  <CodeBlock size="sm">
                    <CodeBlockHeader>
                      <CodeBlockTitle>Tenant URL</CodeBlockTitle>
                      <CodeBlockActions>
                        <CodeBlockCopyButton value={endpoint} />
                      </CodeBlockActions>
                    </CodeBlockHeader>
                    <CodeBlockContent data-testid="provisioning-url">{endpoint}</CodeBlockContent>
                  </CodeBlock>
                  <p className="text-xs text-pretty text-muted-foreground">
                    Give your provider this URL and an access key issued for the provisioning role. Its people
                    appear under Users; one it deactivates is blocked and signed out at once.
                  </p>
                </>
              ) : (
                <p className="text-sm text-pretty text-muted-foreground" data-testid="provisioning-off">
                  This deployment declares no <code className="font-mono text-xs">scim.yaml</code>, so no provider
                  can reach its people. Add the file and a key, as shown here, and deploy.
                </p>
              )}
            </div>
          </Card>

          <div className="flex min-w-0 flex-col gap-6">
            {config.status === 'on' ? <Served config={config.config} /> : null}
            {config.status === 'on' ? <Groups groups={declaredGroups(config.config)} /> : null}
            <Card>
              <CardHeader>
                <CardTitle>Set it up</CardTitle>
                <CardDescription>
                  Both steps are made at deploy time: the declaration with the metadata, the key by whoever runs the
                  deployment. Grant the role its permissions on the users table like any other table’s, and
                  bound them to the people it manages: never an operator’s row.
                </CardDescription>
              </CardHeader>
              <CardContent className="flex flex-col gap-4">
                <CodeBlock>
                  <CodeBlockHeader>
                    <CodeBlockTitle>scim.yaml</CodeBlockTitle>
                    <CodeBlockActions>
                      <CodeBlockCopyButton value={SCIM_YAML} />
                    </CodeBlockActions>
                  </CodeBlockHeader>
                  <CodeBlockContent>{SCIM_YAML}</CodeBlockContent>
                </CodeBlock>
                <CodeBlock>
                  <CodeBlockHeader>
                    <CodeBlockTitle>The provider’s access key</CodeBlockTitle>
                    <CodeBlockActions>
                      <CodeBlockCopyButton value={KEY_COMMAND} />
                    </CodeBlockActions>
                  </CodeBlockHeader>
                  <CodeBlockContent>{KEY_COMMAND}</CodeBlockContent>
                </CodeBlock>
              </CardContent>
            </Card>
          </div>
        </div>
      )}
    </Page>
  );
}

/** What the provider may do, as `ServiceProviderConfig` says it. */
function Served({ config }: { config: ServiceProviderConfig }): ReactElement {
  const rows: { what: string; detail: string; served: boolean }[] = [
    { what: 'Create people', detail: 'With the role scim.yaml gives them, if it names one.', served: true },
    {
      what: 'Rename and change address',
      detail: 'Partial changes (PATCH) and whole replacements.',
      served: config.patch?.supported ?? false,
    },
    { what: 'Deactivate', detail: 'Blocks the person and ends their sessions.', served: true },
    { what: 'Remove', detail: 'Under the role’s delete permission.', served: true },
    {
      what: 'Find by address',
      detail: `userName eq and id eq, up to ${config.filter?.maxResults ?? 0} a page.`,
      served: config.filter?.supported ?? false,
    },
    { what: 'Set passwords', detail: 'People sign in by single sign-on or an invitation.', served: config.changePassword?.supported ?? false },
    {
      what: 'Groups',
      detail: 'Who is in each group scim.yaml declares. Joining gives its role; never creating or deleting a group.',
      served: config[GROUPS_EXTENSION]?.groups?.supported ?? false,
    },
    { what: 'Bulk', detail: 'Not served.', served: config.bulk?.supported ?? false },
  ];
  return (
    <Card className="gap-0 py-0">
      <h2 className="mb-0 border-b px-4 py-3 text-sm heading-xs">What your provider can do</h2>
      <Table data-testid="provisioning-served">
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead className="pl-4">Operation</TableHead>
            <TableHead className="hidden sm:table-cell">How</TableHead>
            <TableHead className="pr-4 text-right">Served</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <TableRow key={row.what}>
              <TableCell className="pl-4 font-medium whitespace-normal">{row.what}</TableCell>
              <TableCell className="hidden whitespace-normal text-muted-foreground sm:table-cell">{row.detail}</TableCell>
              <TableCell className="pr-4 text-right">
                <YesNoBadge value={row.served} />
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Card>
  );
}

/**
 * The groups `scim.yaml` declares, each the role it gives and how many people
 * have that role — the same titled table section of the settings-11 block as
 * what the provider may do.
 */
function Groups({ groups }: { groups: DeclaredGroup[] }): ReactElement {
  const counts = useGroupCounts(groups);
  const count = (index: number): string => {
    if (counts.status !== 'counted') return '—';
    const { n, capped } = counts.counts[index] ?? { n: 0, capped: false };
    if (n > COUNT_LIMIT) return `${COUNT_LIMIT.toLocaleString()}+`;
    return capped ? `at least ${n.toLocaleString()}` : String(n);
  };
  const note =
    counts.status !== 'unreadable'
      ? 'A person is in one group at most: joining one gives its role, leaving it gives the default role back.'
      : counts.reason === 'column'
        ? 'Your role cannot read people’s roles (user_role), so how many people each group has is not shown.'
        : counts.reason === 'table'
          ? 'Your role cannot read the users table, so how many people each group has is not shown.'
          : 'How many people each group has could not be read.';
  return (
    <Card className="gap-0 py-0" data-testid="provisioning-groups">
      <h2 className="mb-0 border-b px-4 py-3 text-sm heading-xs">Groups</h2>
      {groups.length === 0 ? (
        <p className="p-4 text-sm text-pretty text-muted-foreground" data-testid="provisioning-no-groups">
          No groups are declared, so your provider cannot give anybody a role. Map the directory’s groups to roles under{' '}
          <code className="font-mono text-xs">groups:</code> in <code className="font-mono text-xs">scim.yaml</code>.
        </p>
      ) : (
        <>
          <Table data-testid="provisioning-groups-table">
            <TableHeader>
              <TableRow className="hover:bg-transparent">
                <TableHead className="pl-4">Group</TableHead>
                <TableHead>Role</TableHead>
                <TableHead className="pr-4 text-right">People</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {groups.map((group, index) => (
                <TableRow key={group.role}>
                  <TableCell className="pl-4 font-medium whitespace-normal">{group.displayName}</TableCell>
                  <TableCell>
                    <code className="font-mono text-xs">{group.role}</code>
                  </TableCell>
                  <TableCell className="pr-4 text-right tabular-nums">
                    {counts.status === 'loading' ? <Skeleton className="ml-auto h-4 w-8" /> : count(index)}
                  </TableCell>
                </TableRow>
              ))}
            </TableBody>
          </Table>
          <p className="border-t px-4 py-3 text-xs text-pretty text-muted-foreground">
            {note}
          </p>
        </>
      )}
    </Card>
  );
}

/** The settings screens, as the sidebar and the breadcrumbs name them. */
export const SETTINGS_SCREENS: { path: string; label: string; icon: LucideIcon }[] = [
  { path: '/settings/provisioning', label: TITLE, icon: UsersRoundIcon },
];

/** The sidebar's Settings group: the deployment-wide screens anyone signed in may read. */
export function SettingsNav(): ReactElement {
  const { pathname } = useLocation();
  return (
    <SidebarGroup data-testid="settings-nav">
      <SidebarGroupLabel>Settings</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {SETTINGS_SCREENS.map((screen) => {
            const Icon = screen.icon;
            return (
              <SidebarMenuItem key={screen.path}>
                <SidebarMenuButton
                  isActive={pathname === screen.path}
                  tooltip={screen.label}
                  render={<Link to={screen.path} />}
                >
                  <Icon />
                  <span>{screen.label}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}
