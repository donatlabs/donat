import { useCallback, useEffect, useState, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { UsersRoundIcon } from 'lucide-react';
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
import { Page, PageHeader } from './page';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';

/**
 * Provisioning: whether an identity provider may create, change and remove
 * this deployment's people over SCIM 2.0 (ADR api-surfaces/032), where it
 * sends them, and what it may do. Built from the webhooks settings block
 * (settings-11): the header, the endpoint card with its URL to copy and its
 * status, the table of what is served, and the code blocks that set it up.
 *
 * Read-only. Whether SCIM is served is `scim.yaml`, a deploy-time file; the
 * provider's key is issued by `donat auth key`. The screen reads only the
 * engine's public `/scim/v2/ServiceProviderConfig`, which says what is
 * served and holds nothing about anybody.
 */

const TITLE = 'Provisioning';
const DESCRIPTION =
  'Your identity provider can create, rename, deactivate and remove the people of this deployment over SCIM 2.0, as one role and only within that role’s permissions.';

interface ServiceProviderConfig {
  patch?: { supported?: boolean };
  bulk?: { supported?: boolean };
  filter?: { supported?: boolean; maxResults?: number };
  changePassword?: { supported?: boolean };
  sort?: { supported?: boolean };
}

type Config =
  | { status: 'loading' }
  | { status: 'off' }
  | { status: 'on'; config: ServiceProviderConfig }
  | { status: 'failed'; message: string };

export const SCIM_YAML = `# scim.yaml, beside the deployment's metadata
role: provisioner        # the role the provider's access key is issued for
# default_role: employee # optional: a declared role the provider may insert`;

export const KEY_COMMAND =
  'donat auth user --email scim@example.com --role provisioner\ndonat auth key --email scim@example.com --name identity-provider';

function useServiceProviderConfig(): Config & { reload: () => void } {
  const [state, setState] = useState<Config>({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    let live = true;
    setState({ status: 'loading' });
    fetch('/scim/v2/ServiceProviderConfig', { headers: { accept: 'application/scim+json' } })
      .then(async (response) => {
        if (!live) return;
        if (response.status === 404) return setState({ status: 'off' });
        if (!response.ok) return setState({ status: 'failed', message: `The engine answered ${response.status}.` });
        setState({ status: 'on', config: (await response.json()) as ServiceProviderConfig });
      })
      .catch((error: unknown) => {
        if (live) setState({ status: 'failed', message: error instanceof Error ? error.message : String(error) });
      });
    return () => {
      live = false;
    };
  }, [attempt]);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  return { ...state, reload };
}

export function ProvisioningScreen(): ReactElement {
  const config = useServiceProviderConfig();
  const endpoint = `${window.location.origin}/scim/v2`;
  return (
    <Page className="mx-auto w-full max-w-6xl" testId="provisioning">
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
    { what: 'Groups and bulk', detail: 'Not served.', served: config.bulk?.supported ?? false },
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
                <StatusBadge label={row.served ? 'Yes' : 'No'} tone={row.served ? 'positive' : 'neutral'} />
              </TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Card>
  );
}

/** The sidebar's Settings group: the deployment-wide screens anyone signed in may read. */
export function SettingsNav(): ReactElement {
  const { pathname } = useLocation();
  return (
    <SidebarGroup data-testid="settings-nav">
      <SidebarGroupLabel>Settings</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          <SidebarMenuItem>
            <SidebarMenuButton
              isActive={pathname === '/settings/provisioning'}
              tooltip={TITLE}
              render={<Link to="/settings/provisioning" />}
            >
              <UsersRoundIcon />
              <span>{TITLE}</span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}
