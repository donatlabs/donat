import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { SidebarProvider } from '@/components/ui/sidebar';
import { AgentNav } from './agent';
import { REASONS, UnansweredScreen, countsByReason } from './agent-unanswered';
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

/** The questions table once the engine has answered; the phone list repeats every row. */
async function questionsTable(): Promise<HTMLElement> {
  const root = await screen.findByTestId('unanswered-table');
  await waitFor(() => expect(root).not.toHaveAttribute('aria-busy'));
  return within(root).getByRole('table');
}

const bodyRows = (table: HTMLElement) => [...table.querySelectorAll('tbody tr')] as HTMLElement[];

let at = '';
function Location() {
  const location = useLocation();
  at = `${location.pathname}${location.search}`;
  return null;
}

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
  /**
   * Regression: with a question open, the table squeezed into the space left
   * beside the inspector — questions wrapped to three lines and the tried
   * tools stacked.
   */
  it('keeps When, the question at two lines and Why while a question is open beside it', async () => {
    vi.stubGlobal('matchMedia', (query: string) => ({
      matches: true,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }));
    stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />);
    const headers = async () => [...(await questionsTable()).querySelectorAll('thead th')].map((th) => th.textContent);
    expect(await headers()).toEqual(['When', 'Question', 'Why', 'Who']);
    fireEvent.click(bodyRows(await questionsTable())[0]!);

    const inspector = await screen.findByTestId('unanswered-inspector');
    await waitFor(async () => expect(await headers()).toEqual(['When', 'Question', 'Why']));
    const row = bodyRows(await questionsTable())[0]!;
    expect(within(row).getByTestId('question-text').className).toContain('line-clamp-2');
    // Who asked and what was tried left the row for the inspector.
    expect(within(row).queryByText('inventory_lookup')).toBeNull();
    expect(within(inspector).getAllByText('inventory_lookup').length).toBeGreaterThan(0);
    expect(inspector.textContent).toContain('Person');
  });

  it('lists the questions in the engine’s order, with why, who and what was tried', async () => {
    const { sent } = stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />);
    const rows = bodyRows(await questionsTable());
    expect(rows).toHaveLength(2);
    expect(rows[0]!.textContent).toContain('Which supplier do we buy rabbits from?');
    expect(rows[0]!.textContent).toContain('No data');
    expect(rows[0]!.textContent).toContain('inventory_lookup');
    // The person whole, never cut to eight characters in code.
    expect(rows[0]!.textContent).toContain(SUPPLIER.subject);
    expect(rows[1]!.textContent).toContain('No knowledge');
    // The same questions as list rows, for a phone — keeping what was tried and who asked.
    const items = within(screen.getByTestId('unanswered-table')).getAllByRole('listitem');
    expect(items.map((item) => item.textContent)).toEqual([
      expect.stringMatching(/rabbits.*Tried.*inventory_lookup.*staff.*951b23a6-7122/),
      expect.stringContaining('return policy'),
    ]);
    expect(screen.getByTestId('unanswered-whose').textContent).toBe('Everyone’s');
    const asked = callsOf(sent, 'list_unanswered')[0]!.arguments!;
    expect(asked.limit).toBe(25);
    expect(typeof asked.from).toBe('string');
    expect(asked.reason).toBeUndefined();
  });

  /** Regression: the badge was hard-coded to everyone's, whatever the deployment. */
  it('says whose questions they are as the deployment has it: in the tenant where it has tenants', async () => {
    stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />, '/', { tenant: 'acme' });
    await waitFor(() => expect(screen.getByTestId('unanswered-whose').textContent).toBe('Everyone’s in your tenant'));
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
    await questionsTable();
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.after).toBe('cursor-1'));
    await choose('unanswered-reason', 'No knowledge');
    await waitFor(() => expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.reason).toBe('no_knowledge'));
    expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.after).toBeUndefined();
    await waitFor(() => expect(screen.getByTestId('unanswered-table').textContent).toContain('return policy'));
  });

  it('filters by a reason when its tile is pressed, and lets go when it is pressed again', async () => {
    const { sent } = stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />);
    await questionsTable();
    const tile = () => screen.getAllByTestId('unanswered-tile')[0]!;
    fireEvent.click(tile());
    await waitFor(() => expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.reason).toBe('no_knowledge'));
    expect(tile()).toHaveAttribute('aria-pressed', 'true');
    fireEvent.click(tile());
    await waitFor(() => expect(callsOf(sent, 'list_unanswered').at(-1)?.arguments?.reason).toBeUndefined());
    expect(tile()).toHaveAttribute('aria-pressed', 'false');
  });

  it('draws each reason with its own icon, the same in its tile and in its rows', async () => {
    stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />);
    const rows = bodyRows(await questionsTable());
    const badge = within(rows[0]!).getByText('No data');
    expect(badge.querySelector('svg')?.getAttribute('class')).toContain('lucide-database');
    const tile = screen.getAllByTestId('unanswered-tile')[1]!;
    expect(tile.querySelector('svg')?.getAttribute('class')).toContain('lucide-database');
    // Only a missing permission is drawn as a fault.
    expect(Object.entries(REASONS).filter(([, reason]) => reason.tone === 'negative').map(([key]) => key)).toEqual(['not_permitted']);
  });

  it('opens a question whole in the inspector, and keeps it in the URL', async () => {
    const long = { ...SUPPLIER, question: `${'Which supplier '.repeat(30)}do we buy rabbits from?` };
    stubMcp({ tools: TOOLS, calls: { ...answers, list_unanswered: () => ok({ questions: [long, POLICY], next: null }) } });
    renderAgent(
      <>
        <UnansweredScreen />
        <Location />
      </>,
    );
    const rows = bodyRows(await questionsTable());
    // A long question is cut at three lines in the list…
    expect(within(rows[0]!).getByText(long.question).className).toContain('line-clamp-3');
    fireEvent.click(rows[0]!);
    const inspector = await screen.findByTestId('unanswered-inspector');
    expect(at).toBe('/?question=q1');
    // …and said whole in the inspector, with what to do about it.
    expect(within(inspector).getByTestId('unanswered-question').textContent).toBe(long.question);
    expect(inspector.textContent).toContain('publish a tool or a number');
    expect(inspector.textContent).toContain(SUPPLIER.subject);
    expect(within(inspector).getByRole('button', { name: 'Copy report id' })).toBeTruthy();
  });

  it('asks the tiles and the list about the window the URL names', async () => {
    const { sent } = stubMcp({ tools: TOOLS, calls: answers });
    renderAgent(<UnansweredScreen />, '/?range=7d');
    await questionsTable();
    const asked = callsOf(sent, 'list_unanswered')[0]!.arguments!;
    expect((new Date(String(asked.to)).getTime() - new Date(String(asked.from)).getTime()) / 86_400_000).toBe(7);
    expect(callsOf(sent, 'unanswered_totals')[0]!.arguments!.from).toBe(asked.from);
  });

  it('lists a tool tried twice twice, with no key of the tool’s name', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    stubMcp({
      tools: TOOLS,
      calls: { ...answers, list_unanswered: () => ok({ questions: [{ ...SUPPLIER, tried: ['inventory_lookup', 'inventory_lookup'] }], next: null }) },
    });
    renderAgent(<UnansweredScreen />);
    const row = bodyRows(await questionsTable())[0]!;
    expect(within(row).getAllByText('inventory_lookup')).toHaveLength(2);
    expect(error.mock.calls.flat().join(' ')).not.toMatch(/same key/);
    error.mockRestore();
  });

  it('says nothing went unanswered when nothing was reported', async () => {
    stubMcp({ tools: TOOLS, calls: { ...answers, list_unanswered: () => ok({ questions: [], next: null }) } });
    renderAgent(<UnansweredScreen />);
    const empty = await screen.findByTestId('unanswered-empty');
    expect(empty.textContent).toMatch(/nothing went unanswered in this window/i);
    fireEvent.click(within(empty).getByRole('button', { name: 'Show everything kept' }));
    await waitFor(() => expect(screen.getByTestId('unanswered-empty').textContent).toMatch(/nothing went unanswered yet/i));
  });

  it('says what the engine said when the questions cannot be read', async () => {
    stubMcp({ tools: TOOLS, calls: { ...answers, list_unanswered: () => refuse('list_unanswered could not read the questions') } });
    renderAgent(<UnansweredScreen />);
    expect(await screen.findByText('list_unanswered could not read the questions')).toBeTruthy();
  });

  it('draws no tiles for a role that may list but not count', async () => {
    const { sent } = stubMcp({ tools: ['list_unanswered'], calls: answers });
    renderAgent(<UnansweredScreen />);
    await questionsTable();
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
      ['Overview', '/agent'],
      ['Calls', '/agent/calls'],
      ['Unanswered', '/agent/unanswered'],
    ]);
  });
});

describe('unanswered questions, in words', () => {
  it('counts every reason, zero where none was reported', () => {
    expect(countsByReason([{ reason: 'unclear', questions: 2 }])).toEqual({ no_knowledge: 0, no_data: 0, not_permitted: 0, unclear: 2 });
  });
});
