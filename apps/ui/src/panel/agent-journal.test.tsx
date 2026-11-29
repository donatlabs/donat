import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { JournalScreen, formatDuration, overall, rangeStart } from './agent-journal';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Journal screen: `list_calls` as a paged table, `call_totals` as tiles
 * over a table of groups, and `describe_journal` as a read-only description
 * of what the deployment declares — each asked of the engine as the role.
 */

const JOURNAL_TOOLS = ['list_calls', 'call_totals', 'describe_journal'];

const SETTINGS = {
  retention_days: 90,
  subject: 'x-donat-user-id',
  recorded: ['x-donat-team-id'],
  readers: [
    { role: 'staff', rows: 'own' },
    { role: 'manager', rows: 'shared' },
  ],
  your_rows: 'shared',
  surfaces: ['graphql', 'mcp', 'rest'],
  tenanted: false,
};

const CALL = {
  id: 'c1',
  started_at: '2026-11-29T13:00:00.000Z',
  duration_ms: 42,
  surface: 'mcp',
  operation: 'inventory_lookup',
  operation_name: null,
  role: 'staff',
  subject: '951b23a6-7122-46a9-9bca-df79b7da5635',
  recorded: { 'x-donat-team-id': 'floor' },
  status: 'ok',
  error_code: null,
  request_id: null,
};

const REFUSED = { ...CALL, id: 'c2', operation: 'mark_pet_sold', status: 'refused', error_code: 'permission-error', duration_ms: 3 };

const BY_STATUS = [
  { status: 'ok', calls: 8, ok: 8, refused: 0, error: 0, average_ms: 40 },
  { status: 'refused', calls: 2, ok: 0, refused: 2, error: 0, average_ms: 5 },
];

