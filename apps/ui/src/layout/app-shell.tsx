import { useEffect, useState, type ReactNode } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { useApp, useDataRuntime } from '@refinest/react';
import {
  CheckIcon,
  ChevronsUpDownIcon,
  DatabaseIcon,
  HistoryIcon,
  LogOutIcon,
  MailIcon,
  MonitorIcon,
  MoonIcon,
  RefreshCwIcon,
  ServerIcon,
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
  SidebarProvider,
  SidebarRail,
  SidebarTrigger,
} from '@/components/ui/sidebar';
import { useAuth } from '../auth/auth-context';
import type { SessionUser } from '../auth/session';
import { AgentNav } from '../panel/agent';
import { SettingsNav } from '../panel/provisioning';
import { pluralLabel } from '../panel/resource-meta';
import { LoadingState } from '../panel/states';
import { useStand } from '../stands/stand-context';
import { AppBreadcrumbs } from './app-breadcrumbs';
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
          <div className="flex aspect-square size-8 items-center justify-center rounded-lg bg-sidebar-primary text-sidebar-primary-foreground">
            <DatabaseIcon className="size-4" />
          </div>
          <div className="grid flex-1 text-left text-sm leading-tight">
            <span className="truncate font-semibold">donat</span>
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
  const app = useApp();
  const { stand } = useStand();
  const { pathname } = useLocation();
  // Grouped by the label each resource declares (`nav`), in the order the
  // groups first appear: an application's own tables under Data, the engine's
  // people under Access.
  const groups = new Map<string, ReturnType<typeof app.registry.list>>();
  for (const def of app.registry.list()) {
    const label = stand.resources.find((entry) => entry.name === def.name)?.nav ?? 'Data';
    groups.set(label, [...(groups.get(label) ?? []), def]);
  }
  return (
    <>
      {[...groups].map(([label, defs]) => (
        <SidebarGroup key={label}>
          <SidebarGroupLabel>{label}</SidebarGroupLabel>
          <SidebarGroupContent>
            <SidebarMenu>
              {defs.map((def) => {
                const href = (def.basePath ?? `/${def.name}`).replace(/\/$/, '');
                const label = pluralLabel(def, def.name);
                const Icon = RESOURCE_ICONS[def.name] ?? TableIcon;
                const active = pathname === href || pathname.startsWith(`${href}/`);
                return (
                  <SidebarMenuItem key={def.name}>
                    <SidebarMenuButton isActive={active} tooltip={label} render={<Link to={href} />}>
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
      <AgentNav />
      <SettingsNav />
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

/** Invalidates every live data-runtime query so the current view refetches. */
function RefreshButton(): React.ReactElement {
  const runtime = useDataRuntime();
  const [refreshing, setRefreshing] = useState(false);
  return (
    <Button
      type="button"
      size="icon-sm"
      variant="ghost"
      aria-label="Refresh"
      data-testid="refresh"
      disabled={refreshing}
      onClick={async () => {
        setRefreshing(true);
        try {
          await runtime.queryClient.invalidateQueries({
            predicate: (q) => q.queryKey[0] === 'refinest-data' && q.queryKey[1] === 1,
          });
        } finally {
          setRefreshing(false);
        }
      }}
    >
      <RefreshCwIcon className={refreshing ? 'animate-spin' : undefined} />
    </Button>
  );
}

/** A signed-in account this panel's role was not granted to. */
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
    <div className="flex min-h-svh items-center justify-center bg-background p-6">
      <div className="w-full max-w-md space-y-6" data-testid="wrong-role">
        <div className="space-y-3">
          <h1 className="mb-0 heading-md">This account cannot use the panel</h1>
          <p className="text-sm text-muted-foreground">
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
          </p>
        </div>
        <Button variant="outline" data-testid="wrong-role-sign-out" onClick={onSignOut}>
          Sign out
        </Button>
      </div>
    </div>
  );
}

/**
 * The shell: the "Donat" Sidebar component (the free app shell, app-shell-1, is
 * a top bar; the sidebar shells are Pro) — stand, resources, the signed-in
 * person — a header with breadcrumbs, the active role and refresh, and the
 * auth guard.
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
      <SidebarInset>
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
        <main id="content" className="flex-1">
          {children}
        </main>
      </SidebarInset>
    </SidebarProvider>
  );
}
