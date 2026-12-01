import { useEffect, useState, type ReactNode } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { useApp, useDataRuntime } from '@refinest/react';
import {
  CheckIcon,
  ChevronsUpDownIcon,
  HistoryIcon,
  LogOutIcon,
  MailIcon,
  MonitorIcon,
  MoonIcon,
  RefreshCwIcon,
  Settings2Icon,
  ServerIcon,
  ShieldXIcon,
  SunIcon,
  TableIcon,
  UserIcon,
  UsersIcon,
  type LucideIcon,
} from 'lucide-react';
import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Separator } from '@/components/ui/separator';
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSkeleton,
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
} from '@/components/ui/sidebar';
import { useAuth } from '../auth/auth-context';
import { AuthOutcome } from '../components/auth-card';
import type { SessionUser } from '../auth/session';
import { AgentNav } from '../panel/agent';
import { AssistantOnboardingItem } from '../panel/assistant-onboarding';
import { DonatMark, PRODUCT_NAME } from '../components/brand';
import { useReadableResources } from '../panel/readable';
import { pluralLabel } from '../panel/resource-meta';
import { RefreshProvider, useRefreshBus } from '../panel/refresh';
import { LoadingState } from '../panel/states';
import { useStand } from '../stands/stand-context';
import { AppBreadcrumbs } from './app-breadcrumbs';
import { RESOURCE_ICON_NAMES, isResourceIconName } from './resource-icons';
import { readTheme, saveTheme, type ThemeChoice } from './theme';

/** The icon a resource's sidebar entry carries; a table for one it does not know. */
const RESOURCE_ICONS: Record<string, LucideIcon> = {
  users: UsersIcon,
  invitations: MailIcon,
  journal: HistoryIcon,
};