const answers = {
  describe_journal: () => ok(SETTINGS),
  list_calls: () => ok({ calls: [CALL, REFUSED], next: null }),
  call_totals: (args: Record<string, unknown>) =>
    (args.by as string[])[0] === 'status'
      ? ok({ totals: BY_STATUS, next: null })
      : ok({
          totals: [
            { tool: 'inventory_lookup', calls: 7, ok: 7, refused: 0, error: 0, average_ms: 41 },
            { tool: 'mark_pet_sold', calls: 3, ok: 1, refused: 2, error: 0, average_ms: 12 },
          ],
          next: null,
        }),
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('JournalScreen', () => {
  it('lists the calls in the engine’s order, with who made them and how they ended', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    const rows = await screen.findAllByTestId('journal-call');
    expect(rows).toHaveLength(2);
    expect(rows[0]!.textContent).toContain('inventory_lookup');
    expect(rows[0]!.textContent).toContain('Answered');
    expect(rows[0]!.textContent).toContain('floor');
    expect(rows[1]!.textContent).toContain('Refused');
    expect(rows[1]!.textContent).toContain('permission-error');
    // The same calls as list rows, for a phone.
    expect(screen.getAllByTestId('journal-call-item').map((item) => item.textContent)).toEqual([
      expect.stringContaining('Answered'),
      expect.stringContaining('permission-error'),
    ]);
    const asked = callsOf(sent, 'list_calls')[0]!.arguments!;
    expect(asked.limit).toBe(25);
    expect(typeof asked.from).toBe('string');
    expect((await screen.findByTestId('journal-whose')).textContent).toMatch(/every call/i);
  });

  it('follows the engine’s cursor to the next page and back', async () => {
    const { sent } = stubMcp({
      tools: JOURNAL_TOOLS,
      calls: {
        ...answers,
        list_calls: (args) =>
          args.after ? ok({ calls: [{ ...CALL, id: 'old', operation: 'orders_lookup' }], next: null }) : ok({ calls: [CALL], next: 'cursor-1' }),
      },
    });
    renderAgent(<JournalScreen />);
    await screen.findByTestId('journal-calls');
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(screen.getByTestId('journal-calls').textContent).toContain('orders_lookup'));
    expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.after).toBe('cursor-1');
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Previous page' }));
    await waitFor(() => expect(screen.getByTestId('journal-calls').textContent).toContain('inventory_lookup'));
  });

  it('says there is nothing in the window when nothing was called', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, list_calls: () => ok({ calls: [], next: null }) } });
    renderAgent(<JournalScreen />);
    expect((await screen.findByTestId('journal-calls-empty')).textContent).toMatch(/no calls in this window/i);
  });

  it('says what the engine said when the journal cannot be read', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, list_calls: () => refuse('the journal is not available') } });
    renderAgent(<JournalScreen />);
    expect(await screen.findByText('the journal is not available')).toBeTruthy();
  });

  it('counts calls per tool, with tiles from the totals by outcome', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    fireEvent.click(await screen.findByRole('tab', { name: 'Totals' }));
    const groups = await screen.findAllByTestId('journal-group');
    expect(groups.map((row) => within(row).getAllByRole('cell')[0]!.textContent)).toEqual(['inventory_lookup', 'mark_pet_sold']);
    expect(groups[0]!.textContent).toContain('70%');
    await waitFor(() => expect(screen.getByTestId('journal-tiles').textContent).toContain('10'));
    expect(screen.getByTestId('journal-tiles').textContent).toContain('80% of calls');
    const byArgs = callsOf(sent, 'call_totals').map((call) => (call.arguments?.by as string[])[0]);
    expect(byArgs).toEqual(expect.arrayContaining(['status', 'tool']));
  });

  it('counts the tiles and the groups up to the same closed instant', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    fireEvent.click(await screen.findByRole('tab', { name: 'Totals' }));
    await screen.findAllByTestId('journal-group');
    const totals = callsOf(sent, 'call_totals').map((call) => call.arguments!);
    const ends = new Set(totals.map((args) => args.to));
    expect(ends.size).toBe(1);
    expect(String([...ends][0])).toMatch(/:00\.000Z$/);
  });

  it('starts again from the first page when a filter changes', async () => {
    const { sent } = stubMcp({
      tools: JOURNAL_TOOLS,
      calls: { ...answers, list_calls: (args) => ok({ calls: [CALL], next: args.after ? null : 'cursor-1' }) },
    });
    renderAgent(<JournalScreen />);
    await screen.findByTestId('journal-calls');
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.after).toBe('cursor-1'));
    const trigger = screen.getByTestId('journal-status');
    fireEvent.pointerDown(trigger, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseDown(trigger, { button: 0 });
    fireEvent.click(trigger);
    const option = await screen.findByRole('option', { name: 'Refused' });
    fireEvent.pointerDown(option, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseDown(option, { button: 0 });
    fireEvent.pointerUp(option, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseUp(option, { button: 0 });
    fireEvent.click(option);
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.status).toBe('refused'));
    expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.after).toBeUndefined();
  });

  it('shows what the deployment declares, read-only', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    fireEvent.click(await screen.findByRole('tab', { name: 'Settings' }));
    const settings = await screen.findByTestId('journal-settings');
    expect(settings.textContent).toContain('90 days');
    expect(settings.textContent).toContain('x-donat-user-id');
    expect(settings.textContent).toContain('x-donat-team-id');
    expect(settings.textContent).toMatch(/staff\s*their own calls only/);
    expect(settings.textContent).toMatch(/manager\s*every call/);
    expect(within(settings).queryAllByRole('button')).toHaveLength(0);
  });

  it('is not offered to a role the journal is not published to', async () => {
    const { sent } = stubMcp({ tools: ['get_instructions'] });
    renderAgent(<JournalScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(callsOf(sent, 'list_calls')).toEqual([]);
  });
});

describe('the journal, in words', () => {
  it('reads a duration the way a person does', () => {
    expect(formatDuration(42)).toBe('42 ms');
    expect(formatDuration(1520)).toBe('1.52 s');
    expect(formatDuration(null)).toBe('–');
  });

  it('adds the outcomes up, weighting the average by calls', () => {
    expect(overall(BY_STATUS)).toEqual({ calls: 10, ok: 8, refused: 2, error: 0, average_ms: 33 });
  });

  it('asks from a minute-rounded start, or from nothing for everything kept', () => {
    expect(rangeStart('1', new Date('2026-11-29T13:45:27.123Z'))).toBe('2026-11-28T13:45:00.000Z');
    expect(rangeStart('__all__')).toBeUndefined();
  });
});
