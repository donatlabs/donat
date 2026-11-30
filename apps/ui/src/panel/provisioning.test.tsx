import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { AuthProvider } from '@/auth/auth-context';
import { GROUPS_EXTENSION, ProvisioningScreen, groupCountsQuery } from './provisioning';

/**
 * The Provisioning screen reads the engine's public
 * `/scim/v2/ServiceProviderConfig`: on, it shows where a provider sends
 * people, what it may do and the groups `scim.yaml` declares; off (404), it
 * says so and how to set it up. How many people each group has is read
 * through GraphQL under the viewing role.
 */

interface Call {
  url: string;
  body?: { query: string; variables: Record<string, string> };
}

function stubEngine(
  respond: () => Response | Promise<Response>,
  graphql: (call: Call) => Response = () => new Response('{"data":{}}', { status: 200 }),
) {
  const calls: Call[] = [];
  const fetch = vi.fn(async (url: string, init?: RequestInit) => {
    const call: Call = { url, body: init?.body ? JSON.parse(String(init.body)) : undefined };
    calls.push(call);
    if (url === '/v1/graphql') return graphql(call);
    expect(url).toBe('/scim/v2/ServiceProviderConfig');
    return respond();
  });
  vi.stubGlobal('fetch', fetch);
  return calls;
}

function show() {
  render(
    <AuthProvider>
      <MemoryRouter>
        <ProvisioningScreen />
      </MemoryRouter>
    </AuthProvider>,
  );
}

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
