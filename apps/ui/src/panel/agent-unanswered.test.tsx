import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor } from '@testing-library/react';
import { SidebarProvider } from '@/components/ui/sidebar';
import { AgentNav } from './agent';
import { UnansweredScreen, askedBy, countsByReason } from './agent-unanswered';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Unanswered screen: `list_unanswered` as a paged table with a filter by
 * reason, and `unanswered_totals` as one tile per reason — each asked of the
 * engine as the role, and offered only to a role the engine lists the tool.
 */

const TOOLS = ['list_unanswered', 'unanswered_totals'];

const SUPPLIER = {
  id: 'q1',
  asked_at: '2026-11-30T09:00:00.000Z',
  question: 'Which supplier do we buy rabbits from?',
  reason: 'no_data',
  tried: ['inventory_lookup', 'describe_schema'],
  role: 'staff',
  subject: '951b23a6-7122-46a9-9bca-df79b7da5635',
};

const POLICY = {
  id: 'q2',
  asked_at: '2026-11-29T15:30:00.000Z',
  question: 'What is our return policy for a sick pet?',
  reason: 'no_knowledge',
  tried: [],
  role: 'staff',
  subject: 'bob',
};

const answers = {
  list_unanswered: (args: Record<string, unknown>) =>
    ok({ questions: args.reason === 'no_knowledge' ? [POLICY] : [SUPPLIER, POLICY], next: null }),
  unanswered_totals: () =>
    ok({
      totals: [
        { reason: 'no_data', questions: 7 },
        { reason: 'no_knowledge', questions: 3 },
      ],
      next: null,
    }),
};

afterEach(() => {
  vi.unstubAllGlobals();
});

/** Pick `label` in the select whose trigger has `testId`. */
async function choose(testId: string, label: string) {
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

describe('UnansweredScreen', () => {
  it('lists the questions in the engine’s order, with why, who and what was tried', async () => {
    const { sent } = stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />);
    const rows = await screen.findAllByTestId('unanswered-row');
    expect(rows).toHaveLength(2);
    expect(rows[0]!.textContent).toContain('Which supplier do we buy rabbits from?');
    expect(rows[0]!.textContent).toContain('No data');
    expect(rows[0]!.textContent).toContain('inventory_lookup');
    expect(rows[0]!.textContent).toContain('951b23a6');
    expect(rows[1]!.textContent).toContain('No knowledge');
    // The same questions as list rows, for a phone.
    expect(screen.getAllByTestId('unanswered-item').map((item) => item.textContent)).toEqual([
      expect.stringContaining('staff · 951b23a6'),
      expect.stringContaining('return policy'),
    ]);
    const asked = callsOf(sent, 'list_unanswered')[0]!.arguments!;
    expect(asked.limit).toBe(25);
    expect(typeof asked.from).toBe('string');
    expect(asked.reason).toBeUndefined();
  });

  it('draws one tile per reason from the engine’s totals, over the same window as the list', async () => {
    const { sent } = stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />);
    await waitFor(() => expect(screen.getByTestId('unanswered-tiles').textContent).toContain('7'));
    const tiles = screen.getAllByTestId('unanswered-tile').map((tile) => tile.textContent);
    expect(tiles).toEqual([
      expect.stringMatching(/No knowledge\s*3/),
      expect.stringMatching(/No data\s*7/),
      expect.stringMatching(/Not permitted\s*0/),
      expect.stringMatching(/Unclear\s*0/),
    ]);
    const totals = callsOf(sent, 'unanswered_totals')[0]!.arguments!;
    expect(totals.by).toEqual(['reason']);
    expect(totals.to).toBe(callsOf(sent, 'list_unanswered')[0]!.arguments!.to);
  });

  it('filters by reason, and starts again from the first page', async () => {
    const { sent } = stubMcp({
      tools: TOOLS,
      calls: {
        ...answers,
        list_unanswered: (args) =>
          args.reason === 'no_knowledge' ? ok({ questions: [POLICY], next: null }) : ok({ questions: [SUPPLIER], next: args.after ? null : 'cursor-1' }),
      },
    });
    renderAgent(<UnansweredScreen />);
    await screen.findByTestId('unanswered-table');
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.after).toBe('cursor-1'));
    await choose('unanswered-reason', 'No knowledge');
    await waitFor(() => expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.reason).toBe('no_knowledge'));
    expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.after).toBeUndefined();
    await waitFor(() => expect(screen.getByTestId('unanswered-table').textContent).toContain('return policy'));
  });

  it('says nothing went unanswered when nothing was reported', async () => {
    stubMcp({ tools: TOOLS, calls: { ...answers, list_unanswered: () => ok({ questions: [], next: null }) } });
    renderAgent(<UnansweredScreen />);
    expect((await screen.findByTestId('unanswered-empty')).textContent).toMatch(/nothing went unanswered/i);
  });

  it('says what the engine said when the questions cannot be read', async () => {
    stubMcp({ tools: TOOLS, calls: { ...answers, list_unanswered: () => refuse('list_unanswered could not read the questions') } });
    renderAgent(<UnansweredScreen />);
    expect(await screen.findByText('list_unanswered could not read the questions')).toBeTruthy();
  });

  it('draws no tiles for a role that may list but not count', async () => {
    const { sent } = stubMcp({ tools: ['list_unanswered'], calls: answers });
    renderAgent(<UnansweredScreen />);
    await screen.findByTestId('unanswered-table');
    expect(screen.queryByTestId('unanswered-tiles')).toBeNull();
    expect(callsOf(sent, 'unanswered_totals')).toEqual([]);
  });

  it('is not offered to a role that only reports', async () => {
    const { sent } = stubMcp({ tools: ['report_unanswered', 'get_instructions'] });
    renderAgent(<UnansweredScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(callsOf(sent, 'list_unanswered')).toEqual([]);
  });

  it('is in the Agent nav for a reader, after Calls', async () => {
    stubMcp({ tools: ['list_calls', 'list_unanswered', 'unanswered_totals'] });
    renderAgent(
      <SidebarProvider>
        <AgentNav />
      </SidebarProvider>,
    );
    await screen.findByTestId('agent-nav');
    expect(screen.getAllByRole('link').map((link) => [link.textContent, link.getAttribute('href')])).toEqual([
      ['Calls', '/agent/calls'],
      ['Unanswered', '/agent/unanswered'],
    ]);
  });
});

describe('unanswered questions, in words', () => {
  it('counts every reason, zero where none was reported', () => {
    expect(countsByReason([{ reason: 'unclear', questions: 2 }])).toEqual({ no_knowledge: 0, no_data: 0, not_permitted: 0, unclear: 2 });
  });

  it('shows who asked as the journal shows people', () => {
    expect(askedBy({ role: 'staff', subject: '951b23a6-7122-46a9-9bca-df79b7da5635' })).toBe('staff · 951b23a6');
  });
});
