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
  screenAt,
  useAgentTools,
  useToolCall,
} from './agent';
import { callsOf, ok, renderAgent, stubMcp } from '../test-mcp';
import { Page, PageHeader } from './page';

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
      ['Overview', '/agent'],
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
    expect(screen.getAllByRole('link').map((link) => link.textContent)).toEqual(['Overview', 'Approvals']);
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
    expect(screen.getAllByRole('link').map((link) => link.textContent)).toEqual(['Overview', 'Approvals']);
  });
});


describe('the overview in the nav', () => {
  it('is offered only for the tools behind its cards', () => {
    const overview = AGENT_SCREENS[0]!;
    expect(overview.key).toBe('overview');
    expect(offers(overview, new Set(['query_cube', 'list_cubes', 'describe_cube']))).toBe(false);
    expect(offers(overview, new Set(['describe_upstreams']))).toBe(false);
    expect(offers(overview, new Set(['list_calls']))).toBe(false);
    expect(offers(overview, new Set(['call_totals']))).toBe(true);
    expect(offers(overview, new Set(['list_pending_calls']))).toBe(true);
    expect(offers(overview, new Set(['list_stored_queries']))).toBe(true);
  });

  it('finds the screen a path is on by its most specific path', () => {
    expect(screenAt(AGENT_SCREENS, '/agent')?.key).toBe('overview');
    expect(screenAt(AGENT_SCREENS, '/agent/approvals')?.key).toBe('approvals');
    expect(screenAt(AGENT_SCREENS, '/agent/calls/x')?.key).toBe('journal');
    expect(screenAt(AGENT_SCREENS, '/agents')).toBeUndefined();
    expect(screenAt(AGENT_SCREENS, '/users')).toBeUndefined();
  });

  it('marks only the screen being looked at, never the overview above it', async () => {
    stubMcp({ tools: ['list_pending_calls', 'approve_call', 'list_my_calls'], calls: { list_pending_calls: () => ok({ calls: [], next: null }) } });
    renderAgent(
      <SidebarProvider>
        <AgentNav />
      </SidebarProvider>,
      '/agent/approvals',
    );
    await screen.findByTestId('agent-nav');
    const current = screen.getAllByRole('link').filter((link) => link.getAttribute('aria-current') === 'page');
    expect(current.map((link) => link.textContent)).toEqual(['Approvals']);
  });
});

describe('what waits, said on the other agent screens', () => {
  const WAITING = { id: 'w', tool: 'mark_pet_sold', arguments: {} };

  function gateBesideNav(screenKey: 'knowledge' | 'approvals') {
    return renderAgent(
      <SidebarProvider>
        <AgentNav />
        <AgentGate screen={screenKey} title="Screen" description="A screen." testId="gate">
          {() => (
            <Page>
              <PageHeader title="Screen" />
              <p>the screen</p>
            </Page>
          )}
        </AgentGate>
      </SidebarProvider>,
    );
  }

  it('says under the header how many calls wait, with a way to them, asking nothing more than the nav', async () => {
    const { sent } = stubMcp({
      tools: ['list_pending_calls', 'approve_call', 'get_instructions'],
      calls: { list_pending_calls: () => ok({ calls: [WAITING, { ...WAITING, id: 'x' }], next: null }) },
    });
    gateBesideNav('knowledge');
    const banner = await screen.findByTestId('pending-banner');
    expect(banner.textContent).toContain('2 calls wait for your approval.');
    expect(within(banner).getByRole('link', { name: 'Review' }).getAttribute('href')).toBe('/agent/approvals');
    // Right under the header.
    expect(banner.previousElementSibling?.tagName).toBe('HEADER');
    expect(callsOf(sent, 'list_pending_calls')).toHaveLength(1);
  });

  it('says one call in the singular, and more than a page with a plus', async () => {
    let calls = [WAITING];
    let next: string | null = null;
    stubMcp({
      tools: ['list_pending_calls', 'approve_call', 'get_instructions'],
      calls: { list_pending_calls: () => ok({ calls, next }) },
    });
    gateBesideNav('knowledge');
    expect((await screen.findByTestId('pending-banner')).textContent).toContain('1 call waits for your approval.');
    calls = [WAITING, { ...WAITING, id: 'x' }];
    next = 'more';
    act(() => announcePendingChange());
    await waitFor(() => expect(screen.getByTestId('pending-banner').textContent).toContain('2+ calls wait'));
    calls = [];
    next = null;
    act(() => announcePendingChange());
    await waitFor(() => expect(screen.queryByTestId('pending-banner')).toBeNull());
  });

  it('is not said on Approvals itself, nor to a role that decides nothing', async () => {
    stubMcp({
      tools: ['list_pending_calls', 'approve_call', 'list_my_calls'],
      calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) },
    });
    gateBesideNav('approvals');
    await screen.findByTestId('agent-nav-pending');
    expect(screen.queryByTestId('pending-banner')).toBeNull();
  });

  it('draws nothing on a screen of a role that is not an approver', async () => {
    const { sent } = stubMcp({ tools: ['get_instructions'], calls: {} });
    gateBesideNav('knowledge');
    await screen.findByText('the screen');
    expect(screen.queryByTestId('pending-banner')).toBeNull();
    expect(callsOf(sent, 'list_pending_calls')).toEqual([]);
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

  it('says where an example came from, whole, with its file to copy and the ways on from it', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
    render(
      <TooltipProvider>
        <CallDialog
          example={{
            nl_query: 'Sold?',
            tool: 'inventory_lookup',
            arguments: { a: 1 },
            tags: 'x',
            notes: 'Only sold pets.',
            source: 'analyst',
            path: 'knowledge/examples/sold.md',
          }}
          onClose={() => {}}
          actions={<a href="/agent/calls?tool=inventory_lookup">Calls of this tool</a>}
          link="/agent/knowledge?example=knowledge%2Fexamples%2Fsold.md"
        />
      </TooltipProvider>,
    );
    const dialog = await screen.findByTestId('call-dialog');
    expect(within(dialog).getByTestId('call-dialog-source').textContent).toBe('analyst');
    expect(within(dialog).getByTestId('call-dialog-path').textContent).toBe('knowledge/examples/sold.md');
    expect(dialog.textContent).toContain('Only sold pets.');
    expect(within(dialog).getByRole('link', { name: 'Calls of this tool' })).toBeTruthy();
    fireEvent.click(within(dialog).getByRole('button', { name: 'Copy file path' }));
    expect(writeText).toHaveBeenCalledWith('knowledge/examples/sold.md');
    fireEvent.click(within(dialog).getByTestId('copy-link'));
    await waitFor(() =>
      expect(writeText).toHaveBeenLastCalledWith(`${window.location.origin}/agent/knowledge?example=knowledge%2Fexamples%2Fsold.md`),
    );
  });
});
