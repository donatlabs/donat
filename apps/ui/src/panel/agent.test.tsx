import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, waitFor } from '@testing-library/react';
import { SidebarProvider } from '@/components/ui/sidebar';
import { AGENT_SCREENS, AgentNav, offers } from './agent';
import { renderAgent, stubMcp } from '../test-mcp';

/**
 * Which agent screens a role has is what `tools/list` publishes it, and
 * nothing else: no role name is read anywhere in the panel.
 */

afterEach(() => {
  vi.unstubAllGlobals();
});

const nav = () =>
  renderAgent(
    <SidebarProvider>
      <AgentNav />
    </SidebarProvider>,
  );

describe('AgentNav', () => {
  it('lists the screens the role’s tools make', async () => {
    stubMcp({
      tools: ['get_instructions', 'list_stored_queries', 'describe_schema', 'store_query', 'list_cubes', 'describe_cube', 'query_cube', 'list_my_calls'],
    });
    nav();
    await screen.findByTestId('agent-nav');
    expect(screen.getAllByRole('link').map((link) => [link.textContent, link.getAttribute('href')])).toEqual([
      ['Knowledge', '/agent/knowledge'],
      ['Memory', '/agent/memory'],
      ['Numbers', '/agent/numbers'],
      ['Approvals', '/agent/approvals'],
    ]);
  });

  it('gives an approver only what an approver is published', async () => {
    stubMcp({ tools: ['list_pending_calls', 'approve_call', 'reject_call'] });
    nav();
    await screen.findByTestId('agent-nav');
    expect(screen.getAllByRole('link').map((link) => link.textContent)).toEqual(['Approvals']);
  });

  it('draws no Agent group at all for a role given none of the tools', async () => {
    const { sent } = stubMcp({ tools: [] });
    nav();
    await waitFor(() => expect(sent.some((call) => call.method === 'tools/list')).toBe(true));
    expect(screen.queryByTestId('agent-nav')).toBeNull();
    expect(screen.queryByText('Agent')).toBeNull();
  });
});

describe('offers', () => {
  const memory = AGENT_SCREENS.find((screen) => screen.key === 'memory')!;

  it('offers Memory only to a role that may store and read back', () => {
    expect(offers(memory, new Set(['list_stored_queries']))).toBe(false);
    expect(offers(memory, new Set(['store_query']))).toBe(false);
    expect(offers(memory, new Set(['store_query', 'list_stored_queries']))).toBe(true);
  });
});
