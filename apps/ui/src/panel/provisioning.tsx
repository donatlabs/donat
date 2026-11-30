import { Fragment, useCallback, useEffect, useRef, useState, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { BotIcon, KeyRoundIcon, LinkIcon, UsersRoundIcon, type LucideIcon } from 'lucide-react';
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
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from '@/components/ui/sidebar';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import { useAuth } from '@/auth/auth-context';
import { GRAPHQL_URL } from '@/env';
import { USERS_TABLE } from '@/stands/people';
import { StatTiles, callsLink, useAgentTools, useToolCall, type StatTile } from './agent';
import { MONTH_DAYS, useTotalsByTool, useWindowStart, type CallTotal } from './call-outcomes';
import { DeclaredIn } from './declared';
import { formatNumber } from './format';
import { CopyField, CopyableValue } from './ids';
import { TextLink } from './link';
import { Page, PageHeader, SectionCard } from './page';
import { StatusBadge, YesNoBadge } from './presentation';
import { useRefreshable } from './refresh';
import { withFacet } from './resource-list';
import { filteredListHref } from './resource-show';
import { Steps } from './settings-parts';
import { ErrorState, RetryButton } from './states';

/**
 * Provisioning: whether an identity provider may create, change and remove
 * this deployment's people over SCIM 2.0 (ADR api-surfaces/032), where it
 * sends them, and what it may do. Built from the webhooks settings block
 * (settings-11), its right-hand column: the endpoint card (a ruled head with
 * an On badge, the URL to copy, a description list of facts), the card
 * tables of what is served and of the groups, and the setup as numbered
 * steps (section-header-1 per step) — every card head through `SectionCard`,
 * each with the file it is declared in as its badge.
 *
 * Off, the setup comes first, open, right under a slim Off card: there is
 * nothing else to say yet. On, the endpoint, what it serves and its groups
 * come first, and how it was set up is last and closed until asked.
 *
 * Read-only. Whether SCIM is served is `scim.yaml`, a deploy-time file; the
 * provider's key is issued by `donat auth key`. The screen reads the
 * engine's public `/scim/v2/ServiceProviderConfig`, which says what is
 * served and which groups are declared (ADR api-surfaces/035) and holds
 * nothing about anybody. How many people each group has is read through
 * GraphQL, under the role viewing the screen: a role that cannot read the
 * users table is shown no count, and a count links to Users filtered by
 * that role. For a role the deployment's `journal:` names, the journal says
 * how the provider's calls of the last 30 days went — the proof it syncs.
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
          <Skeleton className="h-4 w-72" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : (
        <div className="flex flex-col gap-6">
          <Endpoint config={config.status === 'on' ? config.config : undefined} endpoint={endpoint} />
          {config.status === 'on' ? (
            <>
              <Activity />
              <Served config={config.config} />
              <Groups groups={declaredGroups(config.config)} />
            </>
          ) : null}
          {/* Off, the steps are what there is to read; on, they are history. */}
          <SetUp endpoint={endpoint} running={config.status === 'on'} />
        </div>
      )}
    </Page>
  );
}

const DECLARED_HOW = 'Whether SCIM is served, and its groups, are declared in scim.yaml. They change with a deploy, never here.';

/** The provider's REST operations as the journal names them (`scim POST /Users`). */
const SCIM_PREFIX = 'scim ';
const CREATED = ['scim POST /Users'];
const CHANGED = ['scim PATCH /Users/{id}', 'scim PUT /Users/{id}', 'scim PATCH /Groups/{id}', 'scim PUT /Groups/{id}'];
const REMOVED = ['scim DELETE /Users/{id}'];

/**
 * What a SCIM operation is, in words: every method on every resource the
 * engine journals a provider's call as (`scim <METHOD> /Users[/{id}]`,
 * `/Groups[/{id}]` — `crates/server/src/scim.rs`), groups included, whether
 * or not this deployment serves it — a provider may still try.
 */
