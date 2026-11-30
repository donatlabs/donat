import { afterEach, describe, expect, it, vi } from 'vitest';
import { screen, within } from '@testing-library/react';
import { fireEvent, waitFor } from '@testing-library/react';
import { useLocation } from 'react-router';
import {
  NumbersScreen,
  addsUp,
  chartOf,
  clickedValue,
  dateWindow,
  formatMeasure,
  formatPeriod,
  inOrder,
  paletteArguments,
  queryArguments,
  seriesColor,
  valueFilter,
} from './agent-numbers';
import * as notifyModule from './notify';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Numbers screen: the cubes `list_cubes` gives the role, one described by
 * `describe_cube`, and what `query_cube` answers — the grouped rows for the
 * chart and the table, and the grand total, asked of the engine rather than
 * added up here.
 */

const METRICS = ['list_cubes', 'describe_cube', 'query_cube'];

const CUBE = {
  name: 'order_lines',
  base_object: 'order_item',
  measures: ['revenue', 'line_count'],
  dimensions: ['status'],
  time_dimensions: ['ordered_at'],
};

const DESCRIBED = {
  name: 'order_lines',
  description: 'Order lines sold, and what they earned.',
  base_object: 'order_item',
  rows: 'shared',
  measures: [
    { name: 'revenue', description: 'What the lines earned, in US dollars.', expression: 'sum(line_total)', type: 'numeric' },
    { name: 'line_count', expression: 'count(*)', type: 'int8' },
  ],
  dimensions: [{ name: 'status', expression: 'order.status', type: 'text' }],
  time_dimensions: [{ name: 'ordered_at', expression: 'order.created_at', type: 'timestamptz', time_zone: 'UTC' }],
};

const GROUPED = {
  columns: ['ordered_at__day', 'status', 'revenue', 'line_count'],
  rows: [
    { ordered_at__day: '2026-11-09T00:00:00', status: 'delivered', revenue: 770, line_count: 2 },
    { ordered_at__day: '2026-11-10T00:00:00', status: 'shipped', revenue: 1510.5, line_count: 3 },
  ],
  row_count: 2,
  truncated: false,
};

const TOTAL = { columns: ['revenue', 'line_count'], rows: [{ revenue: 2280.5, line_count: 5 }], row_count: 1, truncated: false };

