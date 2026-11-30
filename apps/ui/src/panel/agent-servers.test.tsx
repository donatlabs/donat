import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { ServersScreen } from './agent-servers';
import { notify } from './notify';
import { callsOf, ok, refuse, renderAgent, stubMcp, type McpCall } from '../test-mcp';

/**
 * The Servers screen: the company MCP servers the role reaches, read through
 * `describe_upstreams`, which calls no server. Offered only to a role the
 * engine lists that tool to.
 */

const JIRA = {
  name: 'jira',
  account: 'yours',
  host: 'jira.example.com',
  server: { name: 'Atlassian MCP', version: '2.1' },
  pinned_at: '2026-11-29T10:00:00Z',
  protocol_version: '2025-06-18',
  tools: [
    { name: 'jira_search', upstream: 'searchIssues', title: 'Search Jira', description: 'Search issues.', reads_only: true },
    { name: 'jira_comment', upstream: 'addComment', title: null, description: null, reads_only: false },
  ],
};
const GITHUB = { name: 'github', account: 'deployment', host: 'api.github.com', server: null, pinned_at: null, protocol_version: null, tools: [JIRA.tools[0]!] };
const CONNECTED_JIRA = { ...JIRA, connected: true, connected_as: 'ana@acme.example', connect_url: 'http://localhost:8080/connect/jira' };

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** Answer `/disconnect` with `status`, recording what was posted; every other request goes to the MCP stub. */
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

const listOf = (sent: McpCall[]) => callsOf(sent, 'describe_upstreams');

