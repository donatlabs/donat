import type { ReactElement } from 'react';
import { useMemo } from 'react';
import { BrowserRouter, Navigate, Outlet, Route, Routes } from 'react-router';
import { generateRouteDescriptors, useApp, type RouteDescriptor } from '@refinest/react';
import { Providers } from './components/providers';
import AppShell from './layout/app-shell';
import { AccountScreen } from './pages/account';
import { ChangePasswordPage } from './pages/change-password';
import ConnectPage from './pages/connect';
import { DevicePage } from './pages/device';
import InvitationPage from './pages/invitation';
import LoginPage from './pages/login';
import RecoverPage from './pages/recover';
import SignupPage from './pages/signup';
import { ResourceCreateBody } from './pages/resources/create';
import { ResourceEditBody } from './pages/resources/edit';
import { ResourceListBody } from './pages/resources/list';
import { ResourceShowBody } from './pages/resources/show';
import { ApprovalsScreen } from './panel/agent-approvals';
import { JournalScreen } from './panel/agent-journal';
import { UnansweredScreen } from './panel/agent-unanswered';
import { ProvisioningScreen } from './panel/provisioning';
import { AssistantsSettingsScreen } from './panel/settings-assistants';
import { SignInSettingsScreen } from './panel/settings-sign-in';
import { ConfigurationSettingsScreen } from './panel/settings-configuration';
import { SettingsLayout } from './panel/settings-layout';
import { Page } from './panel/page';
import { NotFound, RecordSkeleton } from './panel/resource-show';
import { Landing, ReadableResource } from './panel/reachable';
// The people screens' dialogs — inviting, sign-in links, blocking — register
// themselves by the names `stands/people.ts` asks for.
import './panel/people';
import './panel/command-action';

import { ServersScreen } from './panel/agent-servers';
import { ConnectionsScreen } from './panel/agent-connections';
import { KnowledgeScreen } from './panel/agent-knowledge';
import { MemoryScreen } from './panel/agent-memory';
import { NumbersScreen } from './panel/agent-numbers';
import { OverviewScreen } from './panel/agent-overview';
import { ConnectYourAgent } from './panel/connect-your-agent';

/**
 * Routing. The hand-written routes are the ones about a session — signing in,
 * registering, accepting an invitation, and the signed-in person's own
 * account — and everything else is generated from the resource registry:
 * `generateRouteDescriptors` yields a `list` / `show` / `edit` / `create`
 * descriptor per registered resource, and `pages/resources/` supplies the four
 * connected bodies. Adding a resource to `refinest-app.ts` adds its routes and
 * its sidebar entry; there is nothing to register here.
 */

// `Extract<RouteDescriptor, { action: 'list' | 'edit' }>` would resolve to
// `never`: `ResourceRouteDescriptor.action` is `'list' | 'show' | 'edit' |
// 'create'`, which is not assignable to `'list' | 'edit'`, so Extract's
// per-member assignability check rejects the whole variant. Narrow on the
// `resource` field instead (absent on `CustomPageRouteDescriptor`, which
// carries `page`), then filter by action at runtime.
type ResourceRoute = Extract<RouteDescriptor, { resource: string }>;

function isResourceRoute(descriptor: RouteDescriptor): descriptor is ResourceRoute {
  return 'resource' in descriptor;
}

/** Auth-guarded shell wrapper — `<AppShell>` owns the redirect-to-login check. */
function AdminFrame(): ReactElement {
  return (
    <AppShell>
      <Outlet />
    </AppShell>
  );
}

/** An address no screen answers, said the way a record that is not there is (empty-section-1). */
function NotFoundView(): ReactElement {
  return (
    <Page>
      <NotFound
        title="No such page"
        description="Nothing in this panel lives at this address. The link may be old, or mistyped."
        back={{ to: '/', label: 'Go to the start' }}
      />
    </Page>
  );
}