const OPERATION_WORDS: Record<string, string> = {
  'scim POST /Users': 'Create a person',
  'scim GET /Users': 'Find people',
  'scim GET /Users/{id}': 'Read a person',
  'scim PATCH /Users/{id}': 'Change a person',
  'scim PUT /Users/{id}': 'Replace a person',
  'scim DELETE /Users/{id}': 'Remove a person',
  'scim POST /Groups': 'Create a group',
  'scim GET /Groups': 'List groups',
  'scim GET /Groups/{id}': 'Read a group',
  'scim PATCH /Groups/{id}': 'Change who is in a group',
  'scim PUT /Groups/{id}': 'Replace who is in a group',
  'scim DELETE /Groups/{id}': 'Remove a group',
};

/** A method a provider sent, as what it asks for. */
const METHOD_WORDS: Record<string, string> = {
  GET: 'Read',
  POST: 'Create',
  PUT: 'Replace',
  PATCH: 'Change',
  DELETE: 'Remove',
};

/**
 * A SCIM operation in words. One this screen has no words for — another
 * path, another method — is still said in words ("Create — a request to Bulk
 * from your provider"), never as the journal's `scim …` name; that name is
 * the line under it.
 */
export function operationWords(tool: string): string {
  const known = OPERATION_WORDS[tool];
  if (known) return known;
  const [, method = '', path = ''] = /^scim (\S+) (.*)$/.exec(tool) ?? [];
  const what = path.replace(/^\//, '').split('/')[0];
  const verb = METHOD_WORDS[method.toUpperCase()];
  if (verb && what) return `${verb} — a request to ${what} from your provider`;
  return 'A request from your provider';
}

/** The SCIM operations among a surface's totals, most called first. */
export function scimOperations(totals: ReadonlyMap<string, CallTotal>): { tool: string; total: CallTotal }[] {
  return [...totals.entries()]
    .filter(([tool]) => tool.startsWith(SCIM_PREFIX))
    .map(([tool, total]) => ({ tool, total }))
    .sort((a, b) => b.total.calls - a.total.calls || a.tool.localeCompare(b.tool));
}

/**
 * The provider's calls of the last 30 days, from the journal: workspace-2's
 * stat tiles — people created, changed and removed (answered calls only), and
 * the calls refused or failed — over the operations it called, each linked to
 * its calls. Drawn only for a role the journal is published to; for any other
 * nothing is asked.
 */
function Activity(): ReactElement | null {
  const tools = useAgentTools();
  const offered = tools.status === 'ready' && tools.tools.has('call_totals');
  const canListCalls = tools.status === 'ready' && tools.tools.has('list_calls');
  const from = useWindowStart(MONTH_DAYS);
  const totals = useTotalsByTool(offered, { surface: 'rest', from });
  const journal = useToolCall<{ your_rows: 'own' | 'shared' }>(
    'describe_journal',
    offered && tools.tools.has('describe_journal') ? {} : null,
  );
  if (!offered) return null;
  const operations = totals ? scimOperations(totals) : null;
  const ok = (names: string[]) =>
    operations ? operations.filter((row) => names.includes(row.tool)).reduce((acc, row) => acc + row.total.ok, 0) : null;
  const failed = operations ? operations.reduce((acc, row) => acc + row.total.refused + row.total.error, 0) : null;
  const shown = (value: number | null) => (value === null ? null : formatNumber(value));
  const tiles: StatTile[] = [
    { key: 'created', label: 'People created', value: shown(ok(CREATED)) },
    { key: 'changed', label: 'Changed', value: shown(ok(CHANGED)), note: 'people and group members' },
    { key: 'removed', label: 'Removed', value: shown(ok(REMOVED)) },
    {
      key: 'failed',
      label: 'Refused or failed',
      value: shown(failed),
      note: failed ? 'see the calls below' : undefined,
      alert: Boolean(failed),
    },
  ];
  const own = journal.status === 'ready' && journal.data.your_rows === 'own';
  return (
    <SectionCard
      title="Recent activity"
      description={
        own
          ? 'Your provider’s calls of the last 30 days that your role may read: you are shown only your own calls, so a provider’s may not be among them.'
          : 'Your provider’s calls of the last 30 days, as the journal kept them. Nothing it sent is kept.'
      }
      testId="provisioning-activity"
    >
      <div className="flex flex-col gap-4">
        <StatTiles tiles={tiles} label="Provisioning in the last 30 days" testId="provisioning-activity-tiles" />
        {operations && operations.length === 0 ? (
          <p className="text-sm text-pretty text-muted-foreground" data-testid="provisioning-activity-none">
            No call from a provider in the last 30 days. Once it syncs, its calls are counted here.
          </p>
        ) : operations ? (
          <div className="overflow-hidden rounded-xl border">
            <Table data-testid="provisioning-activity-table">
              <TableHeader>
                <TableRow className="hover:bg-transparent">
                  <TableHead className="pl-4 text-muted-foreground">Operation</TableHead>
                  <TableHead className="text-right text-muted-foreground">Calls</TableHead>
                  <TableHead className="hidden text-right text-muted-foreground sm:table-cell">Refused</TableHead>
                  <TableHead className={cn('text-right text-muted-foreground', !canListCalls && 'pr-4')}>Failed</TableHead>
                  {canListCalls ? <TableHead className="pr-4" /> : null}
                </TableRow>
              </TableHeader>
              <TableBody>
                {operations.map(({ tool, total }) => (
                  <TableRow key={tool}>
                    <TableCell className="pl-4 whitespace-normal">
                      <span className="font-medium">{operationWords(tool)}</span>
                      <span className="block font-mono text-xs text-muted-foreground">{tool.slice(SCIM_PREFIX.length)}</span>
                    </TableCell>
                    <TableCell className="text-right tabular-nums">{formatNumber(total.calls)}</TableCell>
                    <TableCell className="hidden text-right tabular-nums sm:table-cell">{formatNumber(total.refused)}</TableCell>
                    <TableCell className={cn('text-right tabular-nums', total.error > 0 && 'text-destructive', !canListCalls && 'pr-4')}>
                      {formatNumber(total.error)}
                    </TableCell>
                    {canListCalls ? (
                      <TableCell className="pr-4 text-right">
                        <TextLink to={callsLink({ tool, surface: 'rest', range: '30d' })} className="text-xs" data-testid="provisioning-activity-calls">
                          Calls
                        </TextLink>
                      </TableCell>
                    ) : null}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        ) : null}
      </div>
    </SectionCard>
  );
}

/**
 * Where the provider sends people, and whether it may: settings-11's
 * endpoint card — a ruled head with the title and an On badge, the URL on one
 * monospace line to copy, then the endpoint's facts as a description list.
 */
function Endpoint({ config, endpoint }: { config?: ServiceProviderConfig; endpoint: string }): ReactElement {
  if (!config) {
    return (
      <SectionCard
        title="SCIM endpoint"
        badge={
          <>
            <StatusBadge label="Off" tone="neutral" />
            <DeclaredIn file="scim.yaml" how={DECLARED_HOW} />
          </>
        }
        description={
          <span data-testid="provisioning-off">
            Provisioning is off: this deployment declares no <code className="font-mono text-xs">scim.yaml</code>, so no
            provider can reach its people. The steps below turn it on.
          </span>
        }
        testId="provisioning-endpoint"
      />
    );
  }
  const groups = config[GROUPS_EXTENSION]?.groups;
  const facts: { label: string; value: string }[] = [
    { label: 'Signs in with', value: 'An access key issued for the provisioning role' },
    {
      label: 'Finds people',
      value: config.filter?.supported
        ? `By address or id, up to ${formatNumber(config.filter.maxResults ?? 0)} a page`
        : 'Not served',
    },
    {
      label: 'Groups',
      value: groups?.supported ? `${formatNumber(declaredGroups(config).length)} declared` : 'Not served',
    },
    { label: 'Deactivating', value: 'Blocks the person and ends their sessions at once' },
  ];
  return (
    <SectionCard
      title="SCIM endpoint"
      badge={
        <>
          <StatusBadge label="On" tone="positive" />
          <DeclaredIn file="scim.yaml" how={DECLARED_HOW} />
        </>
      }
      description={<CopyableValue value={endpoint} label="tenant URL" testId="provisioning-url" />}
      testId="provisioning-endpoint"
    >
      <dl className="grid gap-x-6 gap-y-4 text-sm sm:grid-cols-[9rem_minmax(0,1fr)]">
        {facts.map((fact) => (
          <Fragment key={fact.label}>
            <dt className="text-muted-foreground">{fact.label}</dt>
            <dd className="-mt-3 min-w-0 sm:mt-0">{fact.value}</dd>
          </Fragment>
        ))}
      </dl>
      <p className="mt-4 text-xs text-pretty text-muted-foreground">
        Give your provider this URL and an access key issued for the provisioning role. Its people appear under Users;
        one it deactivates is blocked and signed out at once.
      </p>
    </SectionCard>
  );
}

/**
 * How it is set up, as three numbered steps: the declaration, the provider's
 * key, and what the provider is given. Open while provisioning is off — it is
 * what there is to do — and closed once it runs, behind "Show the steps".
 */
function SetUp({ endpoint, running }: { endpoint: string; running: boolean }): ReactElement {
  const [open, setOpen] = useState(!running);
  const id = 'provisioning-steps';
  return (
    <SectionCard
      title={running ? 'How it was set up' : 'Set it up'}
      badge={<DeclaredIn file="scim.yaml" how={DECLARED_HOW} />}
      description="Made at deploy time: the declaration with the metadata, the key by whoever runs the deployment. Grant the role its permissions on the users table like any other table’s, and bound them to the people it manages: never an operator’s row."
      action={
        running ? (
          <Button
            variant="outline"
            size="sm"
            aria-expanded={open}
            aria-controls={open ? id : undefined}
            onClick={() => setOpen((shown) => !shown)}
            data-testid="provisioning-steps-toggle"
          >
            {open ? 'Hide the steps' : 'Show the steps'}
          </Button>
        ) : undefined
      }
      testId="provisioning-setup"
    >
      {open ? (
        <div id={id}>
          <Steps
            testId="provisioning-steps"
            steps={[
              {
                key: 'declare',
                title: 'Declare it',
                description: 'Beside the deployment’s metadata. The role is the one the provider’s key is issued for.',
                children: <Code title="scim.yaml" value={SCIM_YAML} />,
              },
              {
                key: 'key',
                title: 'Issue the provider’s key',
                description: 'A user holding that role, and an access key for it. The key is printed once: keep it for the next step.',
                children: <Code title="At deploy time" value={KEY_COMMAND} />,
              },
              {
                key: 'give',
                title: 'Give your provider the URL and the key',
                description: 'In its SCIM settings: the URL as the tenant URL, the key as the secret token.',
                children: (
                  <CopyField
                    id="provisioning-steps-url"
                    label="Tenant URL"
                    value={endpoint}
                    copyLabel="Copy the tenant URL"
                    icon={LinkIcon}
                    testId="provisioning-steps-url"
                  />
                ),
              },
            ]}
          />
        </div>
      ) : undefined}
    </SectionCard>
  );
}

/** A step's code, with its title and a copy button. */
function Code({ title, value }: { title: string; value: string }): ReactElement {
  return (
    <CodeBlock>
      <CodeBlockHeader>
        <CodeBlockTitle>{title}</CodeBlockTitle>
        <CodeBlockActions>
          <CodeBlockCopyButton value={value} />
        </CodeBlockActions>
      </CodeBlockHeader>
      <CodeBlockContent>{value}</CodeBlockContent>
    </CodeBlock>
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
      detail: `userName eq and id eq, up to ${formatNumber(config.filter?.maxResults ?? 0)} a page.`,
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
    <SectionCard title="What your provider can do" badge={<DeclaredIn file="scim.yaml" how={DECLARED_HOW} />} flush>
      <Table data-testid="provisioning-served">
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead className="pl-4 text-muted-foreground">Operation</TableHead>
            <TableHead className="hidden text-muted-foreground sm:table-cell">How</TableHead>
            <TableHead className="pr-4 text-right text-muted-foreground">Served</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {rows.map((row) => (
            <TableRow key={row.what}>
              <TableCell className="pl-4 whitespace-normal">
                <span className="font-medium">{row.what}</span>
                {/* On a phone the "How" column is gone; its sentence sits under the name. */}
                <span className="block text-xs text-muted-foreground sm:hidden">{row.detail}</span>
              </TableCell>
              <TableCell className="hidden whitespace-normal text-muted-foreground sm:table-cell">{row.detail}</TableCell>
              <TableCell className="pr-4 text-right">
                <YesNoBadge value={row.served} />
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </SectionCard>
  );
}

/** Where the people screens list people: the `users` resource of `stands/people.ts`. */
const USERS_LIST = '/users';

/**
 * The Users list showing only the people who have `role`, in the list's own
 * address state — written as its Role facet writes a pick (`withFacet`), so
 * the list opens with that role ticked in the facet, not only filtered.
 */
export function usersWithRole(role: string): string {
  const [filter] = withFacet([], 'user_role', [role]);
  return filteredListHref(USERS_LIST, 'users', filter!);
}

/**
 * The groups `scim.yaml` declares, each the role it gives and how many people
 * have that role — the same settings-11 card table as what the provider may do.
 * A count the role could read links to those people.
 */
function Groups({ groups }: { groups: DeclaredGroup[] }): ReactElement {
  const counts = useGroupCounts(groups);
  const count = (index: number): string => {
    if (counts.status !== 'counted') return '—';
    const { n, capped } = counts.counts[index] ?? { n: 0, capped: false };
    if (n > COUNT_LIMIT) return `${formatNumber(COUNT_LIMIT)}+`;
    return capped ? `at least ${formatNumber(n)}` : formatNumber(n);
  };
  const note =
    counts.status !== 'unreadable'
      ? 'A person is in one group at most: joining one gives its role, leaving it gives the default role back.'
      : counts.reason === 'column'
        ? 'Your role cannot read people’s roles (user_role), so how many people each group has is not shown.'
        : counts.reason === 'table'
          ? 'Your role cannot read the users table, so how many people each group has is not shown.'
          : 'How many people each group has could not be read.';
  if (groups.length === 0) {
    return (
      <SectionCard title="Groups" badge={<DeclaredIn file="scim.yaml" how={DECLARED_HOW} />} testId="provisioning-groups">
        <p className="text-sm text-pretty text-muted-foreground" data-testid="provisioning-no-groups">
          No groups are declared, so your provider cannot give anybody a role. Map the directory’s groups to roles under{' '}
          <code className="font-mono text-xs">groups:</code> in <code className="font-mono text-xs">scim.yaml</code>.
        </p>
      </SectionCard>
    );
  }
  return (
    <SectionCard title="Groups" badge={<DeclaredIn file="scim.yaml" how={DECLARED_HOW} />} flush testId="provisioning-groups">
      <Table data-testid="provisioning-groups-table">
        <TableHeader>
          <TableRow className="hover:bg-transparent">
            <TableHead className="pl-4 text-muted-foreground">Group</TableHead>
            <TableHead className="text-muted-foreground">Role</TableHead>
            <TableHead className="pr-4 text-right text-muted-foreground">People</TableHead>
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
                {counts.status === 'loading' ? (
                  <Skeleton className="ml-auto h-4 w-8" />
                ) : counts.status === 'counted' ? (
                  // The role read them, so it may open them: Users, filtered to this role.
                  <TextLink
                    to={usersWithRole(group.role)}
                    aria-label={`${count(index)} people with role ${group.role}: show them`}
                    data-testid="provisioning-group-people"
                  >
                    {count(index)}
                  </TextLink>
                ) : (
                  count(index)
                )}
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
      <p className="border-t px-4 py-3 text-xs text-pretty text-muted-foreground">{note}</p>
    </SectionCard>
  );
}

/** The settings screens, as the sidebar and the breadcrumbs name them. */
export const SETTINGS_SCREENS: { path: string; label: string; icon: LucideIcon }[] = [
  { path: '/settings/sign-in', label: 'Sign-in', icon: KeyRoundIcon },
  { path: '/settings/assistants', label: 'Assistants', icon: BotIcon },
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
                  aria-current={pathname === screen.path ? 'page' : undefined}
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