const answers = {
  list_cubes: () => ok({ cubes: [CUBE] }),
  describe_cube: () => ok(DESCRIBED),
  query_cube: (args: Record<string, unknown>) => ok(args.dimensions || args.time_dimension ? GROUPED : TOTAL),
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('NumbersScreen', () => {
  it('shows a loading state while the cubes are listed', async () => {
    stubMcp({ tools: METRICS, calls: { list_cubes: () => 'pending' } });
    renderAgent(<NumbersScreen />);
    await screen.findByRole('heading', { name: 'Numbers' });
    expect(screen.getAllByRole('status')[0]!.textContent).toMatch(/loading/i);
  });

  it('asks the engine for the grouped rows and for the grand total, and shows both', async () => {
    const { sent } = stubMcp({ tools: METRICS, calls: answers });
    renderAgent(<NumbersScreen />);

    const tiles = await screen.findByTestId('numbers-tiles');
    await within(tiles).findByText('2,280.5');
    expect(within(tiles).getByText('5')).toBeTruthy();
    expect(within(tiles).getByText('What the lines earned, in US dollars.')).toBeTruthy();

    const table = await screen.findByTestId('numbers-table');
    expect(await within(table).findByText('delivered')).toBeTruthy();
    expect(within(table).getByText('1,510.5')).toBeTruthy();
    // The total row is the engine's grand total, not a sum made here.
    expect(within(table).getByText('Total')).toBeTruthy();

    expect(callsOf(sent, 'query_cube').map((call) => call.arguments)).toEqual(
      expect.arrayContaining([
        { cube: 'order_lines', measures: ['revenue', 'line_count'], dimensions: ['status'], time_dimension: 'ordered_at:day', order_by: ['ordered_at:desc'] },
        { cube: 'order_lines', measures: ['revenue', 'line_count'] },
      ]),
    );
    expect(callsOf(sent, 'describe_cube')[0]?.arguments).toEqual({ name: 'order_lines' });
    // Whose rows the cube counts is the header's badge, in the words Calls and Unanswered use.
    expect(screen.getByTestId('numbers-whose').textContent).toBe('Everyone’s');
    const total = table.querySelector('tfoot tr') as HTMLElement;
    expect(within(total).getAllByRole('cell').map((cell) => cell.textContent)).toEqual(['Total', '', '2,280.5', '5']);
  });

  it('waits for the cubes with the list skeleton, not a spinner', async () => {
    stubMcp({ tools: METRICS, calls: { list_cubes: () => 'pending' } });
    renderAgent(<NumbersScreen />);
    expect(await screen.findByTestId('screen-skeleton')).toBeTruthy();
    expect(document.querySelector('[data-slot="spinner"]')).toBeNull();
  });

  it('says a cube counts only the person’s own rows in the badge every screen uses', async () => {
    stubMcp({ tools: METRICS, calls: { ...answers, describe_cube: () => ok({ ...DESCRIBED, rows: 'own' }) } });
    renderAgent(<NumbersScreen />);
    expect((await screen.findByTestId('numbers-whose')).textContent).toBe('Only yours');
    expect(within(screen.getByTestId('numbers-about')).getByText(/your own rows only/)).toBeTruthy();
  });

  it('never describes a newly chosen cube with the one before it', async () => {
    const OTHER = { ...CUBE, name: 'pets', base_object: 'pet', measures: ['pet_count'], dimensions: [], time_dimensions: [] };
    stubMcp({
      tools: METRICS,
      calls: {
        ...answers,
        list_cubes: () => ok({ cubes: [CUBE, OTHER] }),
        describe_cube: (args) => (args.name === 'pets' ? 'pending' : ok(DESCRIBED)),
      },
    });
    renderAgent(<NumbersScreen />);
    await within(await screen.findByTestId('numbers-about')).findByText(DESCRIBED.description);
    const trigger = screen.getByTestId('numbers-cube');
    fireEvent.pointerDown(trigger, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseDown(trigger, { button: 0 });
    fireEvent.click(trigger);
    const option = await screen.findByRole('option', { name: 'pets' });
    fireEvent.pointerDown(option, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseDown(option, { button: 0 });
    fireEvent.pointerUp(option, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseUp(option, { button: 0 });
    fireEvent.click(option);
    await waitFor(() => expect(screen.getByTestId('numbers-about').textContent).toContain('pet'));
    expect(screen.getByTestId('numbers-about').textContent).not.toContain(DESCRIBED.description);
    expect(screen.queryByTestId('numbers-whose')).toBeNull();
  });

  it('says what the engine said when it refuses the question', async () => {
    stubMcp({
      tools: METRICS,
      calls: { ...answers, query_cube: () => refuse("Unknown measure 'refunds' in cube 'order_lines'.") },
    });
    renderAgent(<NumbersScreen />);
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('The engine refused the question');
    expect(alert.textContent).toContain("Unknown measure 'refunds'");
  });

  it('says no number is declared for the role when it is given no cube', async () => {
    const { sent } = stubMcp({ tools: METRICS, calls: { list_cubes: () => ok({ cubes: [] }) } });
    renderAgent(<NumbersScreen />);
    expect((await screen.findByTestId('numbers-empty')).textContent).toMatch(/no number is declared for your role/i);
    expect(callsOf(sent, 'query_cube')).toEqual([]);
  });

  it('is not offered to a role the metric tools are not published to', async () => {
    stubMcp({ tools: ['get_instructions'] });
    renderAgent(<NumbersScreen />);
    await screen.findByText('Your role is not given this screen');
  });
});

describe('a cube question', () => {
  const ask = { cube: 'order_lines', measures: ['revenue'], dimension: 'status', grain: '__none__' };

  it('asks for the biggest groups first when there is no time', () => {
    expect(queryArguments(ask, CUBE, true)).toEqual({
      cube: 'order_lines',
      measures: ['revenue'],
      dimensions: ['status'],
      order_by: ['revenue:desc'],
    });
  });

  it('asks for the newest periods first, and draws them oldest first', () => {
    expect(queryArguments({ ...ask, grain: 'day' }, CUBE, true)).toEqual({
      cube: 'order_lines',
      measures: ['revenue'],
      dimensions: ['status'],
      time_dimension: 'ordered_at:day',
      order_by: ['ordered_at:desc'],
    });
    const newestFirst = {
      columns: ['ordered_at__day', 'status', 'revenue'],
      rows: [
        { ordered_at__day: '2026-11-29T00:00:00', status: 'placed', revenue: 1 },
        { ordered_at__day: '2026-11-29T00:00:00', status: 'shipped', revenue: 2 },
        { ordered_at__day: '2026-11-28T00:00:00', status: 'placed', revenue: 3 },
      ],
      row_count: 3,
      truncated: true,
    };
    expect(inOrder(newestFirst, CUBE).rows.map((row) => [row.ordered_at__day, row.status])).toEqual([
      ['2026-11-28T00:00:00', 'placed'],
      ['2026-11-29T00:00:00', 'placed'],
      ['2026-11-29T00:00:00', 'shipped'],
    ]);
  });

  it('asks for the grand total with nothing but the measures', () => {
    expect(queryArguments({ ...ask, grain: 'week' }, CUBE, false)).toEqual({ cube: 'order_lines', measures: ['revenue'] });
  });

  it('prints numbers and periods the way the tiles and the axis do', () => {
    expect(formatMeasure(11520)).toBe('11,520');
    expect(formatMeasure('1510.456')).toBe('1,510.46');
    expect(formatMeasure(null)).toBe('–');
    expect(formatPeriod('2026-11-09T00:00:00', 'day')).toBe('Nov 9');
    expect(formatPeriod('2026-11-01T00:00:00', 'month')).toBe('Nov 2026');
  });
});

describe('the chart’s series', () => {
  it('keeps a value literally "Other" or "None" apart from the folded rest and from nulls', () => {
    const values = ['a', 'b', 'c', 'd', 'Other', 'None', null, 'e'];
    const result = {
      columns: ['ordered_at__day', 'status', 'revenue'],
      rows: values.map((status, index) => ({ ordered_at__day: '2026-11-09T00:00:00', status, revenue: 100 - index })),
      row_count: values.length,
      truncated: false,
    };
    const chart = chartOf(result, CUBE, { cube: 'order_lines', measures: ['revenue'], dimension: 'status', grain: 'day' }, 'revenue')!;
    expect(chart.series.map((entry) => entry.label)).toEqual(['a', 'b', 'c', 'd', 'Other', 'Other']);
    expect(new Set(chart.series.map((entry) => entry.id)).size).toBe(6);
    // The value "Other" keeps its own figure; the folded rest is "None", null and "e".
    expect(chart.sums).toEqual([100, 99, 98, 97, 96, 95 + 94 + 93]);
  });
});

describe('a value’s colour', () => {
  const rowsOf = (values: string[]) => ({
    columns: ['ordered_at__day', 'status', 'revenue'],
    rows: values.map((status, index) => ({ ordered_at__day: '2026-11-09T00:00:00', status, revenue: 100 - index })),
    row_count: values.length,
    truncated: false,
  });
  const asked = { cube: 'order_lines', measures: ['revenue'], dimension: 'status', grain: 'day' };
  const colourOf = (chart: ReturnType<typeof chartOf>, label: string) => chart!.series.find((entry) => entry.label === label)!.color;

  it('stays with the value whatever else the period holds, and wherever it ranks', () => {
    const order = ['v:cancelled', 'v:delivered', 'v:placed', 'v:shipped'];
    // "placed" first in one period, third in another, alone in a third.
    const week = chartOf(rowsOf(['placed', 'shipped', 'delivered']), CUBE, asked, 'revenue', order);
    const month = chartOf(rowsOf(['delivered', 'shipped', 'placed', 'cancelled']), CUBE, asked, 'revenue', order);
    const day = chartOf(rowsOf(['placed']), CUBE, asked, 'revenue', order);
    expect(colourOf(week, 'placed')).toBe('var(--chart-3)');
    expect(colourOf(month, 'placed')).toBe('var(--chart-3)');
    expect(colourOf(day, 'placed')).toBe('var(--chart-3)');
    expect(colourOf(month, 'cancelled')).toBe('var(--chart-1)');
    // Four values of the cube, four colours.
    expect(new Set(month!.series.map((entry) => entry.color)).size).toBe(4);
  });

  it('comes from the value’s own name where the cube’s values could not be read, and the rest is muted', () => {
    const one = chartOf(rowsOf(['placed', 'shipped']), CUBE, asked, 'revenue');
    const two = chartOf(rowsOf(['shipped', 'returned', 'placed']), CUBE, asked, 'revenue');
    expect(colourOf(one, 'placed')).toBe(colourOf(two, 'placed'));
    expect(seriesColor('\u0000other', null)).toBe('var(--muted-foreground)');
    expect(seriesColor('measure:revenue', null)).toBe('var(--chart-1)');
  });

  it('is asked of the whole cube once, and kept when the period changes', async () => {
    const PALETTE = {
      columns: ['status', 'revenue'],
      rows: [{ status: 'cancelled' }, { status: 'delivered' }, { status: 'shipped' }],
      row_count: 3,
      truncated: false,
    };
    const { sent } = stubMcp({
      tools: METRICS,
      calls: {
        ...answers,
        query_cube: (args) => (args.limit === 100 ? ok(PALETTE) : answers.query_cube(args)),
      },
    });
    renderAgent(<NumbersScreen />, '/?range=30d');
    await within(await screen.findByTestId('numbers-chart')).findByRole('group', { name: 'Show series' });
    // Read afresh each time: the chart is drawn again for another period.
    const dot = (label: string) => {
      const legend = within(screen.getByTestId('numbers-chart')).getByRole('group', { name: 'Show series' });
      const button = [...legend.querySelectorAll('button')].find((entry) => entry.textContent?.startsWith(label))!;
      return (button.querySelector('span[aria-hidden]') as HTMLElement).style.backgroundColor;
    };
    // shipped earns most here, so by rank it would be the first colour; it is the cube's third value.
    expect(dot('delivered')).toBe('var(--chart-2)');
    expect(dot('shipped')).toBe('var(--chart-3)');
    const palette = () => callsOf(sent, 'query_cube').filter((call) => call.arguments?.limit === 100);
    expect(palette().map((call) => call.arguments)).toEqual([paletteArguments('order_lines', 'revenue', 'status')]);
    expect(palette()[0]!.arguments).not.toHaveProperty('time_dimension');
    expect(palette()[0]!.arguments).not.toHaveProperty('filters');

    // Another period asks for its numbers again, and not for the colours.
    const asked = callsOf(sent, 'query_cube').length;
    const trigger = screen.getByTestId('numbers-range');
    fireEvent.pointerDown(trigger, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseDown(trigger, { button: 0 });
    fireEvent.click(trigger);
    const option = await screen.findByRole('option', { name: 'Last 7 days' });
    fireEvent.pointerDown(option, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseDown(option, { button: 0 });
    fireEvent.pointerUp(option, { pointerType: 'mouse', button: 0 });
    fireEvent.mouseUp(option, { button: 0 });
    fireEvent.click(option);
    await waitFor(() => expect(callsOf(sent, 'query_cube').length).toBeGreaterThan(asked));
    await waitFor(() => expect(dot('shipped')).toBe('var(--chart-3)'));
    expect(palette()).toHaveLength(1);
  });
});

describe('addsUp', () => {
  it('offers a share only of a measure whose groups add up to its total', () => {
    expect(addsUp('sum(line_total)')).toBe(true);
    expect(addsUp('count(*)')).toBe(true);
    expect(addsUp('count_distinct(order_id)')).toBe(false);
    expect(addsUp('count(distinct order_id)')).toBe(false);
    expect(addsUp('avg(line_total)')).toBe(false);
    expect(addsUp(undefined)).toBe(false);
  });
});

describe('a question kept in the URL', () => {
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

  const PREVIOUS = { columns: ['revenue', 'line_count'], rows: [{ revenue: 1140.25, line_count: 10 }], row_count: 1, truncated: false };

  /** The engine, telling the previous period's totals from this one's by the window's filters. */
  function windowed(range: string) {
    const window = dateWindow(range)!;
    return {
      ...answers,
      query_cube: (args: Record<string, unknown>) =>
        args.dimensions || args.time_dimension
          ? ok(GROUPED)
          : ok((args.filters as string[] | undefined)?.includes(`ordered_at:gte:${window.previous.start}`) ? PREVIOUS : TOTAL),
    };
  }

  it('asks what the link names: the measures, the grouping, the grain, the period and the filters', async () => {
    const window = dateWindow('30d')!.current;
    const { sent } = stubMcp({ tools: METRICS, calls: windowed('30d') });
    renderAgent(<NumbersScreen />, '/?m=revenue&by=&grain=week&range=30d&f=status:eq:delivered');
    await within(await screen.findByTestId('numbers-tiles')).findByText('2,280.5');
    expect(callsOf(sent, 'query_cube').map((call) => call.arguments)).toEqual(
      expect.arrayContaining([
        {
          cube: 'order_lines',
          measures: ['revenue'],
          time_dimension: `ordered_at:week:${window.start},${window.end}`,
          filters: ['status:eq:delivered'],
          order_by: ['ordered_at:desc'],
        },
        {
          cube: 'order_lines',
          measures: ['revenue'],
          filters: ['status:eq:delivered', `ordered_at:gte:${window.start}`, `ordered_at:lt:${window.end}`],
        },
      ]),
    );
    expect(within(screen.getByTestId('numbers-chips')).getByTestId('filter-chip').textContent).toBe('status:= delivered');
  });

  it('asks a new period at once, and compares each tile with the period before', async () => {
    const { sent } = stubMcp({ tools: METRICS, calls: windowed('7d') });
    renderAgent(
      <>
        <NumbersScreen />
        <Location />
      </>,
    );
    await within(await screen.findByTestId('numbers-tiles')).findByText('2,280.5');
    // Everything: nothing to compare with.
    expect(screen.queryByTestId('numbers-comparison')).toBeNull();
    await choose('numbers-range', 'Last 7 days');
    await waitFor(() => expect(at).toBe('/?range=7d'));
    const window = dateWindow('7d')!;
    await waitFor(() =>
      expect(callsOf(sent, 'query_cube').some((call) => call.arguments?.time_dimension === `ordered_at:day:${window.current.start},${window.current.end}`)).toBe(
        true,
      ),
    );
    const tiles = screen.getByTestId('numbers-tiles');
    await waitFor(() => expect(within(tiles).getAllByTestId('numbers-comparison')).toHaveLength(2));
    const [revenue, lines] = within(tiles).getAllByTestId('numbers-comparison');
    expect(revenue!.textContent).toBe('Up100%vs previous 7 days');
    expect(lines!.textContent).toBe('Down50%vs previous 7 days');
  });

  it('draws each tile’s course over the periods, asked of the engine without the grouping', async () => {
    const { sent } = stubMcp({ tools: METRICS, calls: answers });
    renderAgent(<NumbersScreen />);
    const tiles = await screen.findByTestId('numbers-tiles');
    await waitFor(() => expect(within(tiles).getAllByTestId('numbers-sparkline')).toHaveLength(2));
    expect(callsOf(sent, 'query_cube').map((call) => call.arguments)).toEqual(
      expect.arrayContaining([
        { cube: 'order_lines', measures: ['revenue', 'line_count'], time_dimension: 'ordered_at:day', order_by: ['ordered_at:desc'] },
      ]),
    );
  });

  it('writes what is asked to the URL, leaving the cube’s defaults out', async () => {
    stubMcp({ tools: METRICS, calls: answers });
    renderAgent(
      <>
        <NumbersScreen />
        <Location />
      </>,
    );
    await screen.findByTestId('numbers-tiles');
    expect(at).toBe('/');
    await choose('numbers-dimension', 'Nothing');
    expect(at).toBe('/');
    fireEvent.click(screen.getByTestId('numbers-run'));
    await waitFor(() => expect(at).toBe('/?by='));
  });

  it('narrows the numbers to a value from the table, and lets go of it from its chip', async () => {
    const { sent } = stubMcp({ tools: METRICS, calls: answers });
    renderAgent(
      <>
        <NumbersScreen />
        <Location />
      </>,
    );
    const table = await screen.findByTestId('numbers-table');
    fireEvent.click(await within(table).findByRole('button', { name: 'Only status = delivered' }));
    await waitFor(() => expect(at).toBe('/?f=status%3Aeq%3Adelivered'));
    await waitFor(() =>
      expect(callsOf(sent, 'query_cube').at(-1)?.arguments?.filters).toEqual(['status:eq:delivered']),
    );
    const chips = screen.getByTestId('numbers-chips');
    fireEvent.click(within(chips).getByRole('button', { name: 'Remove the filter status' }));
    await waitFor(() => expect(at).toBe('/'));
  });

  it('drops a cube or a member the role is not offered, and says so', async () => {
    const info = vi.spyOn(notifyModule.notify, 'info').mockImplementation(() => {});
    const { sent } = stubMcp({ tools: METRICS, calls: answers });
    renderAgent(
      <>
        <NumbersScreen />
        <Location />
      </>,
      '/?m=revenue,refunds',
    );
    await screen.findByTestId('numbers-tiles');
    await waitFor(() => expect(at).toBe('/?m=revenue'));
    expect(info).toHaveBeenCalledWith('Part of the link is not offered to your role', 'Left out: refunds.');
    expect(callsOf(sent, 'query_cube').every((call) => !(call.arguments!.measures as string[]).includes('refunds'))).toBe(true);
    info.mockRestore();
  });

  it('drops a cube the role is not offered, and its members with it', async () => {
    const info = vi.spyOn(notifyModule.notify, 'info').mockImplementation(() => {});
    stubMcp({ tools: METRICS, calls: answers });
    renderAgent(
      <>
        <NumbersScreen />
        <Location />
      </>,
      '/?cube=salaries&m=total',
    );
    await waitFor(() => expect(info).toHaveBeenCalledWith('That cube is not offered to your role', expect.any(String)));
    await waitFor(() => expect(at).toBe('/'));
    await screen.findByTestId('numbers-tiles');
    // Said once: its member `total` is not reported again as missing from the first cube.
    expect(info).toHaveBeenCalledTimes(1);
    info.mockRestore();
  });

  it('adds a filter from a dimension’s top values, asked only while the popover is open', async () => {
    const TWO = { ...CUBE, dimensions: ['status', 'channel'] };
    const top = (dimension: string) => ({
      columns: [dimension, 'revenue'],
      rows:
        dimension === 'channel'
          ? [
              { channel: 'web', revenue: 2000 },
              { channel: null, revenue: 80.5 },
            ]
          : [{ status: 'delivered', revenue: 770 }],
      row_count: 1,
      truncated: false,
    });
    const { sent } = stubMcp({
      tools: METRICS,
      calls: {
        ...answers,
        list_cubes: () => ok({ cubes: [TWO] }),
        query_cube: (args) => (args.limit === 20 ? ok(top((args.dimensions as string[])[0]!)) : answers.query_cube(args)),
      },
    });
    renderAgent(
      <>
        <NumbersScreen />
        <Location />
      </>,
    );
    await within(await screen.findByTestId('numbers-tiles')).findByText('2,280.5');
    const topAsked = () => callsOf(sent, 'query_cube').filter((call) => call.arguments?.limit === 20);
    expect(topAsked()).toEqual([]);

    fireEvent.click(screen.getByTestId('numbers-add-filter'));
    const popover = await screen.findByTestId('numbers-add-filter-popover');
    await waitFor(() => expect(topAsked().map((call) => call.arguments)).toEqual([
      { cube: 'order_lines', measures: ['revenue'], dimensions: ['status'], order_by: ['revenue:desc'], limit: 20 },
    ]));
    await within(popover).findByRole('button', { name: 'Only status = delivered' });

    await choose('numbers-filter-dimension', 'channel');
    await waitFor(() => expect(topAsked().at(-1)?.arguments?.dimensions).toEqual(['channel']));
    const web = await within(popover).findByRole('button', { name: 'Only channel = web' });
    expect(web.textContent).toContain('2,000');
    expect(within(popover).getByRole('button', { name: 'Only channel empty' })).toBeTruthy();
    fireEvent.click(web);

    // The same chip a row or a bar gives, and the question narrowed by it.
    await waitFor(() => expect(at).toBe('/?f=channel%3Aeq%3Aweb'));
    expect(within(screen.getByTestId('numbers-chips')).getByTestId('filter-chip').textContent).toBe('channel:= web');
    await waitFor(() => expect(callsOf(sent, 'query_cube').at(-1)?.arguments?.filters).toEqual(['channel:eq:web']));
    await waitFor(() => expect(screen.queryByTestId('numbers-add-filter-popover')).toBeNull());

    // Open again: the value already on is not offered twice.
    fireEvent.click(screen.getByTestId('numbers-add-filter'));
    await choose('numbers-filter-dimension', 'channel');
    expect(await screen.findByRole('button', { name: 'Only channel = web' })).toBeDisabled();
  });

  it('copies a link to the numbers as they are asked', async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal('navigator', { ...navigator, clipboard: { writeText } });
    stubMcp({ tools: METRICS, calls: answers });
    renderAgent(<NumbersScreen />, '/?range=30d&by=');
    const button = await screen.findByTestId('numbers-copy-link');
    fireEvent.click(button);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(`${window.location.origin}/?range=30d&by=`));
    // The shared copy button: it says so on itself, as every copy in the panel does.
    await waitFor(() => expect(button.textContent).toContain('Copied'));
  });
});

describe('a period and a drill-down, in arguments', () => {
  it('counts whole days back from today, and the same number before them', () => {
    const today = new Date(2026, 10, 30, 15, 0);
    expect(dateWindow('7d', today)).toEqual({
      current: { start: '2026-11-24', end: '2026-12-01' },
      previous: { start: '2026-11-17', end: '2026-11-24' },
      days: 7,
    });
    expect(dateWindow('mtd', today)?.current).toEqual({ start: '2026-11-01', end: '2026-12-01' });
    expect(dateWindow('ytd', today)?.current.start).toBe('2026-01-01');
    expect(dateWindow('all', today)).toBeUndefined();
  });

  it('bounds the grouped question by its time dimension and the totals by two filters', () => {
    const window = { start: '2026-11-01', end: '2026-12-01' };
    const ask = { cube: 'order_lines', measures: ['revenue'], dimension: 'status', grain: '__none__', window, filters: ['status:is_null'] };
    expect(queryArguments(ask, CUBE, true)).toEqual({
      cube: 'order_lines',
      measures: ['revenue'],
      dimensions: ['status'],
      filters: ['status:is_null', 'ordered_at:gte:2026-11-01', 'ordered_at:lt:2026-12-01'],
      order_by: ['revenue:desc'],
    });
    // A cube with no time dimension has no period to bound.
    expect(queryArguments(ask, { ...CUBE, time_dimensions: [] }, false)).toEqual({
      cube: 'order_lines',
      measures: ['revenue'],
      filters: ['status:is_null'],
    });
  });

  it('narrows to a value, a missing one as empty, and never to the folded rest', () => {
    expect(valueFilter('status', 'delivered')).toBe('status:eq:delivered');
    expect(valueFilter('status', null)).toBe('status:is_null');
    const result = {
      columns: ['ordered_at__day', 'status', 'revenue'],
      rows: ['a', 'b', 'c', 'd', 'e', 'f', null].map((status, index) => ({ ordered_at__day: '2026-11-09T00:00:00', status, revenue: 100 - index })),
      row_count: 7,
      truncated: false,
    };
    const chart = chartOf(result, CUBE, { cube: 'order_lines', measures: ['revenue'], dimension: 'status', grain: 'day' }, 'revenue')!;
    expect(clickedValue(chart, 's0', {})).toEqual({ value: 'a' });
    expect(clickedValue(chart, 's5', {})).toBeUndefined();
    // Grouped by the dimension alone the result has no time column, so the axis is the dimension.
    const flat = chartOf({ ...result, columns: ['status', 'revenue'] }, { ...CUBE, time_dimensions: [] }, { cube: 'order_lines', measures: ['revenue'], dimension: 'status', grain: '__none__' }, 'revenue')!;
    expect(clickedValue(flat, 's0', { x: 'v:b' })).toEqual({ value: 'b' });
    expect(clickedValue(flat, 's0', { x: '\u0000null' })).toEqual({ value: null });
  });
});
