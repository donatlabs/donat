import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { MemoryScreen } from './agent-memory';
import { formatWhen } from './format';
import { RefreshProvider, createRefreshBus } from './refresh';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Memory screen: the pairs the signed-in person's own agent stored, read
 * through `list_stored_queries` narrowed to `agent`. It writes nothing — there
 * is no tool to forget a pair — and says where forgetting is done instead.
 */

const STORING = ['get_instructions', 'list_stored_queries', 'describe_schema', 'store_query'];

const PAIR = {
  nl_query: 'Which pets cost more than 100 dollars?',
  tool: 'inventory_lookup',
  arguments: { columns: ['id', 'name', 'price'], where: { price: { _gt: 100 } } },
  tags: 'inventory,prices',
  source: 'agent',
  path: 'stored_queries/1',
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('MemoryScreen', () => {
  it('shows a loading state until the engine answers', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => 'pending' } });
    renderAgent(<MemoryScreen />);
    // The read-only note is up at once; the list waits.
    await screen.findByText('Forgetting is done from the command line');
    expect(screen.getByTestId('memory-count').textContent).toBe('–');
  });

  it('is not offered to a role whose agent cannot store', async () => {
    const { sent } = stubMcp({ tools: ['get_instructions', 'list_stored_queries'] });
    renderAgent(<MemoryScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(callsOf(sent, 'list_stored_queries')).toEqual([]);
  });

  it('lists what the person’s agent stored: the question, the tool, its arguments and tags', async () => {
    const { sent } = stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);

    const list = await screen.findByTestId('memory-list');
    expect(within(list).getByText(PAIR.nl_query)).toBeTruthy();
    expect(within(list).getByText('inventory_lookup')).toBeTruthy();
    expect(within(list).getByText('prices')).toBeTruthy();
    expect(list.textContent).toContain('{"price":{"_gt":100}}');
    expect(screen.getByTestId('memory-count').textContent).toBe('1');
    expect(callsOf(sent, 'list_stored_queries')[0]?.arguments).toEqual({ source: 'agent' });
  });

  it('offers no control that would forget a pair: forgetting is the operator’s command', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);
    await screen.findByTestId('memory-list');

    expect(screen.queryByRole('button', { name: /forget|delete|remove/i })).toBeNull();
    expect(screen.getByRole('note').textContent).toContain('donat memory forget');
  });

  it('shows only what an agent stored, whatever else an engine answers', async () => {
    stubMcp({
      tools: STORING,
      calls: {
        list_stored_queries: () =>
          ok({ queries: [PAIR, { ...PAIR, nl_query: 'A hand-written one', source: 'analyst', path: 'knowledge/examples/x.md' }] }),
      },
    });
    renderAgent(<MemoryScreen />);
    const list = await screen.findByTestId('memory-list');
    expect(within(list).queryByText('A hand-written one')).toBeNull();
  });

  it('says the agent has stored nothing yet, and where to look instead', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [] }) } });
    renderAgent(<MemoryScreen />);
    const empty = await screen.findByTestId('memory-empty');
    expect(empty.textContent).toMatch(/your agent has stored nothing yet/i);
    expect(within(empty).getByRole('link', { name: /see what it is given first/i }).getAttribute('href')).toBe(
      '/agent/knowledge',
    );
  });

  it('lists the facts the person’s agent remembered, when the role is given them', async () => {
    const fact = { about: 'customer 42', topic: 'payment', fact: 'pays by bank transfer', since: '2026-11-29T10:00:00Z' };
    const { sent } = stubMcp({
      tools: [...STORING, 'remember_fact', 'recall_facts'],
      calls: { list_stored_queries: () => ok({ queries: [] }), recall_facts: () => ok({ facts: [fact] }) },
    });
    renderAgent(<MemoryScreen />);
    const list = await screen.findByTestId('memory-facts');
    expect(within(list).getByText('pays by bank transfer')).toBeTruthy();
    expect(within(list).getByText('customer 42')).toBeTruthy();
    expect(within(list).getByText('payment')).toBeTruthy();
    // The reader's day, never an ISO date cut to ten characters.
    expect(list.textContent).toContain(`since ${formatWhen(fact.since, 'date')}`);
    expect(screen.getByTestId('memory-fact-count').textContent).toBe('1');
    // With facts but no pair, the screen does not say nothing was stored.
    expect(screen.getByTestId('memory-no-pairs')).toBeTruthy();
    expect(screen.queryByTestId('memory-empty')).toBeNull();
    expect(callsOf(sent, 'recall_facts')[0]?.arguments).toEqual({ limit: 100 });
  });

  it('asks for no facts when the role is not given them', async () => {
    const { sent } = stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);
    await screen.findByTestId('memory-list');
    expect(callsOf(sent, 'recall_facts')).toEqual([]);
    expect(screen.queryByText('Facts your agent remembers')).toBeNull();
  });

  it('opens how memory is kept in a sheet, for a screen too narrow for the column', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);
    await screen.findByTestId('memory-list');
    // The column itself is hidden below lg, never stacked under the lists.
    expect(screen.getByTestId('memory-settings').className).toContain('max-lg:hidden');
    fireEvent.click(screen.getByTestId('memory-settings-open'));
    const sheet = await screen.findByTestId('memory-settings-sheet');
    expect(sheet.textContent).toContain('Proven on every read');
    expect(sheet.textContent).toContain('Stored1');
  });

  it('shows a pair’s call with the one button every list uses, and its tags as a tag list', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);
    const list = await screen.findByTestId('memory-list');
    expect(within(list).getByTestId('tag-list')).toBeTruthy();
    const show = within(list).getByRole('button', { name: `Show the call for: ${PAIR.nl_query}` });
    expect(show.querySelector('svg')?.getAttribute('class')).toContain('lucide-code');
    fireEvent.click(show);
    expect(await screen.findByTestId('call-dialog')).toBeTruthy();
  });

  it('says nothing matches a search, and clears it', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);
    await screen.findByTestId('memory-list');
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search memory' }), { target: { value: 'zebra' } });
    const empty = await screen.findByTestId('memory-no-match');
    fireEvent.click(within(empty).getByRole('button', { name: 'Clear filters' }));
    expect(await screen.findByTestId('memory-list')).toBeTruthy();
  });

  /** Regression: the screen said "Nothing stored matches" with no tab chosen. */
  it('shows every pair again when a refresh leaves none of the tool it was filtered to', async () => {
    const other = { ...PAIR, tool: 'order_lookup', nl_query: 'Which orders shipped today?', path: 'stored_queries/2' };
    let queries = [PAIR, other];
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries }) } });
    const bus = createRefreshBus();
    renderAgent(
      <RefreshProvider bus={bus}>
        <MemoryScreen />
      </RefreshProvider>,
    );
    fireEvent.click(await screen.findByRole('tab', { name: /^order_lookup/ }));
    await waitFor(() => expect(within(screen.getByTestId('memory-list')).queryByText(PAIR.nl_query)).toBeNull());

    queries = [PAIR];
    act(() => bus.refreshAll());
    await waitFor(() => expect(screen.queryByRole('tab', { name: /^order_lookup/ })).toBeNull());
    expect(screen.queryByTestId('memory-no-match')).toBeNull();
    expect(within(screen.getByTestId('memory-list')).getByText(PAIR.nl_query)).toBeTruthy();
    expect(screen.getByRole('tab', { name: /^All/ })).toHaveAttribute('aria-selected', 'true');
  });

  it('says what the engine said when it refuses', async () => {
    stubMcp({
      tools: STORING,
      calls: { list_stored_queries: () => refuse('list_stored_queries needs to know who is asking') },
    });
    renderAgent(<MemoryScreen />);
    expect((await screen.findByRole('alert')).textContent).toContain('needs to know who is asking');
  });
});