/** The product and the deployment this panel is looking at. */
function Brand(): React.ReactElement {
  const { stand } = useStand();
  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <SidebarMenuButton size="lg" className="pointer-events-none">
          <div className="flex aspect-square size-8 items-center justify-center">
            <DonatMark />
          </div>
          <div className="grid flex-1 text-left text-sm leading-tight">
            <span className="truncate font-heading text-base font-medium tracking-tight">{PRODUCT_NAME}</span>
            <span className="truncate text-xs text-muted-foreground">{stand.label}</span>
          </div>
        </SidebarMenuButton>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

/**
 * The deployments this panel can look at, each as the role it acts as there.
 *
 * Listed in the open rather than behind a menu because which deployment, and
 * as which role, is the most important fact on the screen: every row below
 * it is that answer.
 */
function StandSwitcher(): React.ReactElement | null {
  const { stand, stands, select } = useStand();
  const navigate = useNavigate();
  if (stands.length < 2) return null;
  return (
    <SidebarGroup>
      <SidebarGroupLabel>Deployments</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {stands.map((candidate) => {
            const current = candidate.id === stand.id;
            return (
              <SidebarMenuItem key={candidate.id}>
                <SidebarMenuButton
                  isActive={current}
                  aria-current={current ? 'true' : undefined}
                  tooltip={`${candidate.label} (${candidate.role})`}
                  onClick={() => {
                    if (current) return;
                    select(candidate.id);
                    // The route belongs to the stand that was showing: another
                    // deployment does not have it. `/` resolves to whatever the
                    // new stand's registry lists first.
                    navigate('/', { replace: true });
                  }}
                >
                  {current ? <CheckIcon /> : <ServerIcon />}
                  <span className="truncate">{candidate.label}</span>
                  <span className="ml-auto text-xs text-muted-foreground">{candidate.role}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

/**
 * One entry per resource the stand declares, in registration order — and,
 * under them, the Agent group: the agent screens the engine's `tools/list`
 * gives this role, or nothing for a role it gives none.
 */
function ResourceNav(): React.ReactElement {
  return (
    <>
      <DataNav />
      <AgentNav />
      <WorkspaceNav />
    </>
  );
}

/**
 * The sidebar's last group, at its foot (app-shell-5's secondary navigation):
 * the one Settings entry, whose sections the Settings page lists itself, and,
 * until the person's assistant has made its first request, the entry that
 * gets them there.
 */
function WorkspaceNav(): React.ReactElement {
  const { pathname } = useLocation();
  const inSettings = pathname === '/settings' || pathname.startsWith('/settings/');
  return (
    <SidebarGroup className="mt-auto" data-testid="workspace-nav">
      <SidebarGroupContent>
        <SidebarMenu>
          <AssistantOnboardingItem />
          <SidebarMenuItem>
            <SidebarMenuButton
              isActive={inSettings}
              aria-current={inSettings ? 'page' : undefined}
              tooltip="Settings"
              render={<Link to="/settings" />}
              data-testid="nav-settings"
            >
              <Settings2Icon />
              <span>Settings</span>
            </SidebarMenuButton>
          </SidebarMenuItem>
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

/**
 * The stand's resources the role may read, and only those: a list it cannot
 * read is a refused query and a failed screen, journalled each time it is
 * opened. Grouped by the label each resource declares (`nav`), in the order
 * the groups first appear — an application's own tables under Data, the
 * engine's people under Access — and a group none of whose tables the role
 * reads is not drawn at all. One entry alone needs no heading over it (the
 * console's Organizations): the label sorts entries, and there is nothing to
 * sort. Skeleton rows while the schema is read.
 */
function DataNav(): React.ReactElement | null {
  const app = useApp();
  const { stand } = useStand();
  const { pathname } = useLocation();
  const readable = useReadableResources();
  const navOf = (name: string) => stand.resources.find((entry) => entry.name === name)?.nav;
  const groupOf = (name: string) => navOf(name) || 'Data';
  if (readable === undefined) {
    const first = app.registry.list().find((def) => navOf(def.name) !== false);
    return (
      <SidebarGroup aria-busy="true" data-testid="data-nav-loading">
        <SidebarGroupLabel>{first ? groupOf(first.name) : 'Data'}</SidebarGroupLabel>
        <SidebarGroupContent>
          <SidebarMenu>
            {[0, 1, 2].map((index) => (
              <SidebarMenuItem key={index}>
                <SidebarMenuSkeleton showIcon />
              </SidebarMenuItem>
            ))}
          </SidebarMenu>
        </SidebarGroupContent>
      </SidebarGroup>
    );
  }
  const groups = new Map<string, ReturnType<typeof app.registry.list>>();
  for (const def of app.registry.list()) {
    // A resource read only from the records it points at has no entry of its own.
    if (!readable.includes(def.name) || navOf(def.name) === false) continue;
    const label = groupOf(def.name);
    groups.set(label, [...(groups.get(label) ?? []), def]);
  }
  if (groups.size === 0) return null;
  return (
    <>
      {[...groups].map(([group, defs]) => (
        <SidebarGroup key={group} data-testid={`nav-${group.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`}>
          {groups.size > 1 || defs.length > 1 ? <SidebarGroupLabel>{group}</SidebarGroupLabel> : null}
          <SidebarGroupContent>
            <SidebarMenu>
              {defs.map((def) => {
                const href = (def.basePath ?? `/${def.name}`).replace(/\/$/, '');
                const label = pluralLabel(def, def.name);
                const declared = stand.resources.find((entry) => entry.name === def.name)?.icon;
                const Icon =
                  (isResourceIconName(declared) ? RESOURCE_ICON_NAMES[declared] : undefined) ??
                  RESOURCE_ICONS[def.name] ??
                  TableIcon;
                const active = pathname === href || pathname.startsWith(`${href}/`);
                return (
                  <SidebarMenuItem key={def.name}>
                    <SidebarMenuButton
                      isActive={active}
                      // `isActive` only styles it; the link it renders says
                      // which screen is this one.
                      aria-current={active ? 'page' : undefined}
                      tooltip={label}
                      render={<Link to={href} />}
                    >
                      <Icon />
                      <span>{label}</span>
                    </SidebarMenuButton>
                  </SidebarMenuItem>
                );
              })}
            </SidebarMenu>
          </SidebarGroupContent>
        </SidebarGroup>
      ))}
    </>
  );
}

/** Who is signed in, and the way to their own account, the theme, and out. */
function UserMenu({
  name,
  detail,
  onSignOut,
}: {
  name: string;
  detail: string;
  onSignOut: () => void;
}): React.ReactElement {
  const [theme, setTheme] = useState<ThemeChoice>(readTheme);
  const initials = name.slice(0, 2).toUpperCase();
  const who = (
    <>
      <Avatar className="size-8 rounded-lg">
        <AvatarFallback className="rounded-lg">{initials}</AvatarFallback>
      </Avatar>
      <div className="grid flex-1 text-left text-sm leading-tight">
        <span className="truncate font-medium">{name}</span>
        <span className="truncate text-xs text-muted-foreground">{detail}</span>
      </div>
    </>
  );
  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <DropdownMenu>
          <DropdownMenuTrigger
            data-testid="nav-user"
            render={<SidebarMenuButton size="lg" className="data-popup-open:bg-sidebar-accent" />}
          >
            {who}
            <ChevronsUpDownIcon className="ml-auto size-4" />
          </DropdownMenuTrigger>
          <DropdownMenuContent className="min-w-56" side="top" align="start">
            <DropdownMenuGroup>
              <DropdownMenuLabel className="flex items-center gap-2 font-normal">{who}</DropdownMenuLabel>
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuItem data-testid="nav-account" render={<Link to="/account" />}>
                <UserIcon />
                Your account
              </DropdownMenuItem>
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuGroup>
              <DropdownMenuLabel>Theme</DropdownMenuLabel>
              <DropdownMenuRadioGroup
                value={theme}
                onValueChange={(value) => {
                  const choice = value as ThemeChoice;
                  setTheme(choice);
                  saveTheme(choice);
                }}
              >
                <DropdownMenuRadioItem value="light">
                  <SunIcon />
                  Light
                </DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="dark">
                  <MoonIcon />
                  Dark
                </DropdownMenuRadioItem>
                <DropdownMenuRadioItem value="system">
                  <MonitorIcon />
                  System
                </DropdownMenuRadioItem>
              </DropdownMenuRadioGroup>
            </DropdownMenuGroup>
            <DropdownMenuSeparator />
            <DropdownMenuItem data-testid="nav-user:logout" onClick={onSignOut}>
              <LogOutIcon />
              Sign out
            </DropdownMenuItem>
          </DropdownMenuContent>
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

/**
 * Refreshes what the screen shows: every live data-runtime query (the record
 * lists) and every loader registered with the refresh bus (the agent and
 * settings screens). It spins while any of them is fetching.
 */
function RefreshButton(): React.ReactElement {
  const runtime = useDataRuntime();
  const bus = useRefreshBus();
  const [refreshing, setRefreshing] = useState(false);
  return (
    <Button
      type="button"
      size="icon-sm"
      variant="ghost"
      aria-label="Refresh"
      data-testid="refresh"
      aria-busy={refreshing || bus.busy || undefined}
      disabled={refreshing}
      onClick={async () => {
        setRefreshing(true);
        try {
          bus.refreshAll();
          await runtime.queryClient.invalidateQueries({
            predicate: (q) => q.queryKey[0] === 'refinest-data' && q.queryKey[1] === 1,
          });
        } finally {
          setRefreshing(false);
        }
      }}
    >
      <RefreshCwIcon className={refreshing || bus.busy ? 'animate-spin' : undefined} />
    </Button>
  );
}

/**
 * A signed-in account this panel's role was not granted to: a refusal, drawn
 * as every screen outside the shell is — AuthCard, through AuthOutcome (the
 * sign-in block's frame with sign-in-11's icon chip) — with one way on, a
 * full-width Sign out.
 */
function WrongRole({
  wanted,
  granted,
  onSignOut,
}: {
  wanted: string;
  granted: string[];
  onSignOut: () => void;
}): React.ReactElement {
  return (
    <AuthOutcome
      icon={ShieldXIcon}
      title="This account cannot use the panel"
      testId="wrong-role"
      description={
        <>
          It is signed in, but{' '}
          {wanted ? (
            <>
              the panel acts as <code className="text-foreground">{wanted}</code> and this account
              holds{' '}
            </>
          ) : (
            <>this account holds </>
          )}
          {granted.length ? (
            <>
              only{' '}
              {granted.map((role, index) => (
                <span key={role}>
                  {index > 0 ? ', ' : ''}
                  <code className="text-foreground">{role}</code>
                </span>
              ))}
            </>
          ) : (
            'no roles'
          )}
          . Somebody who manages this deployment's people can grant it.
        </>
      }
      action={{ label: 'Sign out', onClick: onSignOut, testId: 'wrong-role-sign-out' }}
    />
  );
}

/**
 * The shell: app-shell-4 — the "Donat" Sidebar (stand, resources, the
 * agent and settings screens, the signed-in person) and a header with
 * breadcrumbs, the active role and Refresh — and the auth guard.
 *
 * The header shows the active role because it is the only thing that decides
 * what this panel can do. There is no admin role in this engine — the panel is
 * that role and nothing more — so naming it in the chrome is honest rather
 * than decorative.
 */
export default function AppShell({ children }: { children: ReactNode }): React.ReactElement {
  const auth = useAuth();
  const { stand } = useStand();
  const location = useLocation();
  const [checked, setChecked] = useState(false);
  // What the engine says this session is acting as, for the places that
  // display it. A stand that names no role learns it only from the session.
  const [sessionRole, setSessionRole] = useState('');
  // Who is signed in, when the engine's own login signed them in. A session
  // whose token came from another issuer names a role and nobody.
  const [sessionUser, setSessionUser] = useState<SessionUser | undefined>();
  // Set when the caller is signed in but their token does not grant the role
  // this stand runs as. Not an error: an answer.
  const [wrongRole, setWrongRole] = useState<{ wanted: string; granted: string[] } | undefined>();

  // Ask the engine who this browser is, before rendering anything that would
  // query it. A refused request is not a reliable signal on its own: a
  // deployment that sets `DONAT_GRAPHQL_UNAUTHORIZED_ROLE` answers an
  // unauthenticated request successfully, as that role. The cookie is
  // `HttpOnly`, so only the engine can say, and `/auth/session` is it saying so.
  useEffect(() => {
    let cancelled = false;
    void auth.session().then((session) => {
      if (cancelled) return;
      if (!session.authenticated) {
        auth.signIn(location.pathname);
        return;
      }
      // A session good only for choosing a new password is sent to do that;
      // every query from here would be refused until it has.
      if (session.passwordChangeRequired) {
        window.location.assign(
          `/password?redirect=${encodeURIComponent(`${location.pathname}${location.search}`)}`,
        );
        return;
      }
      // A stand *is* a role, and a token that does not grant it will have every
      // query refused. Saying so here turns a screen full of failed requests
      // into one sentence. An engine that sends no list is not second-guessed;
      // an account granted nothing at all is caught whether or not a role was
      // named.
      if (session.roles) {
        const granted = [...session.roles];
        const refused = stand.role ? !granted.includes(stand.role) : granted.length === 0;
        if (refused) setWrongRole({ wanted: stand.role, granted });
      }
      setSessionRole(session.role ?? '');
      setSessionUser(session.user);
      setChecked(true);
    });
    return () => {
      cancelled = true;
    };
    // The check belongs to the browser's session, not to the route it is on;
    // switching stands switches roles, so the role is in here.
  }, [auth, stand.role]);

  if (!checked) return <LoadingState label="Signing in…" />;

  if (wrongRole) {
    return <WrongRole {...wrongRole} onSignOut={() => void auth.signOut()} />;
  }

  const role = stand.role || sessionRole;
  const name = sessionUser?.name || sessionUser?.email || role || 'signed in';
  // Under the name: the address, when the name is not already it. A session
  // the engine did not issue names nobody, and is called what it is.
  const detail = sessionUser
    ? sessionUser.name && sessionUser.email
      ? sessionUser.email
      : role || 'signed in'
    : 'engine session';

  return (
    <RefreshProvider>
      <SidebarProvider>
        <Sidebar collapsible="icon" variant="inset">
          <SidebarHeader>
            <Brand />
          </SidebarHeader>
          <SidebarContent>
            <StandSwitcher />
            <ResourceNav />
          </SidebarContent>
          <SidebarFooter>
            <UserMenu name={name} detail={detail} onSignOut={() => void auth.signOut()} />
          </SidebarFooter>
          <SidebarRail />
        </Sidebar>
        <SidebarInset className="min-w-0">
          <header
            className="flex h-14 shrink-0 items-center gap-2 border-b border-border px-4"
            data-testid="app-header"
          >
            <SidebarTrigger className="-ml-1" data-testid="sidebar-trigger" />
            <Separator orientation="vertical" className="mr-1 data-vertical:h-4 data-vertical:self-center" />
            <div className="min-w-0 flex-1">
              <AppBreadcrumbs />
            </div>
            <Badge variant="outline">role: {role || '—'}</Badge>
            <RefreshButton />
          </header>
          {/* `min-w-0`: a screen never widens the window past its slot — a word
              too long to wrap (an address in a title) is cut or scrolls
              inside the screen, not beside the sidebar. */}
          <main id="content" className="min-w-0 flex-1" data-testid="app-main">
            {children}
          </main>
        </SidebarInset>
      </SidebarProvider>
    </RefreshProvider>
  );
}
