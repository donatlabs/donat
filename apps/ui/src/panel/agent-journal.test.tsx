import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { JournalScreen, STATUS, formatDuration, overall, utcDay } from './agent-journal';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';
import { RefreshProvider, createRefreshBus } from './refresh';

/**
 * The Calls screen: `list_calls` as a paged table whose rows open an
 * inspector, `call_totals` as tiles over a breakdown with a total row, and
 * `describe_journal` as a read-only description of what the deployment
 * declares — each asked of the engine as the role.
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

const REFUSED = {
  ...CALL,
  id: 'c2',
  operation: 'mark_pet_sold',
  status: 'refused',
  error_code: 'permission-error',
  duration_ms: 1520,
  request_id: '4bf92f3577b34da6a3ce929d0e0e4736',
};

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
  vi.useRealTimers();
});

/** The calls table once the engine has answered; the phone list repeats every row. */
async function callsTable(): Promise<HTMLElement> {
  const root = await screen.findByTestId('journal-calls');
  await waitFor(() => expect(root).not.toHaveAttribute('aria-busy'));
  return within(root).getByRole('table');
}

const bodyRows = (table: HTMLElement) => [...table.querySelectorAll('tbody tr')] as HTMLElement[];

/** Where the screen is, as the router has it. */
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

describe('JournalScreen', () => {
  it('lists the calls in the engine’s order, with who made them and how they ended', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    const rows = bodyRows(await callsTable());
    expect(rows).toHaveLength(2);
    expect(rows[0]!.textContent).toContain('inventory_lookup');
    expect(rows[0]!.textContent).toContain('Answered');
    expect(rows[0]!.textContent).toContain('floor');
    // The person whole, never cut to eight characters in code.
    expect(rows[0]!.textContent).toContain(CALL.subject);
    expect(rows[1]!.textContent).toContain('Refused');
    expect(rows[1]!.textContent).toContain('permission-error');
    // The same calls as list rows, for a phone: what, how it ended, who and when.
    const items = within(screen.getByTestId('journal-calls')).getAllByRole('listitem');
    expect(items.map((item) => item.textContent)).toEqual([
      expect.stringContaining('Answered'),
      expect.stringContaining('permission-error'),
    ]);
    expect(items[0]!.textContent).toContain('staff');
    const asked = callsOf(sent, 'list_calls')[0]!.arguments!;
    expect(asked.limit).toBe(25);
    expect(typeof asked.from).toBe('string');
    // The window's end is pinned, so a cursor is applied to the window it came from.
    expect(String(asked.to)).toMatch(/:00\.000Z$/);
    expect((await screen.findByTestId('journal-whose')).textContent).toBe('Everyone’s');
  });

  it('draws a refused call with a shield, not the clock of a call that waits', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    const rows = bodyRows(await callsTable());
    const refused = within(rows[1]!).getByText('Refused');
    expect(refused.querySelector('svg')?.getAttribute('class')).toContain('lucide-shield-x');
    expect(STATUS.refused.tone).toBe('neutral');
  });

  it('opens a call in the inspector, with its ids to copy, and keeps it in the URL', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
    );
    const rows = bodyRows(await callsTable());
    fireEvent.click(rows[1]!);
    const inspector = await screen.findByTestId('journal-inspector');
    expect(at).toBe('/?call=c2');
    expect(inspector.textContent).toContain('4bf92f3577b34da6a3ce929d0e0e4736');
    expect(inspector.textContent).toContain('1.52 s (1,520 ms)');
    expect(inspector.textContent).toContain('permission-error');
    expect(inspector.textContent).toContain(CALL.subject);
    expect(inspector.textContent).toContain('x-donat-team-id');
    expect(within(inspector).getByRole('button', { name: 'Copy request id' })).toBeTruthy();
    expect(within(inspector).getByRole('button', { name: 'Copy call id' })).toBeTruthy();
  });

  it('on a large screen opens a call beside the table, takes focus, and closes on Escape back to the row', async () => {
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
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
    );
    expect([...(await callsTable()).querySelectorAll('thead th')].map((th) => th.textContent)).toEqual([
      'When',
      'Call',
      'Who',
      'Outcome',
      'Took',
    ]);
    const row = bodyRows(await callsTable())[1]!;
    row.focus();
    fireEvent.click(row);

    // Beside it the table keeps what still fits: Who folds into the Call
    // cell, and Took is the inspector's.
    const heads = [...(await callsTable()).querySelectorAll('thead th')].map((th) => th.textContent);
    expect(heads).toEqual(['When', 'Call', 'Outcome']);
    const openRow = bodyRows(await callsTable())[1]!;
    expect(within(openRow).getByTestId('call-who').textContent).toContain(CALL.subject);
    // agent-8's side panel, not a sheet: an <aside> in the page, beside a list that asks for no width.
    const inspector = await screen.findByTestId('journal-inspector');
    expect(inspector.tagName).toBe('ASIDE');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(screen.getByTestId('inspector-layout').className).toContain('grid-cols-[minmax(0,1fr)_20rem]');
    await waitFor(() => expect(document.activeElement).toBe(inspector));
    expect(at).toBe('/?call=c2');

    expect(inspector.textContent).toContain('1.52 s');

    fireEvent.keyDown(inspector, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByTestId('journal-inspector')).toBeNull());
    // Closed, the table has its columns back.
    expect([...(await callsTable()).querySelectorAll('thead th')].map((th) => th.textContent)).toHaveLength(5);
    expect(at).toBe('/');
    expect(document.activeElement).toBe(row);
  });

  /** Regression: `query donat_auth_user` wrapped as "query donat_auth_u" / "ser" beside the inspector. */
  it('never wraps a tool or an operation name inside it: cut at the end, the whole in a tooltip', async () => {
    const graphql = { ...CALL, id: 'c3', surface: 'graphql', operation: 'query donat_auth_user' };
    stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, list_calls: () => ok({ calls: [CALL, graphql], next: null }) } });
    renderAgent(<JournalScreen />);
    const rows = bodyRows(await callsTable());
    const tool = within(rows[0]!).getByTestId('tool-name');
    expect(tool.className).toContain('max-w-full');
    expect(tool.querySelector('span')?.className).toContain('truncate');
    const operation = within(rows[1]!).getByTestId('operation-name');
    expect(operation.textContent).toBe('query donat_auth_user');
    expect(operation.className).toContain('truncate');
    expect(operation.className).not.toMatch(/break-(all|words)/);
    fireEvent.focus(operation);
    fireEvent.pointerEnter(operation);
    fireEvent.mouseEnter(operation);
    await waitFor(() => expect(screen.getAllByText('query donat_auth_user').length).toBeGreaterThan(1));
  });

  it('opens the call a link names, and says so when it carries no request id', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />, '/?call=c1');
    const inspector = await screen.findByTestId('journal-inspector');
    await waitFor(() => expect(inspector.textContent).toContain('Not recorded'));
    expect(within(inspector).queryByRole('button', { name: 'Copy request id' })).toBeNull();
  });

  it('asks about the window the URL names', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />, '/?range=30d');
    await callsTable();
    const asked = callsOf(sent, 'list_calls')[0]!.arguments!;
    const days = (new Date(String(asked.to)).getTime() - new Date(String(asked.from)).getTime()) / 86_400_000;
    expect(days).toBe(30);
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
    await callsTable();
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(screen.getByTestId('journal-calls').textContent).toContain('orders_lookup'));
    expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.after).toBe('cursor-1');
    expect(screen.getByText('1 call on page 2')).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Previous page' }));
    await waitFor(() => expect(screen.getByTestId('journal-calls').textContent).toContain('inventory_lookup'));
  });

  it('says nothing is in the window, and offers everything kept', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, list_calls: () => ok({ calls: [], next: null }) } });
    renderAgent(<JournalScreen />);
    const empty = await screen.findByTestId('journal-calls-empty');
    expect(empty.textContent).toMatch(/no calls in this window/i);
    fireEvent.click(within(empty).getByRole('button', { name: 'Show everything kept' }));
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.from).toBeUndefined());
    // Everything kept, and still nothing: the empty state says what will come.
    await waitFor(() => expect(screen.getByTestId('journal-calls-empty').textContent).toMatch(/no calls yet/i));
    expect(within(screen.getByTestId('journal-calls-empty')).queryByRole('button')).toBeNull();
  });

  it('says what the engine said when the journal cannot be read', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, list_calls: () => refuse('the journal is not available') } });
    renderAgent(<JournalScreen />);
    expect(await screen.findByText('the journal is not available')).toBeTruthy();
  });

  it('counts calls per tool, with tiles and a total row from the totals by outcome', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    fireEvent.click(await screen.findByRole('tab', { name: 'Totals' }));
    const card = await screen.findByTestId('journal-groups');
    await waitFor(() => expect(bodyRows(card)).toHaveLength(2));
    const groups = bodyRows(card);
    expect(groups.map((row) => within(row).getAllByRole('cell')[0]!.textContent)).toEqual(['inventory_lookup', 'mark_pet_sold']);
    expect(groups[0]!.textContent).toContain('70%');
    const total = card.querySelector('tfoot tr') as HTMLElement;
    await waitFor(() => expect(within(total).getAllByRole('cell').map((cell) => cell.textContent)).toEqual(expect.arrayContaining(['Total', '10', '2'])));
    await waitFor(() => expect(screen.getByTestId('journal-tiles').textContent).toContain('10'));
    expect(screen.getByTestId('journal-tiles').textContent).toContain('80% of calls');
    const byArgs = callsOf(sent, 'call_totals').map((call) => (call.arguments?.by as string[])[0]);
    expect(byArgs).toEqual(expect.arrayContaining(['status', 'tool']));
  });

  it('never draws the old grouping’s rows under a new one', async () => {
    stubMcp({
      tools: JOURNAL_TOOLS,
      calls: {
        ...answers,
        call_totals: (args) => ((args.by as string[])[0] === 'role' ? 'pending' : answers.call_totals(args)),
      },
    });
    renderAgent(<JournalScreen />, '/?view=totals');
    const card = await screen.findByTestId('journal-groups');
    await waitFor(() => expect(bodyRows(card)).toHaveLength(2));
    await choose('journal-by', 'Role');
    // The role totals have not come: skeleton rows, never tool rows read as roles ("none").
    await waitFor(() => expect(card.textContent).not.toContain('inventory_lookup'));
    expect(card.textContent).not.toContain('none');
  });

  it('sends no cursor of the old window with the new one when Refresh moves the window', async () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-11-30T12:00:30Z'));
    const { sent } = stubMcp({
      tools: JOURNAL_TOOLS,
      calls: {
        ...answers,
        // The window ends at the minute after the screen opened (`windowEnd`).
        list_calls: (args) => (args.to === '2026-11-30T12:01:00.000Z' ? ok({ calls: [CALL], next: 'cursor-1' }) : 'pending'),
      },
    });
    const bus = createRefreshBus();
    renderAgent(
      <RefreshProvider bus={bus}>
        <JournalScreen />
      </RefreshProvider>,
    );
    await callsTable();
    expect(screen.getByRole('button', { name: 'Next page' })).toBeEnabled();
    vi.setSystemTime(new Date('2026-11-30T12:05:30Z'));
    act(() => bus.refreshAll());
    await waitFor(() => expect(callsOf(sent, 'list_calls').some((call) => call.arguments?.to === '2026-11-30T12:06:00.000Z')).toBe(true));
    // The new window has not answered: nothing of the old one can be paged from.
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Previous page' })).toBeDisabled();
    expect(screen.getByTestId('journal-calls')).toHaveAttribute('aria-busy', 'true');
    expect(callsOf(sent, 'list_calls').filter((call) => call.arguments?.after)).toEqual([]);
  });

  it('counts the tiles and the groups up to the same closed instant', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />, '/?view=totals');
    const card = await screen.findByTestId('journal-groups');
    await waitFor(() => expect(bodyRows(card)).toHaveLength(2));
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
    await callsTable();
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.after).toBe('cursor-1'));
    await choose('journal-status', 'Refused');
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.status).toBe('refused'));
    expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.after).toBeUndefined();
  });

  it('shows what the deployment declares, read-only, under one note', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
    );
    fireEvent.click(await screen.findByRole('tab', { name: 'Settings' }));
    expect(at).toBe('/?view=settings');
    const settings = await screen.findByTestId('journal-settings');
    await waitFor(() => expect(settings.textContent).toContain('90 days'));
    expect(settings.textContent).toContain('x-donat-user-id');
    expect(settings.textContent).toContain('x-donat-team-id');
    expect(settings.textContent).toMatch(/staff\s*their own calls only/);
    expect(settings.textContent).toMatch(/manager\s*every call/);
    expect(within(settings).queryAllByRole('button')).toHaveLength(0);
    expect(screen.getAllByRole('note')).toHaveLength(1);
  });

  it('offers its views as a select too, for a phone', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    await callsTable();
    await choose('journal-views-select', 'Totals');
    expect(await screen.findByTestId('journal-groups')).toBeTruthy();
  });

  it('says whose calls a role reads with the same badge as the other screens', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, describe_journal: () => ok({ ...SETTINGS, your_rows: 'own' }) } });
    renderAgent(<JournalScreen />);
    expect((await screen.findByTestId('journal-whose')).textContent).toBe('Only yours');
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
    expect(formatDuration(1200)).toBe('1.20 s');
    expect(formatDuration(12_345)).toBe('12.3 s');
    expect(formatDuration(null)).toBe('–');
  });

  it('adds the outcomes up, weighting the average by calls', () => {
    expect(overall(BY_STATUS)).toEqual({ calls: 10, ok: 8, refused: 2, error: 0, average_ms: 33 });
  });

  it('prints a day the engine counted in UTC as that UTC day, whatever the reader’s zone', () => {
    const expected = new Intl.DateTimeFormat(undefined, { timeZone: 'UTC', month: 'short', day: 'numeric' }).format(
      new Date(`${new Date().getUTCFullYear()}-03-01T00:00:00Z`),
    );
    expect(utcDay(`${new Date().getUTCFullYear()}-03-01`)).toBe(expected);
    expect(utcDay('not a day')).toBe('not a day');
  });
});
