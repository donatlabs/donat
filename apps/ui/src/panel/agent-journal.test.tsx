import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { CALL_STATUS as STATUS, averageTime as formatDuration, outcomesPerDay, sumTotals as overall, utcDay } from './call-outcomes';
import { JournalScreen, filterArguments, groupFilter } from './agent-journal';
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

describe('the calls, narrowed', () => {
  const PERSON = CALL.subject;

  it('asks for what the URL names, and says each filter as a chip that removes it', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      `/?tool=mark_pet_sold&subject=${PERSON}&role=staff&surface=mcp&status=refused`,
    );
    await callsTable();
    const asked = callsOf(sent, 'list_calls')[0]!.arguments!;
    expect(asked).toMatchObject({ tool: 'mark_pet_sold', subject: PERSON, role: 'staff', surface: 'mcp', status: 'refused' });
    const chips = screen.getByTestId('journal-chips');
    // The outcome has its own select beside the list: no chip says it twice.
    expect(within(chips).getAllByTestId('filter-chip').map((chip) => chip.textContent)).toEqual([
      'Tool or operation:mark_pet_sold',
      `Person:${PERSON}`,
      'Role:staff',
      'Surface:MCP',
    ]);
    fireEvent.click(within(chips).getByRole('button', { name: 'Remove the filter Tool or operation' }));
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.tool).toBeUndefined());
    expect(at).not.toContain('tool=');
    expect(at).toContain('role=staff');
    fireEvent.click(within(screen.getByTestId('journal-chips')).getByRole('button', { name: 'Clear all' }));
    await waitFor(() => expect(screen.queryByTestId('journal-chips')).toBeNull());
    expect(at).toBe('/');
  });

  it('never sends an outcome or a surface the engine does not know', () => {
    expect(filterArguments({ status: 'broken', surface: 'smtp', tool: 'x' })).toEqual({ tool: 'x' });
    // A name every object has is not an outcome.
    expect(filterArguments({ status: 'toString' })).toEqual({});
    expect(filterArguments({ status: 'refused', role: 'staff' }, { status: false })).toEqual({ role: 'staff' });
  });

  it('narrows to a tool or a person from the row, without opening the call', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
    );
    const rows = bodyRows(await callsTable());
    fireEvent.click(within(rows[1]!).getByRole('link', { name: 'Only this tool’s calls' }));
    await waitFor(() => expect(at).toBe('/?tool=mark_pet_sold'));
    await waitFor(() => expect(callsOf(sent, 'list_calls').at(-1)?.arguments?.tool).toBe('mark_pet_sold'));
    // Narrowed to it, the row no longer offers it.
    const narrowed = bodyRows(await callsTable());
    expect(within(narrowed[1]!).queryByRole('link', { name: 'Only this tool’s calls' })).toBeNull();
    fireEvent.click(within(narrowed[0]!).getByRole('link', { name: 'Only this person’s calls' }));
    await waitFor(() => expect(at).toBe(`/?tool=mark_pet_sold&subject=${PERSON}`));
  });

  it('offers the same links in the phone list, beside the call and the person', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(<JournalScreen />);
    await callsTable();
    const items = within(screen.getByTestId('journal-calls')).getAllByRole('listitem');
    expect(within(items[1]!).getByRole('link', { name: 'Only this tool’s calls' }).getAttribute('href')).toBe('/?tool=mark_pet_sold');
    expect(within(items[1]!).getByRole('link', { name: 'Only this person’s calls' }).getAttribute('href')).toBe(`/?subject=${PERSON}`);
  });

  it('narrows to the open call’s role, tool or person from its inspector, keeping it open', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      '/?call=c2',
    );
    const inspector = await screen.findByTestId('journal-inspector');
    await waitFor(() => expect(inspector.textContent).toContain('permission-error'));
    fireEvent.click(within(inspector).getByRole('link', { name: 'Only this role’s calls' }));
    await waitFor(() => expect(at).toBe('/?call=c2&role=staff'));
    expect(within(screen.getByTestId('journal-inspector')).getByRole('link', { name: 'Only this tool’s calls' })).toBeTruthy();
    expect(within(screen.getByTestId('journal-inspector')).getByRole('link', { name: 'Only this person’s calls' })).toBeTruthy();
  });

  it('drafts filters in the sheet from what was called in the window, and applies them together', async () => {
    const { sent } = stubMcp({
      tools: JOURNAL_TOOLS,
      calls: {
        ...answers,
        call_totals: (args) => {
          const by = (args.by as string[]).join(',');
          if (by === 'role') return ok({ totals: [{ role: 'staff', calls: 3 }, { role: 'manager', calls: 1 }], next: null });
          if (by === 'person') return ok({ totals: [{ person: PERSON, calls: 3 }, { person: null, calls: 1 }], next: null });
          return answers.call_totals(args);
        },
      },
    });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
    );
    await callsTable();
    // Nothing is asked for the sheet until it opens.
    expect(callsOf(sent, 'call_totals')).toEqual([]);
    fireEvent.click(screen.getByTestId('journal-filters'));
    const sheet = await screen.findByTestId('journal-filters-sheet');
    await waitFor(() =>
      expect(callsOf(sent, 'call_totals').map((call) => (call.arguments!.by as string[])[0]).sort()).toEqual(['person', 'role', 'tool']),
    );
    const window = callsOf(sent, 'call_totals')[0]!.arguments!;
    expect(window.to).toBe(callsOf(sent, 'list_calls')[0]!.arguments!.to);
    await waitFor(() => expect(within(sheet).getByTestId('filter-role-search')).toBeTruthy());
    await choose('filter-surface-select', 'MCP');
    await choose('filter-status-select', 'Refused');
    const role = within(sheet).getByTestId('filter-role-search');
    // A person opens the list with the arrow key, then types to narrow it.
    fireEvent.keyDown(role, { key: 'ArrowDown' });
    fireEvent.input(role, { target: { value: 'man' } });
    expect(screen.queryByRole('option', { name: 'staff' })).toBeNull();
    fireEvent.click(await screen.findByRole('option', { name: 'manager' }));
    // Drafted, not applied.
    expect(at).toBe('/');
    fireEvent.click(within(sheet).getByRole('button', { name: 'Apply' }));
    await waitFor(() => expect(at).toBe('/?status=refused&role=manager&surface=mcp'));
    await waitFor(() =>
      expect(callsOf(sent, 'list_calls').at(-1)?.arguments).toMatchObject({ role: 'manager', status: 'refused', surface: 'mcp' }),
    );
    expect(screen.getByTestId('journal-filters').textContent).toContain('3');
  });

  it('asks about the window a link names, says it, and drops it for a preset', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      `/?subject=${PERSON}&from=2026-11-29T12:50:00.000Z&to=2026-11-29T13:01:00.000Z`,
    );
    await callsTable();
    expect(callsOf(sent, 'list_calls')[0]!.arguments).toMatchObject({
      subject: PERSON,
      from: '2026-11-29T12:50:00.000Z',
      to: '2026-11-29T13:01:00.000Z',
    });
    const chips = screen.getByTestId('journal-chips');
    expect(within(chips).getAllByTestId('filter-chip')[0]!.textContent).toMatch(/^Between:/);
    fireEvent.click(within(chips).getByRole('button', { name: 'Remove the filter Between' }));
    await waitFor(() => expect(at).toBe(`/?subject=${PERSON}`));
    await waitFor(() => {
      const asked = callsOf(sent, 'list_calls').at(-1)!.arguments!;
      expect((new Date(String(asked.to)).getTime() - new Date(String(asked.from)).getTime()) / 86_400_000).toBe(7);
    });
  });

  it('clears every filter and the window in one step from the empty list', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, list_calls: () => ok({ calls: [], next: null }) } });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      '/?tool=nothing&status=error&range=30d',
    );
    const empty = await screen.findByTestId('journal-calls-empty');
    expect(empty.textContent).toContain('for these filters');
    fireEvent.click(within(empty).getByRole('button', { name: 'Show everything kept' }));
    await waitFor(() => expect(at).toBe('/?range=all'));
    expect(callsOf(sent, 'list_calls').at(-1)?.arguments).not.toHaveProperty('tool');
  });
});

