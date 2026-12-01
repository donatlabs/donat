import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppRoutes } from './app';
import { BrowserRouter, MemoryRouter, useLocation } from 'react-router';
import { Providers } from './components/providers';
import { forgetAgentTools } from './panel/agent';
import { standFromConfig, standsFromEnv } from './stands';

/**
 * Two stands, as a deployment would configure them: the same engine seen
 * through two roles. The panel ships no deployment of its own, so a test
 * supplies one exactly the way `VITE_DONAT_STANDS` does.
 */
const STANDS = [
  standFromConfig(
    {
      id: 'support',
      label: 'Support desk',
      role: 'support',
      users: { table: 'customer', nameField: 'name', emailField: 'email' },
    },
    { graphqlUrl: '/v1/graphql', role: 'admin' },
  ),
  standFromConfig(
    {
      id: 'back-office',
      label: 'Back office',
      role: 'operator',
      users: { table: 'account', nameField: 'full_name', emailField: 'login' },
    },
    { graphqlUrl: '/v1/graphql', role: 'admin' },
  ),
];

function App(): React.ReactElement {
  return (
    <BrowserRouter>
      <Providers stands={STANDS}>
        <AppRoutes />
      </Providers>
    </BrowserRouter>
  );
}

/**
 * Mount test for the whole application.
 *
 * The unit and smoke suites cover the data layer; nothing there would notice a
 * broken mount — a provider in the wrong order, a registry that never becomes
 * ready, a resource whose relation target is registered after it (that last
 * one is how the group/resource name collision that sent `hrefFor` into
 * infinite recursion was found). This renders the real `<App>` over a stubbed
 * engine.
 *
 * It also covers the thing a data-layer test cannot see at all: switching
 * stands has to rebuild the registry, the endpoint and the cache together.
 */

const PEOPLE = [{ id: 1, name: 'Alice', email: 'alice@example.com' }];
const OTHER_PEOPLE = [{ id: 9, full_name: 'Morgan', login: 'morgan@example.com' }];

/** The engine's per-role schema, as `__type(name: "query_root")` answers it. */
function schemaOf(roots: string[]): Response {
  return new Response(JSON.stringify({ data: { __type: { fields: roots.map((name) => ({ name })) } } }), {
    status: 200,
    headers: { 'content-type': 'application/json' },
  });
}

/**
 * Answers whichever collection the document asked for, and answers
 * `/auth/session` the way a deployment with an unauthorized role does:
 * successfully, with `authenticated` saying which caller this is.
 */
function engineStub(status = 200, authenticated = true, roles?: string[]) {
  return vi.fn<typeof fetch>(async (input, init) => {
    if (String(input).includes('/auth/session')) {
      return new Response(
        JSON.stringify({
          authenticated,
          role: authenticated ? 'support' : 'anonymous',
          // Both stands' roles by default: a panel serving several stands is
          // one person whose token grants each of them, and a token that did
          // not would (correctly) be refused at the stand it does not cover.
          roles: roles ?? (authenticated ? ['support', 'operator'] : ['anonymous']),
        }),
        { status: 200, headers: { 'content-type': 'application/json' } },
      );
    }
    if (status !== 200) return new Response('', { status });
    const body = JSON.parse((init?.body as string) ?? '{}') as { query: string };
    // Both stands' people tables are readable to the roles that run them.
    if (body.query?.includes('PanelReadableRoots')) return schemaOf(['customer', 'account']);
    const data = body.query.includes('aggregate')
      ? { meta: { aggregate: { count: 1 } } }
      : { items: body.query.includes('customer(') ? PEOPLE : OTHER_PEOPLE };
    return new Response(JSON.stringify({ data }), {
      status: 200,
      headers: { 'content-type': 'application/json' },
    });
  });
}

/** The panel navigates the whole browser to log in; jsdom implements neither. */
function stubNavigation() {
  const assign = vi.fn();
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: { ...window.location, assign, pathname: '/users' },
  });
  return assign;
}

function roleOf(call: [unknown, RequestInit | undefined] | undefined): unknown {
  return (call?.[1]?.headers as Record<string, string> | undefined)?.['X-Donat-Role'];
}

