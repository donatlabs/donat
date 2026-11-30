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
    // Neither waits for the person's account: both are ready, and the header counts them.
    expect(within(list).getByRole('heading', { name: /^Ready\s*2$/ })).toBeTruthy();
    expect(screen.getByTestId('servers-count').textContent).toBe('2 servers');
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
    // That this is set at deploy time is said once, as a badge beside the title,
    // never as a note that pushes the list below the fold.
    expect(screen.queryAllByRole('note')).toHaveLength(0);
    const declared = screen.getByTestId('servers-declared');
    expect(screen.getByRole('banner').contains(declared)).toBe(true);
    expect(declared.textContent).toContain('Declared in mcp.yaml');
    expect(declared.textContent).toContain('donat mcp pin');
    // …and the detail says it in one muted line under its facts.
    expect(screen.getByTestId('server-declared').textContent).toContain('reviewed with donat mcp pin');
    // How to point an assistant here is a link from the header to Settings.
    expect(screen.getByTestId('servers-connect-assistant').getAttribute('href')).toBe('/settings/assistants');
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
    const waiting = within(screen.getByTestId('servers-list')).getByRole('region', { name: /^Needs your account\s*1$/ });
    expect(within(waiting).getByText('Connect your account to use its 2 tools')).toBeTruthy();
    // The connect panel comes straight under the name, before the facts and the tools.
    const detail = screen.getByTestId('server-detail');
    const panel = screen.getByTestId('server-connect');
    expect(panel.compareDocumentPosition(within(detail).getByTestId('server-account')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(panel.compareDocumentPosition(screen.getByTestId('server-tools')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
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

  it('lists the servers waiting for your account first, each with its own Connect', async () => {
    const waiting = { ...JIRA, connected: false, connect_url: 'http://localhost:8080/connect/jira' };
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [GITHUB, waiting] }) } });
    renderAgent(<ServersScreen />);
    const list = await screen.findByTestId('servers-list');
    const groups = within(list).getAllByRole('region');
    expect(groups.map((group) => group.getAttribute('aria-labelledby') && within(group).getByRole('heading').textContent)).toEqual([
      'Needs your account1',
      'Ready1',
    ]);
    // The one waiting is the one shown first.
    expect(within(screen.getByTestId('server-detail')).getByRole('heading', { level: 2 }).textContent).toBe('jira');
    // Its row's Connect asks the same question as the detail's: nothing starts until it is answered.
    expect(within(groups[1]!).queryByTestId('server-row-connect')).toBeNull();
    fireEvent.click(within(groups[0]!).getByTestId('server-row-connect'));
    const go = await screen.findByTestId('connect-confirm-continue');
    expect(go.closest('form')?.getAttribute('action')).toBe('/connect/jira');
  });

  it('puts the connected account and Disconnect straight under the name', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [CONNECTED_JIRA] }) } });
    renderAgent(<ServersScreen />);
    const connected = await screen.findByTestId('server-connected');
    expect(connected.compareDocumentPosition(screen.getByTestId('server-account')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(connected.compareDocumentPosition(screen.getByTestId('server-tools')) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(connected).getByTestId('server-disconnect')).toBeTruthy();
  });

  it('opens the server a link from elsewhere names, and only one the list holds', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA, GITHUB] }) } });
    renderAgent(<ServersScreen />, '/?open=github');
    await screen.findByTestId('servers-list');
    expect(within(screen.getByTestId('server-detail')).getByRole('heading', { level: 2 }).textContent).toBe('github');
    // Opening starts nothing.
    expect(screen.queryByTestId('connect-confirm')).toBeNull();
  });

  it('lists what each tool takes, from the pinned input schema tools/list gives the role', async () => {
    stubMcp({
      tools: [
        'describe_upstreams',
        {
          name: 'jira_search',
          inputSchema: {
            type: 'object',
            properties: {
              jql: { type: 'string', description: 'A JQL query.' },
              limit: { type: ['integer', 'null'] },
              fields: { type: 'array', items: { type: 'string' } },
              order: { enum: ['asc', 'desc'] },
            },
            required: ['jql'],
          },
        },
        { name: 'jira_comment', inputSchema: { type: 'object', properties: {} } },
      ],
      calls: { describe_upstreams: () => ok({ upstreams: [JIRA] }) },
    });
    renderAgent(<ServersScreen />);
    const read = await screen.findByTestId('server-tools-read');
    const toggle = await within(read).findByTestId('server-tool-arguments-toggle');
    expect(toggle.textContent).toBe('Arguments (4)');
    expect(toggle.getAttribute('aria-expanded')).toBe('false');
    fireEvent.click(toggle);
    const rows = within(within(read).getByTestId('server-tool-argument-list')).getAllByRole('term');
    expect(rows.map((row) => row.textContent)).toEqual(['jqlrequired', 'limit', 'fields', 'order']);
    const values = within(read).getAllByRole('definition').map((value) => value.textContent);
    expect(values).toEqual(['stringA JQL query.', 'integer', 'list of string', 'one of asc, desc']);
    expect(within(screen.getByTestId('server-tools-write')).getByTestId('server-tool-arguments').textContent).toBe(
      'Takes no arguments.',
    );
  });

  it('shows no arguments, and asks nothing more, for a tool tools/list gives no schema', async () => {
    stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [JIRA] }) } });
    renderAgent(<ServersScreen />);
    await screen.findByTestId('server-tools');
    expect(screen.queryByTestId('server-tool-arguments')).toBeNull();
  });

  it('says how the week’s calls went to a journal reader, and links each tool to its calls', async () => {
    const { sent } = stubMcp({
      tools: ['describe_upstreams', 'call_totals', 'list_calls'],
      calls: {
        describe_upstreams: () => ok({ upstreams: [CONNECTED_JIRA, GITHUB] }),
        call_totals: () =>
          ok({
            totals: [
              { tool: 'jira_search', calls: 12, ok: 9, refused: 1, error: 2, average_ms: 300 },
              { tool: 'jira_comment', calls: 4, ok: 4, refused: 0, error: 0, average_ms: 100 },
            ],
            next: null,
          }),
        list_calls: () =>
          ok({
            calls: [
              { id: 'c2', started_at: '2026-11-29T10:00:00Z', operation: 'jira_search', status: 'error', error_code: 'unavailable' },
              { id: 'c1', started_at: '2026-11-28T10:00:00Z', operation: 'jira_search', status: 'error', error_code: 'upstream-refused' },
            ],
            next: null,
          }),
      },
    });
    renderAgent(<ServersScreen />);
    const list = await screen.findByTestId('servers-list');
    // jira_search is also github's only tool: both rows count its failures.
    expect((await within(list).findAllByTestId('server-row-errors'))[0]!.textContent).toBe(' · 2 errors this week');
    expect(within(list).getAllByTestId('server-row-errors')[0]!.className).toContain('text-destructive');

    const tiles = screen.getByTestId('server-outcomes');
    expect(within(tiles).getByText('16')).toBeTruthy();
    // The average is weighted by calls: (12 × 300 + 4 × 100) / 16.
    expect(within(tiles).getByText('250 ms')).toBeTruthy();
    const search = within(screen.getByTestId('server-tools-read')).getByTestId('server-tool-outcomes');
    await waitFor(() => expect(search.textContent).toContain('last failure: The server could not be reached'));
    expect(search.textContent).toContain('12 calls this week· 1 refused· 2 failed');
    expect(within(search).getByRole('link', { name: 'See its calls' }).getAttribute('href')).toBe('/agent/calls?tool=jira_search');

    // One window, pinned: the totals per tool on MCP, and the failures only because there were some.
    const totals = callsOf(sent, 'call_totals');
    expect(totals).toHaveLength(1);
    expect(totals[0]!.arguments).toMatchObject({ by: ['tool'], surface: 'mcp' });
    expect(Date.now() - Date.parse(String(totals[0]!.arguments!.from))).toBeGreaterThan(6.9 * 86_400_000);
    expect(callsOf(sent, 'list_calls')[0]?.arguments).toMatchObject({ status: 'error', surface: 'mcp', from: totals[0]!.arguments!.from });
  });

  it('finds a tool’s last failure however many newer failures other tools had', async () => {
    // A hundred newer failures of a tool on another server: read from every
    // tool's failures together, jira_search's would be past the page.
    const elsewhere = Array.from({ length: 100 }, (_, index) => ({
      id: `x${index}`,
      started_at: '2026-11-29T12:00:00Z',
      operation: 'crm_lookup',
      status: 'error',
      error_code: 'unavailable',
    }));
    const { sent } = stubMcp({
      tools: ['describe_upstreams', 'call_totals', 'list_calls'],
      calls: {
        describe_upstreams: () => ok({ upstreams: [CONNECTED_JIRA] }),
        call_totals: () =>
          ok({
            totals: [
              { tool: 'jira_search', calls: 12, ok: 11, refused: 0, error: 1, average_ms: 300 },
              { tool: 'jira_comment', calls: 4, ok: 4, refused: 0, error: 0, average_ms: 100 },
              { tool: 'crm_lookup', calls: 100, ok: 0, refused: 0, error: 100, average_ms: 50 },
            ],
            next: null,
          }),
        list_calls: (args) =>
          ok({
            calls: args.tool
              ? [{ id: 'c1', started_at: '2026-11-28T10:00:00Z', operation: args.tool, status: 'error', error_code: 'upstream-refused' }]
              : elsewhere,
            next: null,
          }),
      },
    });
    renderAgent(<ServersScreen />);
    const search = await within(await screen.findByTestId('server-tools-read')).findByTestId('server-tool-outcomes');
    await waitFor(() => expect(search.textContent).toContain('last failure: The server refused'));
    // Asked of that tool alone, its newest only; a tool with no failure is asked nothing.
    expect(callsOf(sent, 'list_calls').map((call) => call.arguments)).toEqual([
      expect.objectContaining({ tool: 'jira_search', status: 'error', surface: 'mcp', limit: 1 }),
    ]);
    expect(within(screen.getByTestId('server-tools-write')).getByTestId('server-tool-outcomes').textContent).not.toContain('last failure');
  });

  it('asks the journal nothing, and draws no outcomes, for a role it is not published to', async () => {
    const { sent } = stubMcp({ tools: ['describe_upstreams'], calls: { describe_upstreams: () => ok({ upstreams: [CONNECTED_JIRA] }) } });
    renderAgent(<ServersScreen />);
    await screen.findByTestId('server-tools');
    expect(callsOf(sent, 'call_totals')).toEqual([]);
    expect(callsOf(sent, 'list_calls')).toEqual([]);
    expect(screen.queryByTestId('server-outcomes')).toBeNull();
    expect(screen.queryByTestId('server-tool-calls')).toBeNull();
  });
});
