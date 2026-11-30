import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, within } from '@testing-library/react';
import { ConnectionsScreen } from './agent-connections';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Connections screen: the outside apps the processes a person starts use
 * with their own account, read through `describe_my_connections`, which
 * answers for the signed-in person and calls no provider. Offered only to a
 * role the engine lists that tool to.
 */

const CRM = {
  name: 'crm',
  connected: false,
  connect_url: 'http://localhost:8080/connect/crm',
  used_by: ['crm_sync'],
};
const MAIL = {
  name: 'mail',
  connected: true,
  connected_as: 'ana@acme.example',
  used_by: ['send_invoice', 'chase_payment'],
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('ConnectionsScreen', () => {
  it('lists each connection with whether it is connected and as whom', async () => {
    const { sent } = stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM, MAIL] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const list = await screen.findByTestId('connections-list');
    expect(within(list).getByText('crm')).toBeTruthy();
    expect(within(list).getByText('Not connected')).toBeTruthy();
    expect(within(list).getByText('Connected as ana@acme.example')).toBeTruthy();
    expect(screen.getByTestId('connection-status').textContent).toBe('Not connected');
    expect(screen.getByTestId('connection-used-by').textContent).toBe('crm_sync');
    expect(callsOf(sent, 'describe_my_connections')[0]?.arguments).toEqual({});

    fireEvent.click(within(list).getByText('mail'));
    expect(screen.getByTestId('connection-status').textContent).toBe('Connected');
    expect(screen.getByTestId('connection-as').textContent).toBe('ana@acme.example');
    expect(screen.getByTestId('connection-used-by').textContent).toBe('send_invoice, chase_payment');
    // Without a connect address nobody can disconnect it here.
    expect(screen.queryByTestId('connection-disconnect')).toBeNull();
  });

  it('connects with a form posted to the engine, never a link', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const start = await screen.findByTestId('connection-connect-start');
    expect(start.textContent).toContain('Connect crm');
    const form = start.closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/crm');
    expect(screen.getByTestId('connection-connect').textContent).toContain('nothing is sent');
  });

  it('without a connect address, says an operator connects it', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [{ ...CRM, connect_url: null }] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const panel = await screen.findByTestId('connection-connect');
    expect(panel.textContent).toContain('Whoever operates this deployment connects it.');
    expect(screen.queryByTestId('connection-connect-start')).toBeNull();
  });

  it('asks before connecting, naming the person, when the engine sends them here', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [MAIL, CRM] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?confirm=crm');
    const confirm = await screen.findByTestId('connect-confirm');
    expect(confirm.textContent).toContain('Connect your account at crm?');
    expect(confirm.textContent).toContain('only the processes you start use it');
    const form = screen.getByTestId('connect-confirm-continue').closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/crm');
    // The connection asked about is the one shown.
    expect(screen.getByTestId('connection-detail').textContent).toContain('crm');
    expect(screen.getByTestId('connection-status').textContent).toBe('Not connected');
  });

  it('says what the connect route came back with', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [MAIL, { ...CRM, connected: true }] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?connected=crm');
    expect((await screen.findByTestId('connect-outcome')).textContent).toContain('Your account at crm is connected');
    expect(screen.getByTestId('connection-status').textContent).toBe('Connected');
  });

  it('says when the connect route came back refused', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?connect_error=scope_shortfall');
    const outcome = await screen.findByTestId('connect-outcome');
    expect(outcome.textContent).toContain('Your account was not connected');
    expect(outcome.textContent).toContain('granted less than this deployment needs');
    expect(outcome.textContent).toContain('scope_shortfall');
  });

  it('ignores an address that names a connection the person does not have, or no code at all', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?connected=evil&confirm=evil&connect_error=%3Cb%3Ehi%20there%3C%2Fb%3E');
    await screen.findByTestId('connection-detail');
    expect(screen.queryByTestId('connect-outcome')).toBeNull();
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
  });

  it('disconnects only after asking, with a post to the engine', async () => {
    const posted: string[] = [];
    stubMcp({
      tools: ['describe_my_connections'],
      calls: {
        describe_my_connections: () =>
          ok({ connections: [{ ...CRM, connected: true, connected_as: 'acct-ana' }] }),
      },
    });
    const realFetch = globalThis.fetch;
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).endsWith('/disconnect')) {
        posted.push(`${init?.method} ${String(input)}`);
        return Promise.resolve(new Response(null, { status: 204 }));
      }
      return realFetch(input, init);
    });
    renderAgent(<ConnectionsScreen />);
    await screen.findByTestId('connection-connected');
    fireEvent.click(screen.getByTestId('connection-disconnect'));
    expect(posted).toEqual([]);
    fireEvent.click(await screen.findByTestId('connection-disconnect-confirm'));
    await vi.waitFor(() => expect(posted).toEqual(['POST /connect/crm/disconnect']));
  });

  it('says so when no process the role starts uses a person’s account', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [] }) },
    });
    renderAgent(<ConnectionsScreen />);
    expect((await screen.findByTestId('connections-empty')).textContent).toContain('No app uses your own account');
  });

  it('is not offered to a role the engine does not list it to', async () => {
    const { sent } = stubMcp({ tools: ['describe_upstreams'] });
    renderAgent(<ConnectionsScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(callsOf(sent, 'describe_my_connections')).toEqual([]);
  });

  it('says what the engine said when it refuses', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => refuse('the credential store could not be read') },
    });
    renderAgent(<ConnectionsScreen />);
    expect((await screen.findByRole('alert')).textContent).toContain('the credential store could not be read');
  });
});
