import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { deserializeResourceState } from '@refinest/react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { AuthProvider } from '@/auth/auth-context';
import { StandProvider } from '@/stands/stand-context';
import type { Stand } from '@/stands/types';
import { forgetAgentTools } from './agent';
import { GROUPS_EXTENSION, ProvisioningScreen, groupCountsQuery, operationWords, scimOperations, usersWithRole } from './provisioning';

/**
 * The Provisioning screen reads the engine's public
 * `/scim/v2/ServiceProviderConfig`: on, it shows where a provider sends
 * people, what it may do and the groups `scim.yaml` declares; off (404), it
 * says so and how to set it up. How many people each group has is read
 * through GraphQL under the viewing role, and — for a role the journal is
 * published to — how the provider's calls went, through `/mcp`.
 */

interface Call {
  url: string;
  body?: {
    query: string;
    variables: Record<string, string>;
    method?: string;
    params?: { name: string; arguments?: Record<string, unknown> };
  };
}

/** What `/mcp` answers: the tools the role is given, and each tool's structured answer. */
interface Mcp {
  tools: string[];
  calls?: Record<string, (args: Record<string, unknown>) => unknown>;
}

const rpc = (id: unknown, result: unknown) =>
  new Response(JSON.stringify({ jsonrpc: '2.0', id, result }), { status: 200, headers: { 'content-type': 'application/json' } });

function stubEngine(
  respond: () => Response | Promise<Response>,
  graphql: (call: Call) => Response = () => new Response('{"data":{}}', { status: 200 }),
  mcp: Mcp = { tools: [] },
) {
  const calls: Call[] = [];
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const call: Call = { url, body: init?.body ? JSON.parse(String(init.body)) : undefined };
    calls.push(call);
    if (url === '/v1/graphql') return graphql(call);
    if (url === '/mcp') {
      const { body } = call as unknown as { body: { id: unknown; method: string; params?: { name: string; arguments?: Record<string, unknown> } } };
      if (body.method === 'tools/list') return rpc(body.id, { tools: mcp.tools.map((name) => ({ name })) });
      const answer = mcp.calls?.[body.params!.name]?.(body.params!.arguments ?? {});
      return rpc(body.id, { content: [], structuredContent: answer, isError: answer === undefined });
    }
    expect(url).toBe('/scim/v2/ServiceProviderConfig');
    return respond();
  });
  vi.stubGlobal('fetch', fetch);
  return calls;
}

const STAND: Stand = { id: 'test', label: 'test', graphqlUrl: '/v1/graphql', role: '', resources: [] };

function show() {
  forgetAgentTools();
  render(
    <AuthProvider>
      <StandProvider stands={[STAND]}>
        <TooltipProvider>
          <MemoryRouter>
            <ProvisioningScreen />
          </MemoryRouter>
        </TooltipProvider>
      </StandProvider>
    </AuthProvider>,
  );
}

const toolCalls = (calls: Call[], name: string) => calls.filter((call) => call.url === '/mcp' && call.body?.params?.name === name);

const CONFIG = {
  patch: { supported: true },
  bulk: { supported: false },
  filter: { supported: true, maxResults: 200 },
  changePassword: { supported: false },
  sort: { supported: false },
};

const WITH_GROUPS = {
  ...CONFIG,
  [GROUPS_EXTENSION]: {
    groups: {
      supported: true,
      create: false,
      delete: false,
      declared: [
        { id: 'engineer', displayName: 'Engineering', role: 'engineer' },
        { id: 'designer', displayName: 'Design', role: 'designer' },
      ],
    },
  },
};