export function AppRoutes(): ReactElement {
  const app = useApp();
  const descriptors = useMemo(() => generateRouteDescriptors(app), [app]);
  const resourceRoutes = useMemo(
    () =>
      descriptors
        .filter(isResourceRoute)
        .filter(
          (d) =>
            d.action === 'list' ||
            d.action === 'show' ||
            d.action === 'edit' ||
            d.action === 'create',
        ),
    [descriptors],
  );

  return (
    <Routes>
      <Route path="/login" element={<LoginPage />} />
      {/*
        Outside the guarded shell, like `/login`: nobody is signed in yet on
        either. The invitation's address is the one the engine prints and a
        deployment sends, `<origin>/invitation/<id>`.
      */}
      <Route path="/signup" element={<SignupPage />} />
      <Route path="/recover" element={<RecoverPage />} />
      <Route path="/invitation/:id" element={<InvitationPage />} />
      {/*
        Where the engine sends a person whom an application asked to act for —
        an agent's MCP client. A page of its own rather than a screen of the
        shell: the person arrives from another program, and it signs them in
        first when it has to.
      */}
      <Route path="/connect" element={<ConnectPage />} />
      {/*
        A password somebody else knows is changed here before the session is
        good for anything else (ADR api-surfaces/021); a device without a
        browser is approved here with the code it shows (022).
      */}
      <Route path="/password" element={<ChangePasswordPage />} />
      <Route path="/device" element={<DevicePage />} />
      <Route element={<AdminFrame />}>
        {/* The first screen this role may reach: never a list it would only see refused. */}
        <Route index element={<Landing />} />
        {/* Inside the shell: it is about a session, and the shell is what
            establishes that there is one. */}
        <Route path="/account" element={<AccountScreen />} />
        {/*
          The agent screens: what the engine's MCP tools answer the signed-in
          person, asked over /mcp with their own session. Each screen checks
          `tools/list` itself, so a role sent to one it is not given is told so.
          The overview comes first: it is where a role that reads no table
          lands, when it has any of the tools behind its cards.
        */}
        <Route path="/agent" element={<OverviewScreen />} />
        <Route path="/agent/connect" element={<ConnectYourAgent />} />
        <Route path="/agent/knowledge" element={<KnowledgeScreen />} />
        <Route path="/agent/memory" element={<MemoryScreen />} />
        <Route path="/agent/numbers" element={<NumbersScreen />} />
        <Route path="/agent/approvals" element={<ApprovalsScreen />} />
        <Route path="/agent/calls" element={<JournalScreen />} />
        <Route path="/agent/unanswered" element={<UnansweredScreen />} />
        {/* Settings is one place in the sidebar; its sections are listed on it. */}
        <Route
          element={
            <SettingsLayout>
              <Outlet />
            </SettingsLayout>
          }
        >
          <Route path="/settings" element={<Navigate to="/settings/assistants" replace />} />
          <Route path="/settings/assistants" element={<AssistantsSettingsScreen />} />
          <Route path="/settings/sign-in" element={<SignInSettingsScreen />} />
          <Route path="/settings/provisioning" element={<ProvisioningScreen />} />
          <Route path="/settings/configuration" element={<ConfigurationSettingsScreen />} />
        </Route>

        <Route path="/agent/servers" element={<ServersScreen />} />
        <Route path="/agent/connections" element={<ConnectionsScreen />} />
        {resourceRoutes.map((descriptor) => (
          <Route
            key={`${descriptor.resource}:${descriptor.action}`}
            path={descriptor.path}
            element={
              // Mounted only for a role that may read the resource: an
              // address naming one it may not says so and asks nothing.
              <ReadableResource
                resource={descriptor.resource}
                checking={descriptor.action === 'show' || descriptor.action === 'edit' ? <RecordSkeleton /> : undefined}
              >
                {descriptor.action === 'list' ? (
                  <ResourceListBody resource={descriptor.resource} />
                ) : descriptor.action === 'show' ? (
                  <ResourceShowBody resource={descriptor.resource} />
                ) : descriptor.action === 'create' ? (
                  <ResourceCreateBody resource={descriptor.resource} />
                ) : (
                  <ResourceEditBody resource={descriptor.resource} />
                )}
              </ReadableResource>
            }
          />
        ))}
        <Route path="*" element={<NotFoundView />} />
      </Route>
    </Routes>
  );
}

export function App(): ReactElement {
  return (
    <BrowserRouter>
      <Providers>
        <AppRoutes />
      </Providers>
    </BrowserRouter>
  );
}