describe('ServersScreen', () => {
  it('lists the servers and the tools of the selected one, by what they do', async () => {
    const { sent } = stubMcp({
      tools: ['describe_upstreams', 'jira_search'],
      calls: { describe_upstreams: () => ok({ upstreams: [JIRA, GITHUB] }) },
    });
    renderAgent(<ServersScreen />);
    const list = await screen.findByTestId('servers-list');
    expect(within(list).getByRole('heading', { name: /^Servers you reach\s*2$/ })).toBeTruthy();
    expect(within(list).getByText('jira')).toBeTruthy();
    expect(within(list).getByText(/2 tools · Your account · jira.example.com/)).toBeTruthy();
    expect(screen.getByTestId('server-account').textContent).toBe('Your own account there, never your session');
    expect(screen.getByTestId('server-account-note').textContent).toContain('nothing is sent');
    const detail = screen.getByTestId('server-detail');
    expect(detail.textContent).toContain('It says it is Atlassian MCP 2.1, at jira.example.com.');
    // A moment in the reader's own day, never a cut ISO string.
    const pinned = within(screen.getByTestId('server-pinned')).getByText((_, node) => node?.tagName === 'TIME');
    expect(pinned.getAttribute('dateTime')).toBe('2026-11-29T10:00:00.000Z');
    expect(screen.getByTestId('server-host').textContent).toContain('jira.example.com');
    expect(within(screen.getByTestId('server-host')).getByRole('button', { name: 'Copy host' })).toBeTruthy();
    expect(within(screen.getByTestId('server-tools-read')).getByText('Search Jira')).toBeTruthy();
    expect(within(screen.getByTestId('server-tools-write')).getByText('Changes data there')).toBeTruthy();
    expect(callsOf(sent, 'describe_upstreams')[0]?.arguments).toEqual({});

    fireEvent.click(within(list).getByText('github'));
    expect(screen.getByTestId('server-detail').textContent).toContain('A company MCP server, at api.github.com.');
    expect(screen.getByTestId('server-pinned').textContent).toBe('Not pinned');
    expect(screen.getByTestId('server-account').textContent).toBe('The deployment’s account, never your session');
    expect(screen.queryByTestId('server-account-note')).toBeNull();
    expect(screen.queryByTestId('server-tools-write')).toBeNull();
  });

  it('draws agent-5: a bare list column, a heading-sm detail, and the tools in one list with counted groups', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA, GITHUB] }) } });
    renderAgent(<ServersScreen />);
    const list = await screen.findByTestId('servers-list');
    expect(list.className).toContain('lg:w-88');
    expect(list.className).toContain('lg:border-r');
    expect(list.closest('[data-slot="card"]')).toBeNull();
    const title = within(screen.getByTestId('server-detail')).getByRole('heading', { level: 2, name: 'jira' });
    expect(title.className).toContain('heading-sm');
    const tools = screen.getByTestId('server-tools');
    expect(tools.className).toContain('divide-y');
    expect(tools.className).toContain('rounded-xl');
    expect(within(tools).getByRole('group', { name: /^Read\s*1$/ })).toBeTruthy();
    expect(within(tools).getByRole('group', { name: /^Write\s*1$/ })).toBeTruthy();
    // The note that this is set at deploy time comes once, straight under the header.
    const notes = screen.getAllByRole('note');
    expect(notes).toHaveLength(1);
    expect(screen.getByRole('banner').nextElementSibling?.contains(notes[0]!)).toBe(true);
  });

  it('on a phone, opens a server from the list and comes back with Back', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA, GITHUB] }) } });
    renderAgent(<ServersScreen />);
    const list = await screen.findByTestId('servers-list');
    const detail = () => screen.getByTestId('server-detail').parentElement!.parentElement!;
    // The list first; the detail waits below lg.
    expect(list.className).not.toContain('max-lg:hidden');
    expect(detail().className).toContain('max-lg:hidden');
    expect(within(list).getAllByRole('button')[0]!.querySelector('.lucide-chevron-right')).not.toBeNull();

    fireEvent.click(within(list).getByText('github'));
    expect(list.className).toContain('max-lg:hidden');
    expect(detail().className).not.toContain('max-lg:hidden');
    // The header makes room for the detail; the focus goes with it.
    expect(screen.getByRole('banner').className).toContain('max-lg:sr-only');
    expect(document.activeElement?.textContent).toBe('github');

    fireEvent.click(screen.getByTestId('servers-list-back'));
    expect(list.className).not.toContain('max-lg:hidden');
    expect(detail().className).toContain('max-lg:hidden');
    expect(screen.getByRole('banner').className).not.toContain('max-lg:sr-only');
    expect((document.activeElement as HTMLElement | null)?.getAttribute('aria-current')).toBe('true');
  });

  it('offers to connect your own account where the deployment lets you', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: {
        describe_upstreams: () =>
          ok({ upstreams: [{ ...JIRA, connected: false, connect_url: 'http://localhost:8080/connect/jira' }] }),
      },
    });
    renderAgent(<ServersScreen />);
    await screen.findByTestId('server-connect');
    expect(screen.getByTestId('server-connection').textContent).toBe('Not connected');
    expect(within(screen.getByTestId('servers-list')).getByText(/Your account, not connected/)).toBeTruthy();
    expect(screen.queryByTestId('server-account-note')).toBeNull();
    expect(screen.queryByTestId('server-disconnect')).toBeNull();
    // Starting asks the question that names the person; its form, posted to
    // this origin, is what starts — never a link another site could open.
    const start = screen.getByTestId('server-connect-start');
    expect(start.textContent).toContain('Connect jira');
    expect(start.closest('form')).toBeNull();
    fireEvent.click(start);
    await screen.findByTestId('connect-confirm');
    const go = screen.getByTestId('connect-confirm-continue');
    await waitFor(() => expect(go).toBeEnabled());
    const form = go.closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/jira');
  });

  it('says what the connect route came back with', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [GITHUB, { ...JIRA, connected: true }] }) },
    });
    renderAgent(<ServersScreen />, '/?connected=jira');
    expect((await screen.findByTestId('connect-outcome')).textContent).toContain('Your account at jira is connected');
    // The server just connected is the one shown, on a phone too.
    expect((await screen.findByTestId('server-detail')).textContent).toContain('It says it is Atlassian MCP');
    expect(screen.getByTestId('servers-list').className).toContain('max-lg:hidden');
  });

  it('does not say a server is connected when the address says so but the engine does not', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [{ ...JIRA, connected: false }] }) },
    });
    renderAgent(<ServersScreen />, '/?connected=jira');
    await screen.findByTestId('server-detail');
    expect(screen.queryByTestId('connect-outcome')).toBeNull();
  });

  it('asks before connecting, naming the person, when the engine sends them here', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: {
        describe_upstreams: () =>
          ok({ upstreams: [GITHUB, { ...JIRA, connected: false, connect_url: 'http://localhost:8080/connect/jira' }] }),
      },
    });
    renderAgent(<ServersScreen />, '/?confirm=jira');
    const confirm = await screen.findByTestId('connect-confirm');
    expect(confirm.textContent).toContain('Connect your account at jira?');
    expect(confirm.textContent).toContain('the person signed in here');
    const form = screen.getByTestId('connect-confirm-continue').closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/jira');
    expect(screen.getByTestId('server-detail').textContent).toContain('It says it is Atlassian MCP');
    // A phone opens on the server asked about.
    expect(screen.getByTestId('servers-list').className).toContain('max-lg:hidden');
  });

  it('does not ask about a server that is not yours to connect', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [GITHUB, JIRA] }) } });
    // github is called with the deployment's account; jira offers no connect address.
    renderAgent(<ServersScreen />, '/?confirm=github');
    await screen.findByTestId('server-detail');
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
  });

  it('ignores an address that names a server this role does not reach, or no code at all', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA] }) } });
    renderAgent(<ServersScreen />, '/?connected=evil&confirm=evil&connect_error=%3Cb%3Ehi%20there%3C%2Fb%3E');
    await screen.findByTestId('server-detail');
    expect(screen.queryByTestId('connect-outcome')).toBeNull();
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
    expect(screen.getByTestId('servers-list').className).not.toContain('max-lg:hidden');
  });

  it('says when the connect route came back refused', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA] }) } });
    renderAgent(<ServersScreen />, '/?connect_error=provider_access_denied');
    const outcome = await screen.findByTestId('connect-outcome');
    expect(outcome.textContent).toContain('Your account was not connected');
    expect(outcome.textContent).toContain('The server turned the connection down');
    expect(outcome.textContent).toContain('provider_access_denied');
  });

  it('shows a connected account with a disconnect button that posts to the engine, and says so', async () => {
    const { sent } = stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [CONNECTED_JIRA] }) },
    });
    const { posted, credentials } = stubDisconnect(204);
    const success = vi.spyOn(notify, 'success');
    renderAgent(<ServersScreen />);
    await screen.findByTestId('server-connected');
    const badge = screen.getByTestId('server-connection');
    expect(badge.textContent).toBe('Connected');
    expect(badge.querySelector('svg')).not.toBeNull();
    expect(screen.getByTestId('server-connected-as').textContent).toBe('ana@acme.example');
    expect(screen.getByRole('button', { name: 'Copy account' })).toBeTruthy();
    // Asks first; nothing is posted until confirmed.
    fireEvent.click(screen.getByTestId('server-disconnect'));
    expect(posted).toEqual([]);
    const dialog = await screen.findByTestId('server-disconnect-dialog');
    expect(dialog.textContent).toContain('ana@acme.example');
    expect(dialog.textContent).toContain('refused until you connect an account again');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Disconnect jira' }));
    await vi.waitFor(() => expect(posted).toEqual(['POST /connect/jira/disconnect']));
    expect(credentials).toEqual(['same-origin']);
    await vi.waitFor(() => expect(success).toHaveBeenCalledWith('Your account at jira is disconnected', expect.any(String)));
    // Read again, so the screen says what the engine now holds.
    await vi.waitFor(() => expect(listOf(sent)).toHaveLength(2));
  });

  it('keeps the question open and says why when the engine refuses to disconnect', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [CONNECTED_JIRA] }) } });
    const { posted } = stubDisconnect(500);
    const success = vi.spyOn(notify, 'success');
    renderAgent(<ServersScreen />);
    fireEvent.click(await screen.findByTestId('server-disconnect'));
    const dialog = await screen.findByTestId('server-disconnect-dialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Disconnect jira' }));
    expect((await screen.findByTestId('server-disconnect-dialog-error')).textContent).toContain(
      'Your account at jira could not be disconnected (500)',
    );
    expect(posted).toHaveLength(1);
    expect(success).not.toHaveBeenCalled();
    expect(screen.getByTestId('server-disconnect-dialog')).toBeTruthy();
  });

  it('without a connect address, says an operator connects it', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [{ ...JIRA, connected: false }] }) },
    });
    renderAgent(<ServersScreen />);
    const panel = await screen.findByTestId('server-connect');
    expect(panel.textContent).toContain('Whoever operates this deployment connects it.');
    expect(screen.queryByTestId('server-connect-start')).toBeNull();
  });

  it('says so, framed, when no server is published to the role', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [] }) } });
    renderAgent(<ServersScreen />);
    const empty = await screen.findByTestId('servers-empty');
    expect(empty.textContent).toContain('No server is published to your role');
    expect(empty.className).toContain('border-dashed');
  });

  it('is not offered to a role the engine lists no server tool to', async () => {
    const { sent } = stubMcp({ tools: ['get_instructions'] });
    renderAgent(<ServersScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(callsOf(sent, 'describe_upstreams')).toEqual([]);
  });

  it('says what the engine said when it refuses', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => refuse('the catalogue could not be read') } });
    renderAgent(<ServersScreen />);
    expect((await screen.findByRole('alert')).textContent).toContain('the catalogue could not be read');
  });
});
