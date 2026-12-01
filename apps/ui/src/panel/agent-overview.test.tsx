import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { SidebarProvider } from '@/components/ui/sidebar';
import { AgentNav } from './agent';
import { OverviewScreen, perDay } from './agent-overview';
import { utcDays } from './stacked-bars';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The agent overview: one card per tool the role is published, each a way
 * into its screen, and no more calls than its cards need.
 */

let at = '';
function Location() {
  const location = useLocation();
  at = `${location.pathname}${location.search}`;
  return null;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

const MANAGER = [
  'call_totals',
  'list_calls',
  'describe_journal',
  'unanswered_totals',
  'list_unanswered',
  'list_pending_calls',
  'approve_call',
  'reject_call',
];

const today = new Date().toISOString().split('T')[0]!;

const answers = {
  call_totals: (args: Record<string, unknown>) =>
    (args.by as string[])[0] === 'day'
      ? ok({
          totals: [
            { day: today, calls: 12, ok: 9, refused: 2, error: 1, average_ms: 40 },
          ],
          next: null,
        })
      : ok({
          totals: [
            { tool: 'inventory_lookup', calls: 8, ok: 8, refused: 0, error: 0, average_ms: 30 },
            { tool: 'mark_pet_sold', calls: 4, ok: 1, refused: 2, error: 1, average_ms: 60 },
          ],
          next: null,
        }),
  unanswered_totals: () =>
    ok({
      totals: [
        { reason: 'no_data', questions: 3 },
        { reason: 'no_knowledge', questions: 1 },
      ],
      next: null,
    }),
  list_unanswered: () =>
    ok({
      questions: [
        {
          id: 'q1',
          asked_at: new Date().toISOString(),
          question: 'Which supplier is cheapest for cat food?',
          reason: 'no_data',
          tried: [],
          role: 'staff',
          subject: 's',
        },
      ],
      next: null,
    }),
  list_pending_calls: () => ok({ calls: [{ id: 'w' }, { id: 'x' }], next: null }),
};

/** The overview, with the sidebar beside it as the shell draws them. */
function overview(path = '/agent') {
  return renderAgent(
    <SidebarProvider>
      <AgentNav />
      <OverviewScreen />
      <Location />
    </SidebarProvider>,
    path,
  );
}

const tiles = () => within(screen.getByTestId('overview-tiles')).getAllByTestId('overview-tile');

describe('OverviewScreen', () => {
  it('shows how to connect an assistant in its place until one is connected, and the overview when asked', async () => {
    const { sent } = stubMcp({ tools: MANAGER, calls: answers });
    const mcp = globalThis.fetch;
    const reply = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
    vi.stubGlobal(
      'fetch',
      vi.fn<typeof fetch>(async (input, init) => {
        const url = String(input);
        if (url.endsWith('/.well-known/oauth-protected-resource/mcp')) return reply({ resource: 'https://app.example.com/mcp' });
        if (url.endsWith('/auth/applications')) return reply({ applications: [] });
        return mcp(input, init);
      }),
    );
    overview();
    await screen.findByTestId('connect-your-agent');
    expect(screen.queryByTestId('overview-tiles')).toBeNull();
    // The overview was never drawn first: none of its figures was asked for.
    const figures = ['call_totals', 'unanswered_totals', 'list_unanswered', 'list_my_calls'];
    expect(sent.filter((call) => figures.includes(call.name ?? ''))).toEqual([]);
    fireEvent.click(screen.getByTestId('connect-skip'));
    await waitFor(() => expect(tiles()[1]!.textContent).toContain('12'));
  });

  it('counts what an operator needs at a glance, each figure a link to where it comes from', async () => {
    stubMcp({ tools: MANAGER, calls: answers });
    overview();
    await waitFor(() => expect(tiles()[1]!.textContent).toContain('12'));
    expect(tiles().map((tile) => tile.getAttribute('href'))).toEqual([
      '/agent/approvals',
      '/agent/calls?view=totals&range=7d',
      '/agent/unanswered?range=7d',
    ]);
    await waitFor(() => expect(tiles()[0]!.textContent).toMatch(/^Waiting for you2/));
    expect(tiles()[1]!.textContent).toBe('Calls122 refused · 1 failed');
    // Only the failures are red, and only because there are some.
    expect(screen.getByTestId('overview-calls-failed').className).toContain('text-destructive');
    expect(screen.getByTestId('overview-calls-refused').className).not.toContain('text-destructive');
    await waitFor(() => expect(tiles()[2]!.textContent).toBe('Unanswered4Most: No data'));
  });

  it('says under its header that calls wait, through the shared banner', async () => {
    stubMcp({ tools: MANAGER, calls: answers });
    overview();
    const banner = await screen.findByTestId('pending-banner');
    expect(banner.textContent).toContain('2 calls wait for your approval.');
  });

  it('asks the engine only what its cards need, and the waiting count once with the nav', async () => {
    const { sent } = stubMcp({ tools: MANAGER, calls: answers });
    overview();
    await screen.findByTestId('overview-unanswered-list');
    await waitFor(() => expect(tiles()[2]!.textContent).toContain('4'));
    const asked = sent.filter((call) => call.method === 'tools/call').map((call) => call.name);
    expect(asked.sort()).toEqual(['call_totals', 'call_totals', 'list_pending_calls', 'list_unanswered', 'unanswered_totals']);
    expect(callsOf(sent, 'call_totals').map((call) => call.arguments?.by)).toEqual([['day'], ['tool']]);
    expect(callsOf(sent, 'call_totals')[1]?.arguments?.limit).toBe(8);
    expect(callsOf(sent, 'list_unanswered')[0]?.arguments?.limit).toBe(5);
  });

  it('says "0 failed" in the muted colour: red is for a count above nothing', async () => {
    stubMcp({
      tools: MANAGER,
      calls: {
        ...answers,
        call_totals: (args: Record<string, unknown>) =>
          (args.by as string[])[0] === 'day'
            ? ok({ totals: [{ day: today, calls: 29, ok: 29, refused: 0, error: 0, average_ms: 40 }], next: null })
            : answers.call_totals(args),
      },
    });
    overview();
    await waitFor(() => expect(tiles()[1]!.textContent).toContain('0 failed'));
    expect(screen.getByTestId('overview-calls-failed').className).not.toContain('text-destructive');
    expect(screen.getByTestId('overview-calls-failed').closest('[class*="text-destructive"]')).toBeNull();
  });

  it('draws the calls per day, stacked by how they ended', async () => {
    stubMcp({ tools: MANAGER, calls: answers });
    overview();
    const chart = await screen.findByTestId('overview-chart');
    await waitFor(() => expect(within(chart).getByRole('group', { name: 'Show series' }).textContent).toBe('Answered9Refused2Failed1'));
  });

  it('lists the most used tools, each a link to its calls', async () => {
    stubMcp({ tools: MANAGER, calls: answers });
    overview();
    const card = await screen.findByTestId('overview-tools');
    const link = await within(card).findByRole('link', { name: 'Calls of inventory_lookup' });
    expect(link.getAttribute('href')).toBe('/agent/calls?tool=inventory_lookup&range=7d');
    expect(card.textContent).toContain('67%');
  });

  it('lists the latest unanswered questions, each opening its question', async () => {
    stubMcp({ tools: MANAGER, calls: answers });
    overview();
    const list = await screen.findByTestId('overview-unanswered-list');
    const link = within(list).getByRole('link', { name: /cheapest for cat food/ });
    expect(link.getAttribute('href')).toBe('/agent/unanswered?range=7d&question=q1');
    expect(link.textContent).toContain('No data');
    // The Unanswered screen's badge for the reason, its icon with it (`unanswered-reasons.ts`).
    expect(link.querySelector('[data-slot="badge"] svg.lucide-database')).not.toBeNull();
  });

  it('asks every card again for another window, kept in the URL', async () => {
    const { sent } = stubMcp({ tools: MANAGER, calls: answers });
    overview('/agent?range=30d');
    await screen.findByTestId('overview-unanswered-list');
    const asked = callsOf(sent, 'call_totals')[0]!.arguments!;
    const span = new Date(asked.to as string).getTime() - new Date(asked.from as string).getTime();
    expect(span).toBe(30 * 86_400_000);
    // Everything kept is not offered: one count per day answers a window whole only up to the engine's ceiling.
    fireEvent.click(screen.getByTestId('overview-range'));
    expect(await screen.findByRole('option', { name: 'Last 90 days' })).toBeTruthy();
    expect(screen.queryByRole('option', { name: 'Everything kept' })).toBeNull();
  });

  it('draws only the cards whose tools the role has: an approver sees what waits', async () => {
    const { sent } = stubMcp({ tools: ['list_pending_calls', 'approve_call'], calls: answers });
    overview();
    await waitFor(() => expect(tiles()).toHaveLength(1));
    expect(tiles()[0]!.textContent).toMatch(/^Waiting for you/);
    expect(screen.queryByTestId('overview-chart')).toBeNull();
    expect(screen.queryByTestId('overview-tools')).toBeNull();
    expect(screen.queryByTestId('overview-unanswered')).toBeNull();
    expect(screen.queryByTestId('overview-knowledge')).toBeNull();
    // No window to choose when nothing is counted over one.
    expect(screen.queryByTestId('overview-range')).toBeNull();
    expect(sent.filter((call) => call.method === 'tools/call').map((call) => call.name)).toEqual(['list_pending_calls']);
  });

  it('counts the person’s own requests that still wait', async () => {
    const { sent } = stubMcp({
      tools: ['list_my_calls', 'mark_pet_sold'],
      calls: { list_my_calls: () => ok({ calls: [{ id: 'a' }, { id: 'b' }] }) },
    });
    overview();
    await waitFor(() => expect(tiles()[0]!.textContent).toBe('Your requests2Waiting for somebody else'));
    expect(tiles()[0]!.getAttribute('href')).toBe('/agent/approvals?view=mine');
    expect(callsOf(sent, 'list_my_calls')[0]?.arguments).toEqual({ status: 'pending', limit: 100 });
  });

  it('says "100+" facts at the cap of what recall_facts answers, never the cap as a total', async () => {
    const facts = Array.from({ length: 100 }, (_, index) => ({ about: `customer ${index}`, topic: 't', fact: 'f', since: null }));
    stubMcp({ tools: ['recall_facts', 'remember_fact'], calls: { recall_facts: () => ok({ facts }) } });
    overview();
    const card = await screen.findByTestId('overview-knowledge');
    await waitFor(() => expect(within(card).getByTestId('overview-figure-facts').textContent).toBe('100+'));
  });

  it('shows an analyst what the agent is given and has kept, and a question to try', async () => {
    stubMcp({
      tools: ['get_instructions', 'list_stored_queries', 'store_query', 'list_skills', 'recall_facts', 'recall_queries'],
      calls: {
        get_instructions: () => ok({ instructions: '## rules/a.md\n\nOne.\n\n## rules/b.md\n\nTwo.\n' }),
        list_stored_queries: () =>
          ok({
            queries: [
              { nl_query: 'q', tool: 't', arguments: {}, tags: '', source: 'analyst', path: 'a' },
              { nl_query: 'r', tool: 't', arguments: {}, tags: '', source: 'agent', path: 'b' },
              { nl_query: 's', tool: 't', arguments: {}, tags: '', source: 'agent', path: 'c' },
            ],
          }),
        list_skills: () => ok({ skills: [{ uri: 'skill://x/SKILL.md', name: 'x', description: '', files: 1, bytes: 1 }] }),
        recall_facts: () => ok({ facts: [] }),
      },
    });
    overview();
    const card = await screen.findByTestId('overview-knowledge');
    await waitFor(() => expect(within(card).getByTestId('overview-figure-rules').textContent).toBe('2'));
    expect(within(card).getByTestId('overview-figure-examples').textContent).toBe('1');
    expect(within(card).getByTestId('overview-figure-skills').textContent).toBe('1');
    expect(within(card).getByTestId('overview-figure-stored').textContent).toBe('2');
    expect(within(card).getByTestId('overview-figure-facts').textContent).toBe('0');
    expect(within(card).getByRole('link', { name: '2 rules' }).getAttribute('href')).toBe('/agent/knowledge?view=rules');
    // No calls, no counts over time: no chart, no tiles.
    expect(screen.queryByTestId('overview-chart')).toBeNull();
    expect(screen.queryByTestId('overview-tiles')).toBeNull();

    const tryCard = screen.getByTestId('overview-try');
    fireEvent.change(within(tryCard).getByRole('textbox', { name: 'A question to try' }), {
      target: { value: 'Which pets were sold?' },
    });
    fireEvent.click(within(tryCard).getByRole('button', { name: 'Try' }));
    await waitFor(() => expect(at).toBe('/agent/knowledge?try=Which+pets+were+sold%3F'));
  });

  it('charts unanswered questions per day for a role that counts those and no calls', async () => {
    const { sent } = stubMcp({
      tools: ['unanswered_totals', 'list_unanswered'],
      calls: {
        ...answers,
        unanswered_totals: () => ok({ totals: [{ day: today, reason: 'no_data', questions: 3 }], next: null }),
      },
    });
    overview();
    const chart = await screen.findByTestId('overview-chart');
    expect(chart.textContent).toContain('Unanswered per day');
    await waitFor(() => expect(within(chart).getByRole('group', { name: 'Show series' }).textContent).toContain('No data3'));
    expect(callsOf(sent, 'unanswered_totals')).toHaveLength(1);
    expect(callsOf(sent, 'unanswered_totals')[0]?.arguments?.by).toEqual(['day', 'reason']);
    await waitFor(() => expect(tiles()[0]!.textContent).toBe('Unanswered3Most: No data'));
  });

  it('says what to do first when nothing was called in the window', async () => {
    stubMcp({
      tools: ['call_totals', 'list_calls', 'get_instructions'],
      calls: {
        call_totals: () => ok({ totals: [], next: null }),
        get_instructions: () => ok({ instructions: '' }),
      },
    });
    overview();
    const first = await screen.findByTestId('overview-first-run');
    expect(first.textContent).toContain('Connect an MCP client');
    expect(within(first).getByRole('link', { name: 'Open See what agents are given' }).getAttribute('href')).toBe('/agent/knowledge');
    expect(within(first).getByRole('link', { name: 'Open Read the calls' }).getAttribute('href')).toBe('/agent/calls');
  });

  it('says what the engine said when a count fails, and the other cards still show', async () => {
    stubMcp({
      tools: MANAGER,
      calls: { ...answers, call_totals: () => refuse('the journal could not be read') },
    });
    overview();
    const chart = await screen.findByTestId('overview-chart');
    expect((await within(chart).findByRole('alert')).textContent).toContain('the journal could not be read');
    expect(await screen.findByTestId('overview-unanswered-list')).toBeTruthy();
  });

  it('tells a role it is not given the overview when it has none of its tools', async () => {
    const { sent } = stubMcp({ tools: ['query_cube', 'list_cubes', 'describe_cube'] });
    renderAgent(<OverviewScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(sent.filter((call) => call.method === 'tools/call')).toEqual([]);
  });
});

describe('the overview’s days', () => {
  it('charts every UTC day a window covers, and no day it only touches at its end (the shared days of `stacked-bars`)', () => {
    expect(utcDays('2026-11-23T10:01:00.000Z', '2026-11-30T10:01:00.000Z')).toEqual([
      '2026-11-23',
      '2026-11-24',
      '2026-11-25',
      '2026-11-26',
      '2026-11-27',
      '2026-11-28',
      '2026-11-29',
      '2026-11-30',
    ]);
    expect(utcDays('2026-11-29T00:00:00.000Z', '2026-11-30T00:00:00.000Z')).toEqual(['2026-11-29']);
    expect(utcDays(undefined, '2026-11-30T00:00:00.000Z')).toEqual([]);
  });

  it('gives a day the engine counted nothing on its zeros', () => {
    const rows = perDay(
      [{ day: '2026-11-29', ok: 2 }],
      ['2026-11-28', '2026-11-29'],
      ['ok'],
      (row) => [{ day: row.day, key: 'ok', count: row.ok }],
    );
    expect(rows.map((row) => [row.day, row.ok])).toEqual([
      ['2026-11-28', 0],
      ['2026-11-29', 2],
    ]);
  });
});