describe('the panel', () => {
  beforeEach(() => {
    window.localStorage.clear();
    window.history.pushState({}, '', '/users');
  });

  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    window.localStorage.clear();
  });

  it('opens on the platform view: this deployment’s people', async () => {
    vi.stubGlobal('fetch', engineStub());
    render(<App />);

    await waitFor(
      () => {
        expect(screen.getAllByText('Alice').length).toBeGreaterThan(0);
      },
      { timeout: 5000 },
    );

    // The sidebar is registry-driven, and the stand switcher names every
    // deployment this panel serves.
    expect(screen.getAllByText(/Users/i).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/Back office/i).length).toBeGreaterThan(0);

    // The active role is named in the chrome, because it is the only thing
    // that decides what this panel can do — and it is the stand's role, not a
    // global one.
    expect(screen.getByText('role: support')).toBeDefined();

    // The first call establishes who the caller is; the data plane is only
    // asked afterwards, and asked as the stand's role.
    const calls = (globalThis.fetch as ReturnType<typeof engineStub>).mock.calls;
    expect(String(calls[0]?.[0])).toContain('/auth/session');
    const dataCalls = calls.filter((call) => !String(call[0]).startsWith('/auth/'));
    expect(dataCalls.length).toBeGreaterThan(0);
    expect(roleOf(dataCalls[0] as never)).toBe('support');
    // Every request carries the cookie; the panel holds no credential itself.
    expect(dataCalls[0]?.[1]?.credentials).toBe('include');
  });

  it('says where a settings screen is, and its Refresh reads the screen again', async () => {
    window.history.pushState({}, '', '/settings/provisioning');
    vi.stubGlobal('fetch', engineStub());
    render(<App />);

    const crumbs = await screen.findByTestId('header-breadcrumbs', undefined, { timeout: 5000 });
    // app-shell-4: the group, then the screen; the group is hidden on a phone.
    expect(crumbs.textContent).toBe('SettingsProvisioning');
    expect(screen.getByText('Settings', { selector: '[data-testid="header-breadcrumbs"] span' }).closest('li')?.className).toContain(
      'hidden md:inline-flex',
    );
    expect(screen.getByRole('heading', { level: 1, name: 'Provisioning' })).toBeDefined();

    const reads = () =>
      (globalThis.fetch as ReturnType<typeof engineStub>).mock.calls.filter((call) =>
        String(call[0]).includes('/scim/v2/ServiceProviderConfig'),
      ).length;
    await waitFor(() => expect(reads()).toBe(1));
    fireEvent.click(screen.getByTestId('refresh'));
    await waitFor(() => expect(reads()).toBe(2));

    // The sidebar says which screen is this one, to assistive technology too
    // (`isActive` alone only styles it), and says it of that one only.
    // Settings is one entry in the sidebar; the section is current in the
    // Settings page's own list.
    const current = document.querySelectorAll('[data-sidebar="menu-button"][aria-current="page"]');
    expect([...current].map((link) => link.textContent)).toEqual(['Settings']);
    expect(current[0]?.tagName).toBe('A');
    const section = screen.getByTestId('settings-sections').querySelectorAll('[aria-current="page"]');
    expect([...section].map((link) => link.textContent)).toEqual(['Provisioning']);
    expect(current[0]?.getAttribute('href')).toBe('/settings');
    expect(section[0]?.getAttribute('href')).toBe('/settings/provisioning');
  });

  it('switches stands, and the role switches with it', async () => {
    vi.stubGlobal('fetch', engineStub());
    const { getAllByText } = render(<App />);

    await waitFor(() => expect(screen.getAllByText('Alice').length).toBeGreaterThan(0), { timeout: 5000 });

    getAllByText(/Back office/i)[0].click();

    await waitFor(
      () => {
        expect(screen.getByText('role: operator')).toBeDefined();
      },
      { timeout: 5000 },
    );
    // The other deployment's people are what the screen shows now.
    await waitFor(() => expect(screen.getAllByText('Morgan').length).toBeGreaterThan(0));

    // Requests from the stand that was replaced may still be settling, so the
    // claim is about what the new stand asked as, not about which call landed
    // last: the catalogue stand read something, and read it as `staff`.
    const calls = (globalThis.fetch as ReturnType<typeof engineStub>).mock.calls;
    const asOperator = calls.filter((call) => roleOf(call as never) === 'operator');
    expect(asOperator.length).toBeGreaterThan(0);
    // A stand IS a role: the second deployment's table was never asked for as
    // the first one's role, and neither the other way round.
    expect(
      asOperator.every((call) => !String((call[1]?.body as string) ?? '').includes('customer(')),
    ).toBe(true);
  });

  it('hands the browser to the sign-in screen when the engine says it is nobody', async () => {
    const assign = stubNavigation();
    // The case that motivated the check: the engine answers *successfully* as
    // its unauthorized role, so nothing is refused and there is no 401 to
    // react to. The panel still has to send the operator to log in.
    vi.stubGlobal('fetch', engineStub(200, false));
    render(<App />);

    await waitFor(
      () => {
        expect(assign).toHaveBeenCalled();
      },
      { timeout: 5000 },
    );
    // The panel's own screen, not a route of the engine's — and it asks to
    // come back where the operator was.
    expect(assign.mock.calls[0]?.[0]).toBe(`/login?redirect=${encodeURIComponent('/users')}`);

    // Nothing was asked of the data plane before the caller was known.
    const calls = (globalThis.fetch as ReturnType<typeof engineStub>).mock.calls;
    expect(calls.every((call) => String(call[0]).startsWith('/auth/'))).toBe(true);
  });
  /**
   * Signed in, and still not allowed: a token that grants some role other than
   * the one this stand runs as. Every query would come back "your requested
   * role is not in allowed roles", so the panel says it once instead — and
   * offers the only thing that helps, which is signing out.
   */
  it('says so when the account holds none of the roles this stand runs as', async () => {
    vi.stubGlobal('fetch', engineStub(200, true, ['reader']));

    render(<App />);

    await waitFor(() => {
      expect(screen.getByTestId('wrong-role')).toBeTruthy();
    });
    expect(screen.getByTestId('wrong-role').textContent).toMatch(/support/);
    expect(screen.getByTestId('wrong-role').textContent).toMatch(/reader/);
    expect(screen.getByTestId('wrong-role-sign-out')).toBeTruthy();
    // In the one frame every screen outside the shell shares: the mark, the
    // column's width, and a full-width way out.
    expect(screen.getByTestId('wrong-role').className).toContain('max-w-sm');
    expect(screen.getByRole('link', { name: 'Donat' }).getAttribute('href')).toBe('/');
    expect(screen.getByTestId('wrong-role-sign-out').className).toContain('w-full');
    // Nothing was asked of the data plane: the answer was already known.
    const calls = (globalThis.fetch as ReturnType<typeof engineStub>).mock.calls;
    expect(calls.every((call) => String(call[0]).startsWith('/auth/'))).toBe(true);
  });

  it('does not refuse anyone on the strength of a field an older engine never sent', async () => {
    // No `roles` at all — which is not the same as an empty list, and must not
    // be read as "this account holds none".
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (input, init) => {
        if (String(input).includes('/auth/session')) {
          return new Response(JSON.stringify({ authenticated: true, role: 'support' }), {
            status: 200,
            headers: { 'content-type': 'application/json' },
          });
        }
        if (String(init?.body ?? '').includes('PanelReadableRoots')) return schemaOf(['customer', 'account']);
        return new Response(JSON.stringify({ data: { items: [], total: { aggregate: { count: 0 } } } }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        });
      }),
    );

    render(<App />);

    await waitFor(() => {
      expect(screen.getAllByText(/Users/i).length).toBeGreaterThan(0);
    });
    expect(screen.queryByTestId('wrong-role')).toBeNull();
  });

  /**
   * The platform view: a stand that declares no people of its own shows the
   * engine's. Deliberately the *unconfigured* path — no `VITE_DONAT_STANDS` at
   * all — because that is how a fresh deployment runs, and a stand with no id
   * of its own derives one from its role and endpoint (`support@/v1/graphql`)
   * that then has to survive being turned into a registry key.
   */
  describe('with no stand configured', () => {
    const ADA = {
      // The document asks for the key under both names (`id: user_id`), and
      // the engine answers an alias like any other field.
      id: 'u-ada',
      user_id: 'u-ada',
      user_email: 'ada@example.test',
      user_alias: 'Ada Lovelace',
      user_role: 'support',
      tenant_id: null,
      blocked: false,
      created_at: '2026-11-28T10:00:00Z',
    };

    const INVITATION = {
      id: '3f0c9a52-0d0e-4a57-9d6e-6f3b1f2a7c11',
      user_id: 'u-ada',
      expires_at: '2026-12-05T10:00:00Z',
      accepted_at: null,
      created_at: '2026-11-28T10:00:00Z',
    };

    /**
     * In memory rather than through the browser's address bar: an earlier case
     * replaces `window.location` to watch a navigation, and a route chosen
     * here should not depend on what that left behind.
     */
    const PEOPLE_ROOTS = ['donat_auth_user', 'donat_auth_user_by_pk', 'donat_auth_invitation', 'donat_auth_invitation_by_pk', 'donat_auth_event'];

    function Where(): React.ReactElement {
      const at = useLocation();
      return <output data-testid="where">{at.pathname}</output>;
    }

    function mount(
      path = '/users',
      {
        user = ADA as Record<string, unknown>,
        users,
        roots = PEOPLE_ROOTS,
        tools = [],
      }: {
        user?: Record<string, unknown>;
        users?: Record<string, unknown>[];
        /** The query roots the role's schema has. */
        roots?: string[];
        /** The MCP tools the role is published. */
        tools?: string[];
      } = {},
    ) {
      // `tools/list` is kept per stand for the page's life; each case is a new page.
      forgetAgentTools();
      const fetchStub = vi.fn<typeof fetch>(async (input, init) => {
        if (String(input).includes('/auth/session')) {
          return new Response(
            JSON.stringify({
              authenticated: true,
              role: 'support',
              roles: ['support'],
              user: { id: 'u-olive', email: 'olive@example.test', name: 'Olive Operator', password: true },
            }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          );
        }
        if (String(input).includes('/auth/providers')) {
          return new Response(
            JSON.stringify({ password: true, signup: false, password_min_length: 12, sso: [] }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          );
        }
        if (String(input) === '/mcp') {
          const rpc = JSON.parse(String(init?.body)) as { id: unknown; method: string; params?: { name?: string } };
          const result =
            rpc.method === 'tools/list'
              ? { tools: tools.map((name) => ({ name })) }
              : { content: [{ type: 'text', text: '{}' }], structuredContent: { calls: [], totals: [], next: null }, isError: false };
          return new Response(JSON.stringify({ jsonrpc: '2.0', id: rpc.id, result }), {
            status: 200,
            headers: { 'content-type': 'application/json' },
          });
        }
        const { query } = JSON.parse((init?.body as string) ?? '{}') as { query: string };
        if (query.includes('PanelReadableRoots')) return schemaOf(roots);
        if (query.includes('query KnownRoles')) {
          return new Response(
            JSON.stringify({ data: { people: [{ user_role: 'support' }, { user_role: 'support' }, { user_role: 'auditor' }] } }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          );
        }
        if (query.includes('query SameAddress')) {
          const { variables } = JSON.parse((init?.body as string) ?? '{}') as { variables: { email: string } };
          const taken = variables.email.toLowerCase() === 'ada@example.test';
          return new Response(JSON.stringify({ data: { people: taken ? [{ user_id: 'u-ada' }] : [] } }), {
            status: 200,
            headers: { 'content-type': 'application/json' },
          });
        }
        if (query.includes('mutation Invite(')) {
          return new Response(
            JSON.stringify({
              data: { invitation: { id: 'inv-grace', expires_at: '2026-12-07T12:00:00Z', user_id: 'u-grace' } },
            }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          );
        }
        const data = query.includes('donat_auth_invitation_by_pk(')
          ? { item: INVITATION }
          : query.includes('donat_auth_invitation(')
            ? { items: [INVITATION] }
            : query.includes('donat_auth_user_by_pk(') || query.includes('insert_donat_auth_user_one(')
              ? { item: user }
              : { items: query.includes('donat_auth_user(') ? (users ?? [user]) : [] };
        return new Response(JSON.stringify({ data }), {
          status: 200,
          headers: { 'content-type': 'application/json' },
        });
      });
      vi.stubGlobal('fetch', fetchStub);
      const platform = standsFromEnv(undefined, { graphqlUrl: '/v1/graphql', role: 'support' });
      render(
        <MemoryRouter initialEntries={[path]}>
          <Providers stands={platform}>
            <AppRoutes />
            <Where />
          </Providers>
        </MemoryRouter>,
      );
      return fetchStub;
    }

    const documents = (fetchStub: ReturnType<typeof mount>) =>
      fetchStub.mock.calls
        .filter((call) => String(call[0]) === '/v1/graphql')
        .map((call) => String(call[1]?.body ?? ''));
    const peopleAsked = (fetchStub: ReturnType<typeof mount>) =>
      documents(fetchStub).filter((body) => body.includes('donat_auth_user'));

    /**
     * Regression: a manager, who may read no people, was sent to the Users
     * list, which the engine refused (and journalled) every time.
     */
    it('lands a role that reads no table on the first agent screen it is offered, asking nothing of the people', async () => {
      const fetchStub = mount('/', { roots: ['pet', 'pet_by_pk'], tools: ['list_calls'] });
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/agent/calls'), { timeout: 5000 });
      await screen.findByRole('heading', { level: 1, name: 'Calls' });
      // No Data group and no Access group (#116's people): nothing in them would open.
      expect(screen.queryByTestId('nav-data')).toBeNull();
      expect(screen.queryByTestId('nav-access')).toBeNull();
      expect(screen.queryByTestId('data-nav-loading')).toBeNull();
      expect(screen.queryByRole('link', { name: 'Users' })).toBeNull();
      expect(peopleAsked(fetchStub)).toEqual([]);
    });

    it('lands a role that reads no table on the agent overview, when it has a tool behind one of its cards', async () => {
      mount('/', { roots: ['pet', 'pet_by_pk'], tools: ['list_calls', 'call_totals', 'list_pending_calls', 'approve_call'] });
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/agent'), { timeout: 5000 });
      await screen.findByRole('heading', { level: 1, name: 'Overview' });
      // The first entry of the Agent group, and the one marked current.
      const nav = await screen.findByTestId('agent-nav');
      const links = [...nav.querySelectorAll('a')];
      expect(links[0]?.textContent).toBe('Overview');
      expect(links.filter((link) => link.getAttribute('aria-current') === 'page').map((link) => link.textContent)).toEqual(['Overview']);
    });

    it('still lands a role that reads people on Users when it also has the overview’s tools', async () => {
      mount('/', { tools: ['call_totals', 'list_calls'] });
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/users'), { timeout: 5000 });
    });

    it('lands a role offered nothing at all on its own account', async () => {
      mount('/', { roots: [], tools: [] });
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/account'), { timeout: 5000 });
    });

    it('still lands a role that reads people on Users, with them in the sidebar under Access', async () => {
      mount('/');
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/users'), { timeout: 5000 });
      const nav = await screen.findByTestId('nav-access');
      expect(nav.textContent).toContain('Access');
      // The engine's people are the stand's only tables: no empty Data group.
      expect(screen.queryByTestId('nav-data')).toBeNull();
      expect([...nav.querySelectorAll('a')].map((link) => link.textContent)).toEqual(['Users', 'Invitations', 'Sign-in journal']);
    });

    it('lists no access keys in the sidebar, where a person’s keys are read on their page (`nav: false`)', async () => {
      mount('/', { roots: [...PEOPLE_ROOTS, 'donat_auth_key', 'donat_auth_key_by_pk'] });
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/users'), { timeout: 5000 });
      const nav = await screen.findByTestId('nav-access');
      expect([...nav.querySelectorAll('a')].map((link) => link.textContent)).toEqual(['Users', 'Invitations', 'Sign-in journal']);
    });

    it('never lands on a resource the sidebar does not list, even the only one the role reads', async () => {
      mount('/', { roots: ['donat_auth_key', 'donat_auth_key_by_pk'], tools: [] });
      await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/account'), { timeout: 5000 });
      expect(screen.queryByTestId('nav-access')).toBeNull();
    });

    it('lists in the sidebar only the tables the role may read', async () => {
      mount('/invitations', { roots: ['donat_auth_invitation', 'donat_auth_invitation_by_pk'] });
      const nav = await screen.findByTestId('nav-access', undefined, { timeout: 5000 });
      expect([...nav.querySelectorAll('a')].map((link) => link.textContent)).toEqual(['Invitations']);
      // One entry alone gets no heading over it: there is nothing to sort.
      expect(nav.textContent).toBe('Invitations');
    });

    it('says a role cannot read a table it is sent to directly, and asks the engine nothing about it', async () => {
      const fetchStub = mount('/users', { roots: ['pet', 'pet_by_pk'], tools: ['list_calls'] });
      const state = await screen.findByTestId('resource-unreadable-state', undefined, { timeout: 5000 });
      expect(state.textContent).toContain('Your role cannot read Users');
      expect(screen.getByRole('link', { name: 'Go to the start' }).getAttribute('href')).toBe('/');
      expect(screen.getByTestId('where').textContent).toBe('/users');
      // A record's address too: nothing mounts that would read it.
      expect(peopleAsked(fetchStub)).toEqual([]);
    });

    it('asks nothing of a record a role cannot read, at its own address', async () => {
      const fetchStub = mount('/users/u-ada/edit', { roots: ['pet'] });
      expect((await screen.findByTestId('resource-unreadable-state', undefined, { timeout: 5000 })).textContent).toContain(
        'Your role cannot read Users',
      );
      expect(peopleAsked(fetchStub)).toEqual([]);
    });

    it('lists the engine’s own users, keyed by the id a session carries', async () => {
      const fetchStub = mount();

      await waitFor(() => expect(screen.getAllByText('ada@example.test').length).toBeGreaterThan(0), {
        timeout: 5000,
      });
      for (const label of ['Users', 'Invitations']) {
        expect(
          screen.getAllByText(new RegExp(`^${label}$`, 'i')).length,
          `${label} is not in the sidebar`,
        ).toBeGreaterThan(0);
      }

      const documents = fetchStub.mock.calls
        .filter((call) => String(call[0]) === '/v1/graphql')
        .map((call) => (JSON.parse(call[1]?.body as string) as { query: string }).query);
      const list = documents.find((document) => document.includes('List_donat_auth_user'));
      expect(list).toContain(
        'id: user_id user_id user_email user_alias user_role tenant_id blocked created_at',
      );
      // Whatever a deployment's permission allows, the panel never asks.
      expect(documents.every((document) => !document.includes('password_hash'))).toBe(true);

      // Whether somebody is blocked is said here, as their status, though it
      // is not a field of the form that makes a new person — and the list is
      // filtered by it through the Status facet, not a second "Blocked" one.
      expect(screen.getAllByText('Active').length).toBeGreaterThan(0);
      expect(screen.getByRole('button', { name: /^status$/i })).toBeDefined();
      expect(screen.queryByRole('button', { name: /^blocked$/i })).toBeNull();

      // The row leads to the record by `user_id`: the table has no `id`.
      expect(document.querySelector('a[href="/users/u-ada"]')).not.toBeNull();
    });

    /**
     * The table holds an address once only among people with a password, so
     * the engine would make a second Ada. The dialog asks first, and sends
     * nothing.
     */
    it('does not invite an address somebody here already has', async () => {
      const fetchStub = mount('/users/create');

      await waitFor(() => expect(screen.getByTestId('invite-dialog')).toBeDefined(), { timeout: 5000 });
      // The address says the dialog's own word, not the generic "New".
      expect(screen.getByTestId('header-breadcrumbs').textContent).toContain('Invite');
      fireEvent.change(screen.getByTestId('invite-email'), { target: { value: 'ADA@example.test' } });
      fireEvent.click(screen.getByTestId('invite-role'));
      fireEvent.click((await screen.findAllByRole('option'))[0]);
      fireEvent.click(screen.getByTestId('invite-submit'));

      expect(await screen.findByTestId('invite-existing')).toBeDefined();
      const sent = fetchStub.mock.calls.map((call) => String(call[1]?.body ?? ''));
      expect(sent.some((body) => body.includes('mutation Invite('))).toBe(false);
    });

    it('shows who is still invited and when everybody else last signed in', async () => {
      const later = new Date(Date.now() + 86_400_000).toISOString();
      mount('/users', {
        users: [
          { ...ADA, events: [{ at: '2026-11-29T09:30:00Z' }], invitations: [] },
          {
            ...ADA,
            id: 'u-grace',
            user_id: 'u-grace',
            user_email: 'grace@example.test',
            user_alias: null,
            events: [],
            invitations: [{ id: 'inv-grace', purpose: 'invitation', expires_at: later }],
          },
        ],
      });

      // An address is drawn unbroken (`Unbroken`, in pieces), and the table
      // and its phone list both carry each row: read the badge, not the text.
      await waitFor(() => expect(screen.getAllByText('Invited').length).toBeGreaterThan(0), { timeout: 4000 });
      expect(screen.getAllByText('Last sign-in').length).toBeGreaterThan(0);
      // The last sign-in is a moment, drawn through `When` like every other.
      expect(document.querySelector('time[datetime="2026-11-29T09:30:00.000Z"]')).not.toBeNull();
      // A column worked out from related rows is not offered for sorting: the
      // engine has no column to order the people by it.
      expect(screen.queryByRole('button', { name: /last sign-in/i })).toBeNull();
      expect(screen.getByRole('link', { name: /^invite$/i })).toBeDefined();
    });

    it('blocks a person from their page, after saying what it does', async () => {
      const fetchStub = mount('/users/u-ada');

      // The link is the header's button; blocking waits behind its "…".
      await screen.findByRole('button', { name: /^new sign-in link$/i }, { timeout: 5000 });
      expect(screen.queryByRole('button', { name: /^block$/i })).toBeNull();
      fireEvent.click(screen.getByTestId('record-more'));
      fireEvent.click(await screen.findByRole('menuitem', { name: /^block$/i }));
      expect(await screen.findByText(/every session they hold is refused/)).toBeDefined();
      // Asked through ConfirmDialog, dialog-1's destructive panel: its action says what it does.
      const dialog = screen.getByTestId('block-dialog');
      fireEvent.click(within(dialog).getByRole('button', { name: /^block$/i }));

      await waitFor(() => expect(written(fetchStub, 'mutation SetBlocked(')).toEqual({ user: 'u-ada', blocked: true }));
    });

    /** What the engine was asked to write: the variables of the one mutation sent. */
    function written(fetchStub: ReturnType<typeof mount>, root: string): Record<string, unknown> {
      const sent = fetchStub.mock.calls
        .filter((call) => String(call[0]) === '/v1/graphql')
        .map(
          (call) =>
            JSON.parse(call[1]?.body as string) as {
              query: string;
              variables: Record<string, unknown>;
            },
        )
        .filter((body) => body.query.includes(root));
      expect(sent, `one ${root}`).toHaveLength(1);
      return sent[0].variables;
    }

    /**
     * Inviting somebody is one step: the person and their invitation are one
     * insert, and the link is shown at once. The engine types an insert from
     * the columns the role may insert, so only what was typed is sent — no
     * blank name, no `blocked: false`, no key.
     */
    it('invites a person in one step and shows the link to send', async () => {
      const fetchStub = mount('/users/create');

      await waitFor(() => expect(screen.getByTestId('invite-dialog')).toBeDefined(), { timeout: 5000 });
      expect(screen.queryByLabelText(/^blocked/i)).toBeNull();
      expect(screen.queryByLabelText(/^user id/i)).toBeNull();

      fireEvent.change(screen.getByTestId('invite-email'), { target: { value: 'grace@example.test' } });
      // No role yet: refused before anything is sent.
      fireEvent.click(screen.getByTestId('invite-submit'));
      await waitFor(() => expect(screen.getByText('Choose the role they will act as.')).toBeDefined());

      // The roles offered are the ones people here have, most common first.
      fireEvent.click(screen.getByTestId('invite-role'));
      const options = await screen.findAllByRole('option');
      expect(options.map((option) => option.textContent)).toEqual(['support', 'auditor', 'Another role…']);
      fireEvent.click(options[0]);
      await waitFor(() => expect(screen.getByText(/2 people have this role/)).toBeDefined());
      fireEvent.click(screen.getByTestId('invite-submit'));

      await waitFor(() =>
        expect(written(fetchStub, 'mutation Invite(')).toEqual({
          person: { user_id: expect.stringMatching(/^[0-9a-f-]{36}$/), user_email: 'grace@example.test', user_role: 'support' },
          user: expect.stringMatching(/^[0-9a-f-]{36}$/),
        }),
      );
      const sent = written(fetchStub, 'mutation Invite(') as { person: { user_id: string }; user: string };
      // The invitation is for the person made in the same document.
      expect(sent.user).toBe(sent.person.user_id);
      const link = await screen.findByTestId('sign-in-link');
      expect((link as HTMLInputElement).value).toMatch(/\/invitation\/inv-grace$/);
      expect(screen.getByText(/Works until/)).toBeDefined();
    });

    /**
     * An edit sends only what the role may change. The address is not among
     * those — it is what a password login finds the row by — so changing a
     * role must not send it back, even unchanged.
     */
    it('changes a role without sending the address or the key back', async () => {
      const fetchStub = mount('/users/u-ada/edit');

      await waitFor(() => expect(screen.getByLabelText(/^role/i)).toBeDefined(), { timeout: 5000 });
      fireEvent.change(screen.getByLabelText(/^role/i), { target: { value: 'auditor' } });
      fireEvent.click(screen.getByRole('button', { name: /^save$/i }));

      await waitFor(() => {
        const { id, set } = written(fetchStub, 'update_donat_auth_user_by_pk(') as {
          id: string;
          set: Record<string, unknown>;
        };
        expect(id).toBe('u-ada');
        // What was not touched goes back as it came — a missing tenant as
        // null, never as an empty string that would then be somebody's tenant.
        expect(set).toEqual({
          user_alias: 'Ada Lovelace',
          user_role: 'auditor',
          tenant_id: null,
          blocked: false,
        });
      });
    });

    /** The page a list query asked for, from the offset it sent. */
    function offsetsAsked(fetchStub: ReturnType<typeof mount>): number[] {
      return fetchStub.mock.calls
        .filter((call) => String(call[0]) === '/v1/graphql')
        .map((call) => JSON.parse(call[1]?.body as string) as { query: string; variables?: Record<string, unknown> })
        .filter((body) => body.query.includes('donat_auth_user('))
        .map((body) => {
          const entry = Object.entries(body.variables ?? {}).find(([key]) => /offset/i.test(key));
          return entry ? Number(entry[1]) : 0;
        });
    }

    it('starts a new search on the first page, not on the page the list was showing', async () => {
      const fetchStub = mount('/users?users.page=3&users.size=10');

      await waitFor(() => expect(offsetsAsked(fetchStub)).toContain(20), { timeout: 5000 });
      fireEvent.change(screen.getByRole('searchbox'), { target: { value: 'ada' } });

      await waitFor(
        () => {
          const searched = fetchStub.mock.calls
            .filter((call) => String(call[0]) === '/v1/graphql')
            .map((call) => call[1]?.body as string)
            .filter((body) => body.includes('donat_auth_user(') && body.includes('ada'));
          expect(searched.length).toBeGreaterThan(0);
          expect(offsetsAsked(fetchStub).at(-1)).toBe(0);
        },
        { timeout: 5000 },
      );
    });

    it('says a page past the end is past the end, and leads back to the first', async () => {
      mount('/users?users.page=2&users.size=10', { users: [] });

      await waitFor(
        () => {
          expect(screen.getByText('No more rows')).toBeDefined();
          expect(screen.getByRole('button', { name: /back to the first page/i })).toBeDefined();
        },
        { timeout: 5000 },
      );
      // Not "No users yet": there are users, just not on this page.
      expect(screen.queryByText(/no users yet/i)).toBeNull();
    });

    /**
     * A field the record was not read with — a write-only secret a stand
     * declares, say — is not the form's to send: `null` would wipe it.
     */
    it('does not send back a field the record was not read with', async () => {
      const { tenant_id: _unread, ...withoutTenant } = ADA;
      const fetchStub = mount('/users/u-ada/edit', { user: withoutTenant });

      await waitFor(() => expect(screen.getByLabelText(/^role/i)).toBeDefined(), { timeout: 5000 });
      fireEvent.change(screen.getByLabelText(/^role/i), { target: { value: 'auditor' } });
      fireEvent.click(screen.getByRole('button', { name: /^save$/i }));

      await waitFor(() => {
        const { set } = written(fetchStub, 'update_donat_auth_user_by_pk(') as { set: Record<string, unknown> };
        expect(set).toEqual({ user_alias: 'Ada Lovelace', user_role: 'auditor', blocked: false });
      });
    });

    /**
     * Made from a person's page, an invitation is for that person: the
     * relation is filled in, shown, and sent — nobody picks it again.
     */
    it('invites a person from their own page, already filled in', async () => {
      const fetchStub = mount('/users/u-ada');

      await waitFor(() => expect(screen.getByRole('button', { name: /new invitation/i })).toBeDefined(), {
        timeout: 5000,
      });
      fireEvent.click(screen.getByRole('button', { name: /new invitation/i }));
      await waitFor(() => expect(screen.getByRole('button', { name: /^create$/i })).toBeDefined());
      // Not offered: the person is decided by the page this was opened from.
      expect(screen.queryByRole('combobox')).toBeNull();
      fireEvent.click(screen.getByRole('button', { name: /^create$/i }));

      await waitFor(() =>
        expect(written(fetchStub, 'insert_donat_auth_invitation_one(')).toEqual({
          object: { user_id: 'u-ada' },
        }),
      );
    });

    it('says who an invitation is for, and copies the link to send them', async () => {
      const writeText = vi.fn(async () => undefined);
      Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
      mount(`/invitations/${INVITATION.id}`);

      // The person, not the bare `user_id` the row carries.
      await waitFor(() => expect(screen.getAllByText('ada@example.test').length).toBeGreaterThan(0), {
        timeout: 5000,
      });

      fireEvent.click(screen.getByRole('button', { name: /copy the link/i }));

      // This panel's own route, on the origin it is being used from.
      await waitFor(() =>
        expect(writeText).toHaveBeenCalledWith(
          `${window.location.origin}/invitation/${INVITATION.id}`,
        ),
      );
    });

    it('names whoever is signed in where they would look for themselves', async () => {
      mount();

      await waitFor(() => expect(screen.getByText('Olive Operator')).toBeDefined(), {
        timeout: 5000,
      });
      expect(screen.getByText('olive@example.test')).toBeDefined();
    });

    it('opens the account inside the shell, for the person the session names', async () => {
      mount('/account');

      await waitFor(() => expect(screen.getByTestId('account')).toBeDefined(), { timeout: 5000 });
      await waitFor(() =>
        expect(screen.getByTestId('account-email').textContent).toBe('olive@example.test'),
      );
      // The shell is around it: the sidebar is there, and so is the role.
      expect(screen.getByText('role: support')).toBeDefined();
      expect(screen.getByTestId('account-change-password')).toBeDefined();
    });
  });
});
