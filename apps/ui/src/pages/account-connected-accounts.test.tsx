import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, within } from '@testing-library/react';
import { AccountScreen } from './account';
import { ConnectedAccountsCard, manageHref, ownAccounts } from './account-connected-accounts';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * Your account's "Connected accounts": every outside account of the person's
 * own — company servers their agent reaches as them, apps their processes
 * reach as them — in one list, each linked to the screen it is managed on.
 */

const UPSTREAMS = [
  { name: 'jira', account: 'yours', connected: true, connected_as: 'ana@acme.example', tools: [] },
  { name: 'github', account: 'deployment', tools: [] },
  { name: 'linear', account: 'yours', connected: false, tools: [] },
];
const CONNECTIONS = [{ name: 'crm', connected: false, used_by: ['crm_sync'] }];

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe('ConnectedAccountsCard', () => {
  it('lists both kinds of your own account, the ones not connected first, each linked to where it is managed', async () => {
    stubMcp({
      tools: ['describe_upstreams', 'describe_my_connections'],
      calls: {
        describe_upstreams: () => ok({ upstreams: UPSTREAMS }),
        describe_my_connections: () => ok({ connections: CONNECTIONS }),
      },
    });
    renderAgent(<ConnectedAccountsCard />);
    const list = await screen.findByTestId('connected-accounts-list');
    const rows = within(list).getAllByTestId('connected-account');
    // The deployment's own account at github is nobody's to connect: not listed.
    expect(rows.map((row) => within(row).getByRole('heading').textContent)).toEqual(['linear', 'crm', 'jira']);
    expect(rows[0]!.textContent).toContain('Not connected');
    expect(rows[0]!.textContent).toContain('Your agent’s calls');
    expect(rows[1]!.textContent).toContain('Processes you start');
    expect(rows[2]!.textContent).toContain('Your agent’s calls · as ana@acme.example');
    const manage = rows.map((row) => within(row).getByRole('link', { name: /^Manage / }).getAttribute('href'));
    expect(manage).toEqual(['/agent/servers?open=linear', '/agent/connections?open=crm', '/agent/servers?open=jira']);
  });

  it('draws nothing, and asks nothing, for a role given neither tool', async () => {
    const { sent } = stubMcp({ tools: ['get_instructions'] });
    const { container } = renderAgent(<ConnectedAccountsCard />);
    await vi.waitFor(() => expect(sent.some((call) => call.method === 'tools/list')).toBe(true));
    expect(container.textContent).toBe('');
    expect(callsOf(sent, 'describe_upstreams')).toEqual([]);
    expect(callsOf(sent, 'describe_my_connections')).toEqual([]);
  });

  it('draws nothing when the role has no account of its own anywhere', async () => {
    const { sent } = stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [UPSTREAMS[1]] }) },
    });
    const { container } = renderAgent(<ConnectedAccountsCard />);
    await vi.waitFor(() => expect(callsOf(sent, 'describe_upstreams')).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(container.textContent).toBe('');
  });

  it('keeps the rows of one tool when the other could not be read', async () => {
    stubMcp({
      tools: ['describe_upstreams', 'describe_my_connections'],
      calls: {
        describe_upstreams: () => refuse('the catalogue could not be read'),
        describe_my_connections: () => ok({ connections: CONNECTIONS }),
      },
    });
    renderAgent(<ConnectedAccountsCard />);
    const list = await screen.findByTestId('connected-accounts-list');
    expect(within(list).getAllByTestId('connected-account')).toHaveLength(1);
  });

  it('is part of Your account, after the connected applications', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: CONNECTIONS }) },
    });
    renderAgent(<AccountScreen />, '/account', {
      user: { id: 'u-1', email: 'ana@acme.example', name: 'Ana', password: true },
    });
    const card = await screen.findByTestId('connected-accounts');
    const applications = document.getElementById('applications')!;
    expect(applications.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(card).getByRole('heading', { level: 2 }).textContent).toBe('Connected accounts');
  });
});

describe('ownAccounts', () => {
  it('keeps only the person’s own servers, and orders not connected first', () => {
    expect(ownAccounts(UPSTREAMS, CONNECTIONS).map((row) => `${row.kind}:${row.name}`)).toEqual([
      'server:linear',
      'connection:crm',
      'server:jira',
    ]);
  });

  it('links a name the address must carry whole', () => {
    expect(manageHref({ kind: 'connection', name: 'a b&c', connected: false, connectedAs: null })).toBe(
      '/agent/connections?open=a+b%26c',
    );
  });
});
