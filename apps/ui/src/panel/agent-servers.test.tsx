import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, within } from '@testing-library/react';
import { ServersScreen } from './agent-servers';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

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

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('ServersScreen', () => {
  it('lists the servers and the tools of the selected one, by what they do', async () => {
    const { sent } = stubMcp({
      tools: ['describe_upstreams', 'jira_search'],
      calls: { describe_upstreams: () => ok({ upstreams: [JIRA, GITHUB] }) },
    });
    renderAgent(<ServersScreen />);
    const list = await screen.findByTestId('servers-list');
    expect(within(list).getByText('jira')).toBeTruthy();
    expect(within(list).getByText(/2 tools · Your account · jira.example.com/)).toBeTruthy();
    expect(screen.getByTestId('server-account').textContent).toBe('Your own account there, never your session');
    expect(screen.getByTestId('server-account-note').textContent).toContain('nothing is sent');
    const detail = screen.getByTestId('server-detail');
    expect(detail.textContent).toContain('It says it is Atlassian MCP 2.1, at jira.example.com.');
    expect(screen.getByTestId('server-pinned').textContent).toBe('2026-11-29');
    expect(within(screen.getByTestId('server-tools-read')).getByText('Search Jira')).toBeTruthy();
    expect(within(screen.getByTestId('server-tools-write')).getByText('Changes data there')).toBeTruthy();
    expect(callsOf(sent, 'describe_upstreams')[0]?.arguments).toEqual({});

    fireEvent.click(within(list).getByText('github'));
    expect(screen.getByTestId('server-detail').textContent).toContain('A company MCP server, at api.github.com.');
    expect(screen.getByTestId('server-pinned').textContent).toBe('Not pinned');
    expect(screen.getByTestId('server-account').textContent).toBe('The deployment’s account, never your session');
    expect(screen.queryByTestId('server-account-note')).toBeNull();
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
    // Starting is a form posted to this origin, never a link another site could open.
    const start = screen.getByTestId('server-connect-start');
    expect(start.textContent).toContain('Connect jira');
    const form = start.closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/jira');
    expect(screen.queryByTestId('server-account-note')).toBeNull();
    expect(screen.queryByTestId('server-disconnect')).toBeNull();
  });

  it('says what the connect route came back with', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [GITHUB, { ...JIRA, connected: true }] }) },
    });
    renderAgent(<ServersScreen />, '/?connected=jira');
    expect((await screen.findByTestId('connect-outcome')).textContent).toContain('Your account at jira is connected');
    // The server just connected is the one shown.
    expect((await screen.findByTestId('server-detail')).textContent).toContain('It says it is Atlassian MCP');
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
    const form = screen.getByTestId('connect-confirm-continue').closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/jira');
    expect(screen.getByTestId('server-detail').textContent).toContain('It says it is Atlassian MCP');
  });

  it('ignores an address that names a server this role does not reach, or no code at all', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA] }) } });
    renderAgent(<ServersScreen />, '/?connected=evil&confirm=evil&connect_error=%3Cb%3Ehi%20there%3C%2Fb%3E');
    await screen.findByTestId('server-detail');
    expect(screen.queryByTestId('connect-outcome')).toBeNull();
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
  });

  it('says when the connect route came back refused', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA] }) } });
    renderAgent(<ServersScreen />, '/?connect_error=provider_access_denied');
    const outcome = await screen.findByTestId('connect-outcome');
    expect(outcome.textContent).toContain('Your account was not connected');
    expect(outcome.textContent).toContain('The server turned the connection down');
    expect(outcome.textContent).toContain('provider_access_denied');
  });

  it('shows a connected account with a disconnect button that posts to the engine', async () => {
    const posted: string[] = [];
    stubMcp({
      tools: ['describe_upstreams'],
      calls: {
        describe_upstreams: () =>
          ok({
            upstreams: [
              { ...JIRA, connected: true, connected_as: 'ana@acme.example', connect_url: 'http://localhost:8080/connect/jira' },
            ],
          }),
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
    renderAgent(<ServersScreen />);
    await screen.findByTestId('server-connected');
    expect(screen.getByTestId('server-connection').textContent).toBe('Connected');
    expect(screen.getByTestId('server-connected-as').textContent).toBe('ana@acme.example');
    // Asks first; nothing is posted until confirmed.
    fireEvent.click(screen.getByTestId('server-disconnect'));
    expect(posted).toEqual([]);
    fireEvent.click(await screen.findByTestId('server-disconnect-confirm'));
    await vi.waitFor(() => expect(posted).toEqual(['POST /connect/jira/disconnect']));
  });

  it('without a connect address, says an operator connects it', async () => {
    stubMcp({
      tools: ['describe_upstreams'],
      calls: { describe_upstreams: () => ok({ upstreams: [{ ...JIRA, connected: false }] }) },
    });
    renderAgent(<ServersScreen />);
    const panel = await screen.findByTestId('server-connect');
    expect(panel.textContent).toContain('Whoever operates this deployment connects it.');
    expect(screen.queryByTestId('server-connect-link')).toBeNull();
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
