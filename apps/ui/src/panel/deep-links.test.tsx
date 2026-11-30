import type { ReactElement } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { Route, Routes } from 'react-router';
import { JournalScreen } from './agent-journal';
import { NumbersScreen } from './agent-numbers';
import { OverviewScreen } from './agent-overview';
import { ServersScreen } from './agent-servers';
import { ApprovalsScreen } from './agent-approvals';
import { KnowledgeScreen } from './agent-knowledge';
import { UnansweredScreen } from './agent-unanswered';
import { callsOf, ok, renderAgent, stubMcp, type McpCall, type ToolAnswer } from '../test-mcp';

/**
 * A link from one screen into another lands filtered: each case opens the
 * screen a link is on, follows the link inside the panel's router, and reads
 * what the screen it lands on asked the engine — not only the address the
 * link was written with. The screens were built on separate branches, each
 * with its own idea of the target's parameters; these hold them to one.
 */

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const JOURNAL: Record<string, (args: Record<string, unknown>) => ToolAnswer> = {
  describe_journal: () =>
    ok({ retention_days: 30, subject: 'x-donat-user-id', recorded: [], readers: [], your_rows: 'shared', surfaces: ['mcp', 'rest'], tenanted: false }),
  list_calls: () => ok({ calls: [], next: null }),
};

/** The screen a link is on at `/`, and the screen it leads to at `path`, in one router. */
function both(source: ReactElement, path: string, target: ReactElement) {
  return renderAgent(
    <Routes>
      <Route path="/" element={source} />
      <Route path={path} element={target} />
    </Routes>,
  );
}

/** What the Calls screen asked `list_calls` once it opened. */
async function listedCalls(sent: McpCall[]): Promise<Record<string, unknown>> {
  await screen.findByTestId('agent-journal');
  await waitFor(() => expect(callsOf(sent, 'list_calls').length).toBeGreaterThan(0));
  return callsOf(sent, 'list_calls').at(-1)!.arguments!;
}

