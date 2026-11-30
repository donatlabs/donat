import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { ConnectionsScreen } from './agent-connections';
import { notify } from './notify';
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
const CONNECTED_CRM = { ...CRM, connected: true, connected_as: 'acct-ana' };

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function stubDisconnect(status: number): { posted: string[]; credentials: (RequestCredentials | undefined)[] } {
  const posted: string[] = [];
  const credentials: (RequestCredentials | undefined)[] = [];
  const realFetch = globalThis.fetch;
  vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input).endsWith('/disconnect')) {
      posted.push(`${init?.method} ${String(input)}`);
      credentials.push(init?.credentials);
      return Promise.resolve(new Response(null, { status }));
    }
    return realFetch(input, init);
  });
  return { posted, credentials };
}

describe('ConnectionsScreen', () => {
  it('lists each connection, the ones waiting for your account first, and as whom', async () => {
    const { sent } = stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [MAIL, CRM] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const list = await screen.findByTestId('connections-list');
    const connected = within(list).getByRole('region', { name: /^Connected\s*1$/ });
    // A process the person starts uses it, so it waits for them: named so, and first.
    const not = within(list).getByRole('region', { name: /^Needs your account\s*1$/ });
    expect(not.compareDocumentPosition(connected) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(connected).getByText('Connected as ana@acme.example')).toBeTruthy();
    expect(within(not).getByText('crm')).toBeTruthy();
    expect(within(not).getByText('Not connected · used by 1 process')).toBeTruthy();
    // The row carries its own Connect (from lg up), beside the row's button rather than in it.
    const rowConnect = within(not).getByTestId('connection-row-connect');
    expect(rowConnect.parentElement?.className).toContain('max-lg:hidden');
    expect(rowConnect.parentElement?.parentElement?.tagName).toBe('LI');
    expect(within(list).queryAllByTestId('connection-row-connect')).toHaveLength(1);
    // The first one listed is the one shown.
    expect(screen.getByTestId('connection-status').textContent).toBe('Not connected');
    fireEvent.click(within(list).getByText('mail'));
    expect(screen.getByTestId('connection-status').textContent).toBe('Connected');
    expect(screen.getByTestId('connection-connected-as').textContent).toBe('ana@acme.example');
    expect(within(screen.getByTestId('connection-used-by')).getByText('send_invoice')).toBeTruthy();
    expect(within(screen.getByTestId('connection-used-by')).getByText('chase_payment')).toBeTruthy();
    // Without a connect address nobody can disconnect it here.
    expect(screen.queryByTestId('connection-disconnect')).toBeNull();
    expect(callsOf(sent, 'describe_my_connections')[0]?.arguments).toEqual({});

    fireEvent.click(within(list).getByText('crm'));
    expect(screen.getByTestId('connection-status').textContent).toBe('Not connected');
    expect(screen.getByTestId('connection-as').textContent).toBe('—');
    expect(screen.getByTestId('connection-used-by').textContent).toBe('crm_sync');
  });

  it('draws agent-5: a bare list column and a heading-sm detail with a status badge that has an icon', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM, MAIL] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const list = await screen.findByTestId('connections-list');
    expect(list.className).toContain('lg:w-88');
    expect(list.className).toContain('lg:border-r');
    expect(list.closest('[data-slot="card"]')).toBeNull();
    const title = within(screen.getByTestId('connection-detail')).getByRole('heading', { level: 2, name: 'crm' });
    expect(title.className).toContain('heading-sm');
    expect(screen.getByTestId('connection-status').querySelector('svg')).not.toBeNull();
    // Read-only is said once, as the header's badge, not as a note eating the first screen.
    expect(screen.queryAllByRole('note')).toHaveLength(0);
    expect(screen.getByTestId('connections-declared').textContent).toContain('Declared in connectors.yaml');
    expect(screen.getByRole('banner').contains(screen.getByTestId('connections-declared'))).toBe(true);
  });

  it('on a phone, opens a connection from the list and comes back with Back', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM, MAIL] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const list = await screen.findByTestId('connections-list');
    expect(list.className).not.toContain('max-lg:hidden');
    fireEvent.click(within(list).getByText('crm'));
    expect(list.className).toContain('max-lg:hidden');
    expect(document.activeElement?.textContent).toBe('crm');
    const back = screen.getByTestId('connections-list-back');
    expect(back.textContent).toBe('All connections');
    expect(back.className).toContain('lg:hidden');
    fireEvent.click(back);
    expect(list.className).not.toContain('max-lg:hidden');
  });

  /**
   * Regression: the panel's own Connect posted at once, skipping the question
   * that names the person, which the comments said it asked.
   */
  it('asks the question that names the person before anything is posted, and only then a form to the engine', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const start = await screen.findByTestId('connection-connect-start');
    expect(start.textContent).toContain('Connect crm');
    expect(start.closest('a')).toBeNull();
    expect(start.closest('form')).toBeNull();
    expect(screen.getByTestId('connection-connect').textContent).toContain('nothing is sent');

    fireEvent.click(start);
    const confirm = await screen.findByTestId('connect-confirm');
    expect(confirm.textContent).toContain('the person signed in here');
    const go = screen.getByTestId('connect-confirm-continue');
    await waitFor(() => expect(go).toBeEnabled());
    const form = go.closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/crm');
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
    expect(confirm.textContent).toContain('the person signed in here');
    expect(confirm.textContent).toContain('only the processes you start use it');
    const form = screen.getByTestId('connect-confirm-continue').closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/crm');
    // The connection asked about is the one shown, and a phone opens on it.
    expect(screen.getByTestId('connection-detail').textContent).toContain('crm');
    expect(screen.getByTestId('connection-status').textContent).toBe('Not connected');
    expect(screen.getByTestId('connections-list').className).toContain('max-lg:hidden');
  });

  it('does not ask about a connection the deployment gives no connect address for', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [{ ...CRM, connect_url: null }] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?confirm=crm');
    await screen.findByTestId('connection-detail');
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
  });

  it('says what the connect route came back with', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [MAIL, { ...CRM, connected: true }] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?connected=crm');
    expect((await screen.findByTestId('connect-outcome')).textContent).toContain('Your account at crm is connected');
    expect(screen.getByTestId('connection-detail').textContent).toContain('crm');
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

  it('does not say a connection is connected when the address says so but the engine does not', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?connected=crm');
    await screen.findByTestId('connection-detail');
    expect(screen.queryByTestId('connect-outcome')).toBeNull();
  });

  it('disconnects only after asking, with a same-origin post to the engine, and says so', async () => {
    let disconnected = false;
    const { sent } = stubMcp({
      tools: ['describe_my_connections'],
      calls: {
        describe_my_connections: () => ok({ connections: [MAIL, disconnected ? CRM : CONNECTED_CRM] }),
      },
    });
    const { posted, credentials } = stubDisconnect(204);
    const success = vi.spyOn(notify, 'success');
    renderAgent(<ConnectionsScreen />);
    fireEvent.click(within(await screen.findByTestId('connections-list')).getByText('crm'));
    expect(screen.getByTestId('connection-detail').textContent).toContain('acct-ana');
    disconnected = true;
    fireEvent.click(screen.getByTestId('connection-disconnect'));
    expect(posted).toEqual([]);
    const dialog = await screen.findByTestId('connection-disconnect-dialog');
    expect(dialog.textContent).toContain('acct-ana');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Disconnect crm' }));
    await vi.waitFor(() => expect(posted).toEqual(['POST /connect/crm/disconnect']));
    expect(credentials).toEqual(['same-origin']);
    await vi.waitFor(() =>
      expect(success).toHaveBeenCalledWith(
        'Your account at crm is disconnected',
        'The processes you start stop at crm until you connect an account again.',
      ),
    );
    await vi.waitFor(() => expect(callsOf(sent, 'describe_my_connections')).toHaveLength(2));
    // Read again in place: the same connection stays open, now offering to connect.
    await screen.findByTestId('connection-connect');
    expect(screen.getByTestId('connection-status').textContent).toBe('Not connected');
    expect(within(screen.getByTestId('connection-detail')).getByRole('heading', { level: 2 }).textContent).toBe('crm');
    expect(screen.getByTestId('connections-list').className).toContain('max-lg:hidden');
  });

  it('keeps the question open and says why when the engine cannot be reached', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CONNECTED_CRM] }) },
    });
    const realFetch = globalThis.fetch;
    vi.stubGlobal('fetch', (input: RequestInfo | URL, init?: RequestInit) =>
      String(input).endsWith('/disconnect') ? Promise.reject(new TypeError('Failed to fetch')) : realFetch(input, init),
    );
    const success = vi.spyOn(notify, 'success');
    renderAgent(<ConnectionsScreen />);
    fireEvent.click(await screen.findByTestId('connection-disconnect'));
    const dialog = await screen.findByTestId('connection-disconnect-dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Disconnect crm' }));
    expect((await screen.findByTestId('connection-disconnect-dialog-error')).textContent).toBe(
      'Your account at crm could not be disconnected: the engine could not be reached. Try again.',
    );
    expect(success).not.toHaveBeenCalled();
  });

  /** Regression: "…go out as acct-staff" wrapped as "acct" / "-staff" (break-all). */
  it('says as which account calls go out without splitting its name', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CONNECTED_CRM] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const account = await screen.findByTestId('connection-account-as');
    expect(account.textContent).toBe('acct-ana');
    expect(account.className).not.toContain('break-all');
    expect(account.querySelector('wbr')).toBeNull();
    expect(account.querySelector('span')?.className).toContain('whitespace-nowrap');
  });

  it('says so when no process the role starts uses a person’s account', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const empty = await screen.findByTestId('connections-empty');
    expect(empty.textContent).toContain('No app uses your own account');
    expect(empty.className).toContain('border-dashed');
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

  it('calls the ones nothing of yours uses plainly "Not connected", still first', async () => {
    const idle = { ...CRM, used_by: [] };
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [MAIL, idle] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const list = await screen.findByTestId('connections-list');
    const headings = within(list).getAllByRole('heading').map((heading) => heading.textContent);
    expect(headings).toEqual(['Not connected1', 'Connected1']);
  });

  it('puts the connected account and Disconnect straight under the name', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CONNECTED_CRM] }) },
    });
    renderAgent(<ConnectionsScreen />);
    const connected = await screen.findByTestId('connection-connected');
    expect(connected.compareDocumentPosition(screen.getByTestId('connection-used-by')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('opens the connection a link from Your account names', async () => {
    stubMcp({
      tools: ['describe_my_connections'],
      calls: { describe_my_connections: () => ok({ connections: [CRM, MAIL] }) },
    });
    renderAgent(<ConnectionsScreen />, '/?open=mail');
    await screen.findByTestId('connections-list');
    expect(screen.getByTestId('connection-status').textContent).toBe('Connected');
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
  });
});