/** What `ceiling` returns to a role with no select limit: one past the count limit. */
const UNLIMITED = Array.from({ length: 1001 }, (_, index) => ({ user_id: `u${index}` }));

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('ProvisioningScreen', () => {
  it('shows the endpoint and what the provider may do when SCIM is served', async () => {
    stubEngine(() => new Response(JSON.stringify(CONFIG), { status: 200 }));
    show();
    const endpoint = await screen.findByTestId('provisioning-endpoint');
    expect(within(endpoint).getByText('On')).toBeTruthy();
    expect(screen.getByTestId('provisioning-url').textContent).toBe(`${window.location.origin}/scim/v2`);
    // settings-11's endpoint card: a ruled head, the URL on one line to copy, then its facts.
    expect(within(endpoint).getByRole('heading', { level: 2, name: 'SCIM endpoint' }).closest('[data-slot="card-header"]')?.className).toContain('border-b');
    expect(within(endpoint).getByRole('button', { name: 'Copy tenant URL' })).toBeTruthy();
    const facts = endpoint.querySelector('dl')!;
    expect(within(facts).getByText('Finds people').nextElementSibling?.textContent).toBe('By address or id, up to 200 a page');
    const served = screen.getByTestId('provisioning-served');
    const row = (name: string) => within(served).getByText(name).closest('tr')!;
    expect(within(row('Rename and change address')).getByText('Yes')).toBeTruthy();
    expect(within(row('Set passwords')).getByText('No')).toBeTruthy();
    expect(within(row('Groups')).getByText('No')).toBeTruthy();
    expect(within(row('Bulk')).getByText('No')).toBeTruthy();
    expect(row('Find by address').textContent).toContain('up to 200 a page');
    // An engine that declares no groups says so, and how to declare them.
    expect(screen.getByTestId('provisioning-no-groups').textContent).toContain('groups:');
  });

  it('shows each declared group, the role it gives and how many people have it', async () => {
    const calls = stubEngine(
      () => new Response(JSON.stringify(WITH_GROUPS), { status: 200 }),
      () =>
        new Response(
          JSON.stringify({ data: { ceiling: UNLIMITED, g0: [{ user_id: 'a' }, { user_id: 'b' }], g1: [] } }),
          { status: 200 },
        ),
    );
    show();
    const table = await screen.findByTestId('provisioning-groups-table');
    const row = (name: string) => within(table).getByText(name).closest('tr')!;
    expect(within(row('Engineering')).getByText('engineer')).toBeTruthy();
    expect(await within(row('Engineering')).findByText('2')).toBeTruthy();
    expect(within(row('Design')).getByText('0')).toBeTruthy();
    const served = screen.getByTestId('provisioning-served');
    expect(within(within(served).getByText('Groups').closest('tr')!).getByText('Yes')).toBeTruthy();
    // One query, the roles as variables, under the viewing role's session.
    const graphql = calls.filter((call) => call.url === '/v1/graphql');
    expect(graphql).toHaveLength(1);
    expect(graphql[0]?.body?.variables).toEqual({ r0: 'engineer', r1: 'designer' });
  });

  it('says "at least" where the role is shown fewer rows than the group may have', async () => {
    // The role's select permission carries `limit: 3`: three rows is all it
    // is ever handed, so a group of three may have more.
    const three = [{ user_id: 'a' }, { user_id: 'b' }, { user_id: 'c' }];
    stubEngine(
      () => new Response(JSON.stringify(WITH_GROUPS), { status: 200 }),
      () => new Response(JSON.stringify({ data: { ceiling: three, g0: three, g1: [{ user_id: 'd' }] } }), { status: 200 }),
    );
    show();
    const table = await screen.findByTestId('provisioning-groups-table');
    const row = (name: string) => within(table).getByText(name).closest('tr')!;
    expect(await within(row('Engineering')).findByText('at least 3')).toBeTruthy();
    expect(within(row('Design')).getByText('1')).toBeTruthy();
  });

  for (const [message, said] of [
    ["field 'donat_auth_user' not found in type: 'query_root'", /cannot read the users table/],
    ["field 'user_role' not found in type: 'donat_auth_user_bool_exp'", /cannot read people’s roles \(user_role\)/],
    ['connection reset', /could not be read/],
  ] as const) {
    it(`shows no count, and says why, when the engine answers "${message}"`, async () => {
      stubEngine(
        () => new Response(JSON.stringify(WITH_GROUPS), { status: 200 }),
        () =>
          new Response(JSON.stringify({ errors: [{ message, extensions: { code: 'validation-failed' } }] }), {
            status: 200,
          }),
      );
      show();
      const groups = await screen.findByTestId('provisioning-groups');
      expect(await within(groups).findByText(said)).toBeTruthy();
      expect(within(groups).getAllByText('—')).toHaveLength(2);
    });
  }

  it('says provisioning is off, and how to set it up, when the engine serves no SCIM', async () => {
    stubEngine(() => new Response('{}', { status: 404 }));
    show();
    const endpoint = await screen.findByTestId('provisioning-endpoint');
    expect(within(endpoint).getByText('Off')).toBeTruthy();
    expect(screen.getByTestId('provisioning-off').textContent).toContain('scim.yaml');
    expect(screen.queryByTestId('provisioning-served')).toBeNull();
    expect(screen.queryByTestId('provisioning-groups')).toBeNull();
    expect(screen.getAllByText('scim.yaml').length).toBeGreaterThan(0);
  });

  it('says what went wrong when the engine cannot be read', async () => {
    stubEngine(() => new Response('', { status: 502 }));
    show();
    expect((await screen.findByRole('alert')).textContent).toContain('502');
  });

  it('off, puts the setup first, open, as three numbered steps ending with the URL to give', async () => {
    stubEngine(() => new Response('{}', { status: 404 }));
    show();
    const setup = await screen.findByTestId('provisioning-setup');
    // Straight under the slim Off card: nothing else is there to read yet.
    expect(screen.getByTestId('provisioning-endpoint').nextElementSibling).toBe(setup);
    expect(within(setup).getByRole('heading', { level: 2 }).textContent).toBe('Set it up');
    expect(within(setup).queryByTestId('provisioning-steps-toggle')).toBeNull();
    const steps = within(setup).getAllByTestId('setup-step');
    expect(steps.map((step) => within(step).getByRole('heading', { level: 3 }).textContent)).toEqual([
      'Step 1: Declare it',
      'Step 2: Issue the provider’s key',
      'Step 3: Give your provider the URL and the key',
    ]);
    expect((within(steps[2]!).getByTestId('provisioning-steps-url') as HTMLInputElement).value).toBe(
      `${window.location.origin}/scim/v2`,
    );
    expect(within(steps[2]!).getByRole('button', { name: 'Copy the tenant URL' })).toBeTruthy();
  });

  it('on, keeps how it was set up last and closed until asked', async () => {
    stubEngine(() => new Response(JSON.stringify(CONFIG), { status: 200 }));
    show();
    const setup = await screen.findByTestId('provisioning-setup');
    expect(setup.parentElement?.lastElementChild).toBe(setup);
    expect(within(setup).getByRole('heading', { level: 2 }).textContent).toBe('How it was set up');
    expect(within(setup).queryByTestId('provisioning-steps')).toBeNull();
    const toggle = within(setup).getByTestId('provisioning-steps-toggle');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(toggle);
    expect(toggle.getAttribute('aria-expanded')).toBe('true');
    expect(toggle.getAttribute('aria-controls')).toBe('provisioning-steps');
    expect(within(setup).getAllByTestId('setup-step')).toHaveLength(3);
    fireEvent.click(toggle);
    expect(within(setup).queryByTestId('provisioning-steps')).toBeNull();
  });

  it('says on every card that it is declared in scim.yaml, never in a note', async () => {
    stubEngine(() => new Response(JSON.stringify(WITH_GROUPS), { status: 200 }));
    show();
    await screen.findByTestId('provisioning-groups-table');
    for (const card of ['provisioning-endpoint', 'provisioning-served', 'provisioning-groups', 'provisioning-setup']) {
      const root = screen.getByTestId(card).closest('[data-slot="card"]')!;
      expect(within(root as HTMLElement).getByTestId('declared-in').textContent, card).toContain('Declared in scim.yaml');
    }
    expect(screen.queryAllByRole('note')).toHaveLength(0);
  });

  it('links each group’s count to Users showing only that role', async () => {
    stubEngine(
      () => new Response(JSON.stringify(WITH_GROUPS), { status: 200 }),
      () => new Response(JSON.stringify({ data: { ceiling: UNLIMITED, g0: [{ user_id: 'a' }, { user_id: 'b' }], g1: [] } }), { status: 200 }),
    );
    show();
    const links = await screen.findAllByTestId('provisioning-group-people');
    expect(links.map((link) => link.textContent)).toEqual(['2', '0']);
    const url = new URL(links[0]!.getAttribute('href')!, 'http://panel.test');
    expect(url.pathname).toBe('/users');
    const state = deserializeResourceState(url.searchParams, {
      resource: 'users',
      defaults: { filters: [], sort: [], page: 1, pageSize: 10, search: '', visibleColumns: null },
    });
    // The Users list's own Role facet form, so the facet shows the role picked.
    expect(state.filters).toEqual([{ field: 'user_role', op: 'in', value: ['engineer'] }]);
    expect(links[0]!.getAttribute('href')).toBe(usersWithRole('engineer'));
  });

  it('shows no link where the counts could not be read', async () => {
    stubEngine(
      () => new Response(JSON.stringify(WITH_GROUPS), { status: 200 }),
      () => new Response(JSON.stringify({ errors: [{ message: 'connection reset' }] }), { status: 200 }),
    );
    show();
    await within(await screen.findByTestId('provisioning-groups')).findByText(/could not be read/);
    expect(screen.queryByTestId('provisioning-group-people')).toBeNull();
  });

  it('says how the provider’s calls of the last 30 days went, to a role the journal is published to', async () => {
    const calls = stubEngine(() => new Response(JSON.stringify(CONFIG), { status: 200 }), undefined, {
      tools: ['call_totals', 'list_calls', 'describe_journal'],
      calls: {
        describe_journal: () => ({ your_rows: 'shared' }),
        call_totals: () => ({
          totals: [
            { tool: 'scim GET /Users', calls: 40, ok: 40, refused: 0, error: 0, average_ms: 20 },
            { tool: 'scim POST /Users', calls: 6, ok: 5, refused: 1, error: 0, average_ms: 30 },
            { tool: 'scim PATCH /Users/{id}', calls: 3, ok: 2, refused: 0, error: 1, average_ms: 30 },
            { tool: 'scim PATCH /Groups/{id}', calls: 2, ok: 2, refused: 0, error: 0, average_ms: 30 },
            { tool: 'scim DELETE /Users/{id}', calls: 1, ok: 1, refused: 0, error: 0, average_ms: 30 },
            { tool: 'GET /api/rest/orders', calls: 99, ok: 99, refused: 0, error: 0, average_ms: 5 },
          ],
          next: null,
        }),
      },
    });
    show();
    const activity = await screen.findByTestId('provisioning-activity');
    // Between the endpoint and what is served.
    expect(screen.getByTestId('provisioning-endpoint').nextElementSibling?.contains(activity) || screen.getByTestId('provisioning-endpoint').nextElementSibling === activity).toBe(true);
    const tiles = within(activity).getByTestId('provisioning-activity-tiles');
    await waitFor(() => expect(within(tiles).getAllByText(/^\d+$/).map((tile) => tile.textContent)).toEqual(['5', '4', '1', '2']));
    const rows = within(within(activity).getByTestId('provisioning-activity-table')).getAllByRole('row').slice(1);
    // SCIM calls only, most called first, said in words with the path under them.
    expect(rows.map((row) => row.querySelector('td')!.textContent)).toEqual([
      'Find peopleGET /Users',
      'Create a personPOST /Users',
      'Change a personPATCH /Users/{id}',
      'Change who is in a groupPATCH /Groups/{id}',
      'Remove a personDELETE /Users/{id}',
    ]);
    expect(within(rows[1]!).getByRole('link', { name: 'Calls' }).getAttribute('href')).toBe('/agent/calls?tool=scim+POST+%2FUsers&surface=rest&range=30d');
    const asked = toolCalls(calls, 'call_totals');
    expect(asked).toHaveLength(1);
    expect(asked[0]!.body!.params!.arguments).toMatchObject({ by: ['tool'], surface: 'rest' });
    expect(Date.now() - Date.parse(String(asked[0]!.body!.params!.arguments!.from))).toBeGreaterThan(29.9 * 86_400_000);
  });

  it('says a reader of their own calls only may not see the provider’s', async () => {
    stubEngine(() => new Response(JSON.stringify(CONFIG), { status: 200 }), undefined, {
      tools: ['call_totals', 'describe_journal'],
      calls: { describe_journal: () => ({ your_rows: 'own' }), call_totals: () => ({ totals: [], next: null }) },
    });
    show();
    const activity = await screen.findByTestId('provisioning-activity');
    await waitFor(() => expect(activity.textContent).toContain('you are shown only your own calls'));
    expect(within(activity).getByTestId('provisioning-activity-none')).toBeTruthy();
  });

  it('draws no activity, and asks the journal nothing, for a role it is not published to', async () => {
    const calls = stubEngine(() => new Response(JSON.stringify(CONFIG), { status: 200 }));
    show();
    await screen.findByTestId('provisioning-served');
    await waitFor(() => expect(calls.some((call) => call.body?.method === 'tools/list')).toBe(true));
    expect(screen.queryByTestId('provisioning-activity')).toBeNull();
    expect(toolCalls(calls, 'call_totals')).toEqual([]);
  });
});