describe('the totals, as a dashboard', () => {
  it('draws the calls per day by outcome, over every day of the window', async () => {
    const { sent } = stubMcp({
      tools: JOURNAL_TOOLS,
      calls: {
        ...answers,
        call_totals: (args) =>
          (args.by as string[]).join(',') === 'day,status'
            ? ok({ totals: [{ day: '2026-11-29', status: 'refused', calls: 2, ok: 0, refused: 2, error: 0, average_ms: 5 }], next: null })
            : answers.call_totals(args),
      },
    });
    renderAgent(<JournalScreen />, '/?view=totals');
    const card = await screen.findByTestId('journal-daily');
    await waitFor(() => expect(within(card).getByRole('group', { name: 'Show series' })).toBeTruthy());
    expect(within(card).getByRole('button', { name: /Refused/ }).textContent).toContain('2');
    const daily = callsOf(sent, 'call_totals').find((call) => (call.arguments!.by as string[]).join(',') === 'day,status')!;
    expect(daily.arguments!.limit).toBe(1000);
  });

  it('says so when the window has no calls to draw', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: { ...answers, call_totals: () => ok({ totals: [], next: null }) } });
    renderAgent(<JournalScreen />, '/?view=totals');
    const card = await screen.findByTestId('journal-daily');
    await waitFor(() => expect(card.textContent).toContain('No calls in this window.'));
  });

  it('filters the breakdown by outcome from a tile, and keeps the tiles and the chart whole', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      '/?view=totals',
    );
    const tiles = await screen.findByTestId('journal-tiles');
    await waitFor(() => expect(tiles.textContent).toContain('80% of calls'));
    const refused = within(tiles).getAllByTestId('journal-tile').find((tile) => tile.textContent?.includes('Refused'))!;
    fireEvent.click(refused);
    await waitFor(() => expect(at).toBe('/?view=totals&status=refused'));
    expect(refused).toHaveAttribute('aria-pressed', 'true');
    await waitFor(() => {
      const groups = callsOf(sent, 'call_totals').filter((call) => (call.arguments!.by as string[]).join(',') === 'tool');
      expect(groups.at(-1)?.arguments?.status).toBe('refused');
    });
    // The outcome tiles and the daily chart still count every outcome.
    for (const call of callsOf(sent, 'call_totals').filter((entry) => (entry.arguments!.by as string[])[0] !== 'tool')) {
      expect(call.arguments).not.toHaveProperty('status');
    }
    expect(screen.getByTestId('journal-groups').textContent).toContain('Share of refused');
    // Clicking it again shows every outcome.
    fireEvent.click(refused);
    await waitFor(() => expect(at).toBe('/?view=totals'));
  });

  it('opens a group’s calls, and every call the totals count, in the list', async () => {
    stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      '/?view=totals&status=refused&range=30d',
    );
    const card = await screen.findByTestId('journal-groups');
    await waitFor(() => expect(bodyRows(card)).toHaveLength(2));
    const link = within(bodyRows(card)[1]!).getByTestId('group-link');
    expect(link.getAttribute('href')).toBe('/?status=refused&range=30d&tool=mark_pet_sold');
    expect(screen.getByTestId('journal-view-calls').getAttribute('href')).toBe('/?status=refused&range=30d');
    fireEvent.click(link);
    await waitFor(() => expect(at).toBe('/?status=refused&range=30d&tool=mark_pet_sold'));
    expect(await screen.findByTestId('journal-calls')).toBeTruthy();
  });

  it('keeps the grouping in the URL', async () => {
    const { sent } = stubMcp({ tools: JOURNAL_TOOLS, calls: answers });
    renderAgent(
      <>
        <JournalScreen />
        <Location />
      </>,
      '/?view=totals&by=role',
    );
    await screen.findByTestId('journal-groups');
    await waitFor(() => expect(callsOf(sent, 'call_totals').some((call) => (call.arguments!.by as string[])[0] === 'role')).toBe(true));
    await choose('journal-by', 'Surface');
    await waitFor(() => expect(at).toBe('/?view=totals&by=surface'));
  });

  it('knows which filter of the list a group is, and a day is that UTC day', () => {
    expect(groupFilter('tool', 'query_cube')).toEqual({ tool: 'query_cube' });
    expect(groupFilter('person', 'u1')).toEqual({ subject: 'u1' });
    expect(groupFilter('day', '2026-11-29')).toEqual({
      from: '2026-11-29T00:00:00.000Z',
      to: '2026-11-30T00:00:00.000Z',
      range: null,
    });
    expect(groupFilter('x-donat-team-id', 'floor')).toBeNull();
    expect(groupFilter('tool', null)).toBeNull();
  });

  it('counts each day of the window, an empty one as nothing', () => {
    const points = outcomesPerDay(
      [
        { day: '2026-11-29', status: 'ok', calls: 3, ok: 3, refused: 0, error: 0, average_ms: 1 },
        { day: '2026-11-29', status: 'error', calls: 1, ok: 0, refused: 0, error: 1, average_ms: 1 },
      ],
      ['2026-11-28', '2026-11-29'],
    );
    expect(points.map((point) => [point.ok, point.refused, point.error])).toEqual([
      [0, 0, 0],
      [3, 0, 1],
    ]);
  });
});
