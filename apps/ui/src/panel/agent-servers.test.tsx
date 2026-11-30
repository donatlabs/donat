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