describe('scimOperations', () => {
  it('keeps the provider’s operations, most called first', () => {
    const total = (calls: number) => ({ calls, ok: calls, refused: 0, error: 0, average_ms: null });
    const totals = new Map([
      ['query donat_auth_user', total(50)],
      ['scim GET /Users', total(2)],
      ['scim POST /Users', total(7)],
    ]);
    expect(scimOperations(totals).map((row) => row.tool)).toEqual(['scim POST /Users', 'scim GET /Users']);
  });
});

describe('groupCountsQuery', () => {
  it('reads every group in one document, each role a variable and the count bounded', () => {
    const { query, variables } = groupCountsQuery([
      { id: 'engineer', displayName: 'Engineering', role: 'engineer' },
      { id: 'designer', displayName: 'Design', role: 'designer' },
    ]);
    expect(variables).toEqual({ r0: 'engineer', r1: 'designer' });
    expect(query).toBe(
      'query ProvisioningGroups($r0: String!, $r1: String!) { ' +
        'ceiling: donat_auth_user(limit: 1001) { user_id } ' +
        'g0: donat_auth_user(where: { user_role: { _eq: $r0 } }, limit: 1001) { user_id } ' +
        'g1: donat_auth_user(where: { user_role: { _eq: $r1 } }, limit: 1001) { user_id } }',
    );
  });
});

describe('a provider’s operation, in words', () => {
  it('says every operation the journal can name, groups included, and never the journal’s own name', () => {
    for (const resource of ['/Users', '/Groups']) {
      for (const method of ['GET', 'POST']) expect(operationWords(`scim ${method} ${resource}`)).not.toMatch(/^scim /);
      for (const method of ['GET', 'PATCH', 'PUT', 'DELETE']) expect(operationWords(`scim ${method} ${resource}/{id}`)).not.toMatch(/^scim /);
    }
    expect(operationWords('scim POST /Groups')).toBe('Create a group');
    expect(operationWords('scim DELETE /Groups/{id}')).toBe('Remove a group');
  });

  it('says one it has no words for generically, still in words', () => {
    expect(operationWords('scim POST /Bulk')).toBe('Create — a request to Bulk from your provider');
    expect(operationWords('scim OPTIONS /Users')).toBe('A request from your provider');
    expect(operationWords('scim')).toBe('A request from your provider');
  });
});