describe('links into Calls land filtered', () => {
  it('from the overview’s most used tools: that tool, over the overview’s window', async () => {
    const { sent } = stubMcp({
      tools: ['call_totals', ...Object.keys(JOURNAL)],
      calls: {
        ...JOURNAL,
        call_totals: (args) =>
          (args.by as string[])[0] === 'tool'
            ? ok({ totals: [{ tool: 'inventory_lookup', calls: 8, ok: 8, refused: 0, error: 0, average_ms: 30 }], next: null })
            : ok({ totals: [], next: null }),
      },
    });
    both(<OverviewScreen />, '/agent/calls', <JournalScreen />);
    fireEvent.click(await screen.findByRole('link', { name: 'Calls of inventory_lookup' }));
    const asked = await listedCalls(sent);
    expect(asked.tool).toBe('inventory_lookup');
    expect(asked.from).toBeTruthy();
    const chips = await screen.findAllByTestId('filter-chip');
    expect(chips.map((chip) => chip.textContent).join(' ')).toContain('inventory_lookup');
  });

  it('from a server’s tool: that tool', async () => {
    const jira = {
      name: 'jira',
      account: 'deployment',
      host: 'jira.example.com',
      server: null,
      pinned_at: null,
      protocol_version: null,
      tools: [{ name: 'jira_search', upstream: 'searchIssues', title: 'Search Jira', description: null, reads_only: true }],
    };
    const { sent } = stubMcp({
      tools: ['describe_upstreams', 'call_totals', ...Object.keys(JOURNAL)],
      calls: {
        ...JOURNAL,
        describe_upstreams: () => ok({ upstreams: [jira] }),
        call_totals: () => ok({ totals: [{ tool: 'jira_search', calls: 3, ok: 3, refused: 0, error: 0, average_ms: 20 }], next: null }),
      },
    });
    both(<ServersScreen />, '/agent/calls', <JournalScreen />);
    fireEvent.click(await screen.findByRole('link', { name: 'See its calls' }));
    expect((await listedCalls(sent)).tool).toBe('jira_search');
  });

  it('from an approval’s requester: that person, over the last 24 hours', async () => {
    const waiting = {
      id: 'r1',
      tool: 'mark_pet_sold',
      arguments: { pet_id: 2 },
      requested_by: { role: 'staff', subject: 'u-ada' },
      requested_at: new Date().toISOString(),
      expires_at: new Date(Date.now() + 86_400_000).toISOString(),
      condition: null,
    };
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (query) => ({ matches: true, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList,
    );
    const { sent } = stubMcp({
      tools: ['list_pending_calls', 'approve_call', 'reject_call', ...Object.keys(JOURNAL)],
      calls: { ...JOURNAL, list_pending_calls: () => ok({ calls: [waiting], next: null }) },
    });
    renderAgent(
      <Routes>
        <Route path="/" element={<ApprovalsScreen />} />
        <Route path="/agent/calls" element={<JournalScreen />} />
      </Routes>,
      '/?request=r1',
    );
    fireEvent.click(await screen.findByTestId('approvals-requester-calls'));
    const asked = await listedCalls(sent);
    expect(asked.subject).toBe('u-ada');
    const span = Date.parse(String(asked.to)) - Date.parse(String(asked.from));
    expect(Math.abs(span - 86_400_000)).toBeLessThan(120_000);
  });
});

describe('links into the other agent screens land on what they name', () => {
  it('from the overview’s latest unanswered: that question, open', async () => {
    const question = {
      id: 'q1',
      asked_at: new Date().toISOString(),
      question: 'Which supplier is cheapest for cat food?',
      reason: 'no_data',
      tried: [],
      role: 'staff',
      subject: 'u-ada',
    };
    vi.spyOn(window, 'matchMedia').mockImplementation(
      (query) => ({ matches: true, media: query, addEventListener() {}, removeEventListener() {} }) as unknown as MediaQueryList,
    );
    stubMcp({
      tools: ['list_unanswered'],
      calls: { list_unanswered: () => ok({ questions: [question], next: null }) },
    });
    both(<OverviewScreen />, '/agent/unanswered', <UnansweredScreen />);
    fireEvent.click(await screen.findByRole('link', { name: /cheapest for cat food/ }));
    const inspector = await screen.findByTestId('unanswered-inspector');
    await waitFor(() => expect(inspector.textContent).toContain('Which supplier is cheapest for cat food?'));
  });

  it('from Knowledge’s Data tab: Numbers opens that cube, not the first', async () => {
    const cube = (name: string) => ({ name, base_object: 'order_item', measures: ['revenue'], dimensions: [], time_dimensions: [] });
    const { sent } = stubMcp({
      tools: ['describe_schema', 'list_cubes', 'describe_cube', 'query_cube'],
      calls: {
        describe_schema: () => ok({ schema: '### Cube: baskets (base: order)\n- count\n\n### Cube: order_lines (base: order_item)\n- revenue\n' }),
        list_cubes: () => ok({ cubes: [cube('baskets'), cube('order_lines')] }),
        describe_cube: (args) =>
          ok({
            name: args.name,
            base_object: 'order_item',
            rows: 'shared',
            measures: [{ name: 'revenue', expression: 'sum(x)', type: 'numeric' }],
            dimensions: [],
            time_dimensions: [],
          }),
        query_cube: () => ok({ columns: ['revenue'], rows: [{ revenue: 1 }], row_count: 1, truncated: false }),
      },
    });
    renderAgent(
      <Routes>
        <Route path="/" element={<KnowledgeScreen />} />
        <Route path="/agent/numbers" element={<NumbersScreen />} />
      </Routes>,
      '/?view=data',
    );
    const table = await screen.findByTestId('knowledge-schema');
    // The table and its phone list each draw the link.
    fireEvent.click((await within(table).findAllByRole('link', { name: 'order_lines' }))[0]!);
    await screen.findByTestId('agent-numbers');
    await waitFor(() => expect(callsOf(sent, 'describe_cube').at(-1)?.arguments).toEqual({ name: 'order_lines' }));
    expect(callsOf(sent, 'describe_cube').map((call) => call.arguments?.name)).not.toContain('baskets');
  });
});
