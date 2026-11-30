import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { MemoryScreen, factsByAbout } from './agent-memory';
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

let at = '';
function Where() {
  const location = useLocation();
  at = `${location.pathname}${location.search}`;
  return null;
}

function memory(path = '/agent/memory') {
  return renderAgent(
    <>
      <MemoryScreen />
      <Where />
    </>,
    path,
  );
}

/** Pick `label` in the select whose trigger has `testId`, as a pointer does. */
async function choose(testId: string, label: RegExp) {
  const trigger = screen.getByTestId(testId);
  fireEvent.pointerDown(trigger, { pointerType: 'mouse', button: 0 });
  fireEvent.mouseDown(trigger, { button: 0 });
  fireEvent.click(trigger);
  const option = await screen.findByRole('option', { name: label });
  fireEvent.pointerDown(option, { pointerType: 'mouse', button: 0 });
  fireEvent.mouseDown(option, { button: 0 });
  fireEvent.pointerUp(option, { pointerType: 'mouse', button: 0 });
  fireEvent.mouseUp(option, { button: 0 });
  fireEvent.click(option);
}

const FACTS = [
  { about: 'customer 42', topic: 'payment', fact: 'pays by bank transfer', since: '2026-11-29T10:00:00Z' },
  { about: 'supplier Acme', topic: 'delivery', fact: 'delivers on Tuesdays', since: '2026-11-20T10:00:00Z' },
  { about: 'customer 42', topic: 'contact', fact: 'prefers email', since: '2026-11-25T10:00:00Z' },
];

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
    // With facts but no pair, the screen does not say nothing was stored.
    expect(await screen.findByTestId('memory-no-pairs')).toBeTruthy();
    expect(screen.queryByTestId('memory-empty')).toBeNull();
    fireEvent.click(await screen.findByRole('tab', { name: /^Facts\s*1$/ }));
    const list = await screen.findByTestId('memory-facts');
    expect(within(list).getByText('pays by bank transfer')).toBeTruthy();
    expect(within(list).getByText('customer 42')).toBeTruthy();
    expect(within(list).getByText('payment')).toBeTruthy();
    // The reader's day, never an ISO date cut to ten characters.
    expect(list.textContent).toContain(`since ${formatWhen(fact.since, 'date')}`);
    expect(screen.getByTestId('memory-fact-count').textContent).toBe('1');
    expect(callsOf(sent, 'recall_facts')[0]?.arguments).toEqual({ limit: 100 });
  });

  it('says "100+" facts when recall_facts answered as many as it may, not that there are 100', async () => {
    const facts = Array.from({ length: 100 }, (_, index) => ({ about: `customer ${index}`, topic: 't', fact: 'f', since: null }));
    stubMcp({
      tools: [...STORING, 'remember_fact', 'recall_facts'],
      calls: { list_stored_queries: () => ok({ queries: [PAIR] }), recall_facts: () => ok({ facts }) },
    });
    renderAgent(<MemoryScreen />);
    expect(await screen.findByRole('tab', { name: /^Facts\s*100\+$/ })).toBeTruthy();
  });

  it('asks for no facts when the role is not given them', async () => {
    const { sent } = stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    renderAgent(<MemoryScreen />);
    await screen.findByTestId('memory-list');
    expect(callsOf(sent, 'recall_facts')).toEqual([]);
    // One kind of memory: no tabs.
    expect(screen.queryByRole('tab', { name: /^Facts/ })).toBeNull();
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

  it('opens a pair in the inspector with the one button every list uses, at an address of its own', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    memory();
    const list = await screen.findByTestId('memory-list');
    expect(within(list).getByTestId('tag-list')).toBeTruthy();
    const show = within(list).getByRole('button', { name: `Show the call for: ${PAIR.nl_query}` });
    expect(show.querySelector('svg')?.getAttribute('class')).toContain('lucide-code');
    fireEvent.click(show);
    const inspector = await screen.findByTestId('memory-inspector');
    expect(at).toBe('/agent/memory?memory=stored_queries%2F1');
    expect(screen.queryByTestId('call-dialog')).toBeNull();
    expect(within(inspector).getByTestId('memory-question').textContent).toBe(PAIR.nl_query);
    expect(inspector.textContent).toContain('"_gt": 100');
    expect(within(inspector).getByRole('button', { name: 'Copy the arguments' })).toBeTruthy();
    expect(within(inspector).getByRole('button', { name: 'Copy memory id' })).toBeTruthy();
    // Its order: the words, the tool, the arguments, then the tags and the id.
    const text = inspector.textContent ?? '';
    const order = [PAIR.nl_query, 'inventory_lookup', '"_gt": 100', 'Tags', 'Id'].map((part) => text.indexOf(part));
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    // No Knowledge try and no journal for this role: no ways on.
    expect(within(inspector).queryByTestId('memory-try')).toBeNull();
    expect(within(inspector).queryByTestId('memory-calls')).toBeNull();
  });

  it('opens a linked pair directly, with the ways on the role has', async () => {
    stubMcp({
      tools: [...STORING, 'recall_queries', 'list_calls'],
      calls: { list_stored_queries: () => ok({ queries: [PAIR] }) },
    });
    memory('/agent/memory?memory=stored_queries%2F1');
    const inspector = await screen.findByTestId('memory-inspector');
    await waitFor(() => expect(within(inspector).getByTestId('memory-question').textContent).toBe(PAIR.nl_query));
    expect(within(inspector).getByTestId('memory-try').getAttribute('href')).toBe(
      '/agent/knowledge?try=Which+pets+cost+more+than+100+dollars%3F',
    );
    expect(within(inspector).getByTestId('memory-calls').getAttribute('href')).toBe('/agent/calls?tool=inventory_lookup');
    fireEvent.click(within(inspector).getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(at).toBe('/agent/memory'));
  });

  it('says a linked pair is no longer kept', async () => {
    stubMcp({ tools: STORING, calls: { list_stored_queries: () => ok({ queries: [PAIR] }) } });
    memory('/agent/memory?memory=stored_queries%2F9');
    const inspector = await screen.findByTestId('memory-inspector');
    await waitFor(() => expect(inspector.textContent).toMatch(/no longer keeps this question/));
  });

  it('keeps questions and facts in one list with a tab each, and one search over both', async () => {
    stubMcp({
      tools: [...STORING, 'remember_fact', 'recall_facts'],
      calls: { list_stored_queries: () => ok({ queries: [PAIR] }), recall_facts: () => ok({ facts: FACTS }) },
    });
    memory();
    await screen.findByTestId('memory-list');
    await waitFor(() => expect(screen.getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['Questions1', 'Facts3']));
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search memory' }), { target: { value: 'customer' } });
    // No question mentions a customer…
    expect(await screen.findByTestId('memory-no-match')).toBeTruthy();
    fireEvent.click(screen.getByRole('tab', { name: /^Facts/ }));
    await waitFor(() => expect(at).toBe('/agent/memory?view=facts'));
    // …the same words find the facts about one.
    const groups = await screen.findAllByTestId('memory-fact-group');
    expect(groups.map((group) => group.getAttribute('aria-label'))).toEqual(['customer 42']);
  });

  it('groups the facts by what they are about, and asks for one subject by itself', async () => {
    const { sent } = stubMcp({
      tools: [...STORING, 'remember_fact', 'recall_facts'],
      calls: {
        list_stored_queries: () => ok({ queries: [] }),
        recall_facts: (args) => ok({ facts: args.about ? FACTS.filter((fact) => fact.about === args.about) : FACTS }),
      },
    });
    memory('/agent/memory?view=facts');
    const groups = await screen.findAllByTestId('memory-fact-group');
    expect(groups.map((group) => group.getAttribute('aria-label'))).toEqual(['customer 42', 'supplier Acme']);
    expect(within(groups[0]!).getAllByRole('listitem').map((item) => item.textContent?.split('since')[0])).toEqual([
      'paymentpays by bank transfer',
      'contactprefers email',
    ]);
    const chips = screen.getByTestId('memory-about');
    expect(within(chips).getAllByRole('button').map((chip) => chip.textContent)).toEqual([
      'Everything3',
      'customer 422',
      'supplier Acme1',
    ]);

    fireEvent.click(within(chips).getByRole('button', { name: /^supplier Acme/ }));
    await waitFor(() => expect(at).toBe('/agent/memory?view=facts&about=supplier+Acme'));
    await waitFor(() =>
      expect(screen.getAllByTestId('memory-fact-group').map((group) => group.getAttribute('aria-label'))).toEqual(['supplier Acme']),
    );
    expect(callsOf(sent, 'recall_facts').map((call) => call.arguments)).toEqual([{ limit: 100 }, { about: 'supplier Acme', limit: 100 }]);
    expect(within(chips).getByRole('button', { name: /^supplier Acme/ })).toHaveAttribute('aria-pressed', 'true');

    fireEvent.click(within(chips).getByRole('button', { name: /^Everything/ }));
    await waitFor(() => expect(at).toBe('/agent/memory?view=facts'));
    await waitFor(() => expect(screen.getAllByTestId('memory-fact-group')).toHaveLength(2));
  });

  it('groups facts in the order the engine gave them', () => {
    expect(factsByAbout(FACTS).map((group) => [group.about, group.facts.length])).toEqual([
      ['customer 42', 2],
      ['supplier Acme', 1],
    ]);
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
    await screen.findByTestId('memory-list');
    await choose('memory-tool', /^order_lookup/);
    await waitFor(() => expect(within(screen.getByTestId('memory-list')).queryByText(PAIR.nl_query)).toBeNull());

    queries = [PAIR];
    act(() => bus.refreshAll());
    await waitFor(() => expect(within(screen.getByTestId('memory-list')).getByText(PAIR.nl_query)).toBeTruthy());
    expect(screen.queryByTestId('memory-no-match')).toBeNull();
    expect(screen.getByTestId('memory-tool').textContent).toContain('All tools');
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
