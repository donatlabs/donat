import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { useState } from 'react';
import { BookXIcon } from 'lucide-react';
import { SidebarProvider } from '@/components/ui/sidebar';
import { TooltipProvider } from '@/components/ui/tooltip';
import {
  AGENT_SCREENS,
  AgentGate,
  AgentNav,
  CallDialog,
  ScopeBadge,
  ScreenTabs,
  StatTiles,
  TagList,
  announcePendingChange,
  offers,
  pendingLabel,
  useAgentTools,
  useToolCall,
} from './agent';
import { callsOf, ok, renderAgent, stubMcp } from '../test-mcp';

/**
 * Which agent screens a role has is what `tools/list` publishes it, and
 * nothing else: no role name is read anywhere in the panel.
 */

afterEach(() => {
  vi.unstubAllGlobals();
});

/** What a screen beside the nav sees of `tools/list`, with its Retry. */
function Probe() {
  const tools = useAgentTools();
  return (
    <button type="button" data-testid="tools-status" onClick={tools.retry}>
      {tools.status}
    </button>
  );
}

const nav = () =>
  renderAgent(
    <SidebarProvider>
      <AgentNav />
      <Probe />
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
    stubMcp({ tools: [] });
    nav();
    // Answered, not merely asked: the nav draws nothing while loading too.
    await screen.findByText('ready');
    expect(screen.queryByTestId('agent-nav')).toBeNull();
    expect(screen.queryByText('Agent')).toBeNull();
  });

  it('comes back when a screen retries a tools/list that failed', async () => {
    stubMcp({ tools: ['list_pending_calls'], listFailures: 1 });
    nav();
    fireEvent.click(await screen.findByText('failed'));
    await screen.findByTestId('agent-nav');
    expect(screen.getAllByRole('link').map((link) => link.textContent)).toEqual(['Approvals']);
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

describe('useToolCall', () => {
  it('never answers new arguments with the answer to the old ones', async () => {
    stubMcp({
      tools: [],
      calls: { call_totals: (args) => (args.by === 'role' ? 'pending' : ok({ by: args.by })) },
    });
    // Every render: what was asked, and what the hook said it has.
    const seen: { asked: string; data?: unknown }[] = [];
    function Probe() {
      const [by, setBy] = useState('tool');
      const call = useToolCall<{ by: string }>('call_totals', { by });
      seen.push({ asked: by, data: call.status === 'ready' ? call.data.by : undefined });
      return (
        <button type="button" data-testid="probe" onClick={() => setBy('role')}>
          {call.status}
        </button>
      );
    }
    renderAgent(<Probe />);
    await waitFor(() => expect(screen.getByTestId('probe').textContent).toBe('ready'));
    fireEvent.click(screen.getByTestId('probe'));
    await waitFor(() => expect(screen.getByTestId('probe').textContent).toBe('loading'));
    expect(seen.filter((render) => render.data !== undefined && render.data !== render.asked)).toEqual([]);
  });
});

describe('AgentGate', () => {
  it('waits with the list skeleton, header kept, rather than a spinner', () => {
    stubMcp({ tools: 'pending' });
    renderAgent(
      <AgentGate screen="journal" title="Calls" description="Every call." testId="gate">
        {() => <p>the screen</p>}
      </AgentGate>,
    );
    const skeleton = screen.getByTestId('screen-skeleton');
    expect(skeleton).toHaveAttribute('role', 'status');
    expect(skeleton.textContent).toContain('Loading…');
    expect(within(skeleton).getAllByRole('table')).toHaveLength(1);
    expect(document.querySelector('[data-slot="spinner"]')).toBeNull();
  });
});

describe('the pending count on the Approvals entry', () => {
  const WAITING = { id: 'w', tool: 'mark_pet_sold', arguments: {} };

  it('says how many calls wait for the person, from the first page only', async () => {
    let next: string | null = null;
    let calls = [WAITING, { ...WAITING, id: 'x' }, { ...WAITING, id: 'y' }];
    const { sent } = stubMcp({
      tools: ['list_pending_calls', 'approve_call'],
      calls: { list_pending_calls: () => ok({ calls, next }) },
    });
    nav();
    expect((await screen.findByTestId('agent-nav-pending')).textContent).toBe('3 waiting for you');
    expect(callsOf(sent, 'list_pending_calls')[0]?.arguments).toEqual({ limit: 20 });

    // A decision elsewhere on screen asks again.
    calls = [WAITING];
    next = 'more';
    act(() => announcePendingChange());
    await waitFor(() => expect(screen.getByTestId('agent-nav-pending').textContent).toBe('1+ waiting for you'));
  });

  it('draws no count when nothing waits, and asks nothing of a role that decides nothing', async () => {
    const { sent } = stubMcp({ tools: ['list_my_calls'], calls: {} });
    nav();
    await screen.findByTestId('agent-nav');
    expect(screen.queryByTestId('agent-nav-pending')).toBeNull();
    expect(callsOf(sent, 'list_pending_calls')).toEqual([]);
    expect(pendingLabel({ count: 0, more: false })).toBeNull();
    expect(pendingLabel({ count: 20, more: true })).toBe('20+');
  });
});

describe('the screens’ furniture', () => {
  it('says whose rows a screen shows in the same words everywhere', () => {
    render(
      <>
        <ScopeBadge rows="own" testId="own" />
        <ScopeBadge rows="shared" testId="shared" />
        <ScopeBadge rows="shared" tenanted testId="tenant" />
      </>,
    );
    expect(screen.getByTestId('own').textContent).toBe('Only yours');
    expect(screen.getByTestId('shared').textContent).toBe('Everyone’s');
    expect(screen.getByTestId('tenant').textContent).toBe('Everyone’s in your tenant');
  });

  it('draws stat tiles that filter when pressed, with a skeleton while counting', () => {
    const chosen: string[] = [];
    render(
      <StatTiles
        tiles={[
          { key: 'a', label: 'No knowledge', value: '3', icon: BookXIcon, note: 'add a rule' },
          { key: 'b', label: 'Failed', value: null, note: '2 failed', alert: true },
        ]}
        selected="a"
        onSelect={(key) => chosen.push(key)}
        label="By reason"
        tileTestId="tile"
      />,
    );
    const [first, second] = screen.getAllByTestId('tile');
    expect(first).toHaveAttribute('aria-pressed', 'true');
    expect(second).toHaveAttribute('aria-pressed', 'false');
    expect(second!.querySelector('[data-slot="skeleton"]')).toBeTruthy();
    expect(within(second!).getByText('2 failed').className).toContain('text-destructive');
    fireEvent.click(second!);
    expect(chosen).toEqual(['b']);
  });

  it('draws tags one way, and nothing for none', () => {
    const { container } = render(<TagList tags="inventory, sales," />);
    expect(screen.getAllByRole('listitem').map((item) => item.textContent)).toEqual(['inventory', 'sales']);
    container.remove();
    render(<TagList tags="" />);
    expect(screen.queryByTestId('tag-list')).toBeNull();
  });

  it('draws a tag written twice twice, with no key of its words', () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    render(<TagList tags="sales,sales" />);
    expect(screen.getAllByRole('listitem').map((item) => item.textContent)).toEqual(['sales', 'sales']);
    expect(error.mock.calls.flat().join(' ')).not.toMatch(/same key/);
    error.mockRestore();
  });

  it('offers its views as line tabs and, for a phone, as a select', () => {
    function Views() {
      const [view, setView] = useState<'a' | 'b'>('a');
      return (
        <>
          <ScreenTabs label="Views" tabs={[{ value: 'a', label: 'Calls' }, { value: 'b', label: 'Totals', count: '3' }]} value={view} onChange={setView} testId="views" />
          <p data-testid="shown">{view}</p>
        </>
      );
    }
    render(<Views />);
    expect(screen.getByTestId('views-select')).toBeTruthy();
    expect(screen.getByRole('tab', { name: /^Totals\s*3$/ })).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: /^Totals/ }));
    expect(screen.getByTestId('shown').textContent).toBe('b');
  });

  it('lets the arguments of a call be copied', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
    render(
      <TooltipProvider>
        <CallDialog
          example={{ nl_query: 'Sold?', tool: 'inventory_lookup', arguments: { a: 1 }, tags: 'x', source: 'agent', path: 'p' }}
          onClose={() => {}}
        />
      </TooltipProvider>,
    );
    fireEvent.click(await screen.findByRole('button', { name: 'Copy the arguments' }));
    expect(writeText).toHaveBeenCalledWith(JSON.stringify({ a: 1 }, null, 2));
  });
});
