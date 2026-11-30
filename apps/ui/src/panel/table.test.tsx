import { describe, expect, it, vi } from 'vitest';
import { createPortal } from 'react-dom';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { BreakdownTable, DataTable, ShareBar, type BreakdownColumn, type Column } from './table';

interface Row {
  id: string;
  tool: string;
  who: string;
  status: string;
  when: string;
}

const ROWS: Row[] = [
  { id: 'a', tool: 'query_orders', who: 'support', status: 'Answered', when: 'Nov 30' },
  { id: 'b', tool: 'describe_schema', who: 'sales', status: 'Failed', when: 'Nov 29' },
];

const COLUMNS: Column<Row>[] = [
  { key: 'tool', header: 'Tool', cell: (row) => row.tool, phone: 'title' },
  { key: 'who', header: 'Who', cell: (row) => <button type="button">{row.who}</button>, from: 'md', phone: 'meta' },
  { key: 'status', header: 'Status', cell: (row) => row.status, phone: 'trailing' },
  { key: 'when', header: 'When', cell: (row) => row.when, align: 'end', from: 'lg', phone: 'meta' },
];

const table = () => screen.getByRole('table', { name: 'Calls' });
const list = () => screen.getByRole('list', { name: 'Calls' });

describe('DataTable', () => {
  it('is table-1’s frame: a bordered rounded-lg box, a muted header, pl-3/pr-3 at the edges', () => {
    render(<DataTable label="Calls" columns={COLUMNS} rows={ROWS} rowKey={(row) => row.id} />);
    const frame = table().closest('.rounded-lg')!;
    expect(frame.className).toContain('border');
    expect(frame.className).toContain('md:block');
    expect(table().querySelector('thead')?.className).toContain('bg-muted/40');
    const heads = within(table()).getAllByRole('columnheader');
    expect(heads[0]!.className).toContain('pl-3');
    expect(heads[3]!.className).toContain('pr-3');
    expect(heads[1]!.className).toContain('hidden md:table-cell');
    expect(heads[3]!.className).toContain('text-right');
  });

  it('on a phone is a list whose rows keep their columns as a line of facts', () => {
    render(<DataTable label="Calls" columns={COLUMNS} rows={ROWS} rowKey={(row) => row.id} />);
    expect(list().className).toContain('md:hidden');
    const first = within(list()).getAllByRole('listitem')[0]!;
    expect(first.textContent).toContain('query_orders');
    expect(first.textContent).toContain('Answered');
    expect(first.textContent).toContain('support');
    expect(first.textContent).toContain('Nov 30');
  });

  it('keeps the header while it loads', () => {
    render(<DataTable label="Calls" columns={COLUMNS} rows={undefined} rowKey={(row) => row.id} skeletonRows={3} />);
    expect(within(table()).getAllByRole('columnheader')).toHaveLength(4);
    expect(within(table()).getAllByRole('row')).toHaveLength(4);
    expect(table().closest('[aria-busy]')).not.toBeNull();
    expect(table().querySelectorAll('[data-slot="skeleton"]').length).toBe(12);
  });

  it('says nothing matched inside the frame, with a SearchX and a way out', () => {
    render(
      <DataTable
        label="Calls"
        columns={COLUMNS}
        rows={[]}
        rowKey={(row) => row.id}
        empty={{ title: 'No calls match', description: 'Try a longer window.', action: <button type="button">Show everything kept</button> }}
      />,
    );
    const cell = within(table()).getByText('No calls match').closest('td')!;
    expect(cell.getAttribute('colspan')).toBe('4');
    expect(cell.querySelector('svg')?.getAttribute('class')).toContain('lucide-search-x');
    expect(within(table()).getByRole('button', { name: 'Show everything kept' })).toBeTruthy();
  });

  /** Regression: a column's `align-top` lifted its header above the others in the header row. */
  it('centres every header and draws it in the header colour, whatever its column does to its cells', () => {
    const columns = [
      { key: 'when', header: 'When', cell: (row: { id: string }) => row.id, className: 'w-36 align-top text-muted-foreground' },
      { key: 'what', header: 'What', cell: (row: { id: string }) => row.id },
    ];
    render(<DataTable label="Calls" columns={columns} rows={[{ id: 'a' }]} rowKey={(row) => row.id} testId="t" />);
    const heads = [...table().querySelectorAll('thead th')] as HTMLElement[];
    for (const head of heads) {
      expect(head.className).toContain('align-middle');
      expect(head.className).not.toContain('align-top');
      expect(head.className).toContain('text-foreground');
      expect(head.className).not.toContain('text-muted-foreground');
    }
    // The column's cells keep what it asked for, width included.
    const cell = table().querySelector('tbody td') as HTMLElement;
    expect(cell.className).toContain('align-top');
    expect(heads[0]!.className).toContain('w-36');
    // A table wider than its frame scrolls in it rather than being cut.
    expect(screen.getByTestId('t-frame').className).toContain('overflow-x-auto');
    expect(screen.getByTestId('t-frame').className).not.toContain('overflow-hidden');
  });

  it('opens a row by click or Enter, but not from a button inside it, and marks the open one', () => {
    const open = vi.fn();
    render(<DataTable label="Calls" columns={COLUMNS} rows={ROWS} rowKey={(row) => row.id} onRowClick={open} selectedKey="b" />);
    const rows = within(table()).getAllByRole('row').slice(1);
    fireEvent.click(within(rows[0]!).getByText('query_orders'));
    expect(open).toHaveBeenLastCalledWith(ROWS[0]);
    fireEvent.keyDown(rows[1]!, { key: 'Enter' });
    expect(open).toHaveBeenLastCalledWith(ROWS[1]);
    open.mockClear();
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'support' }));
    expect(open).not.toHaveBeenCalled();
    expect(rows[1]!.getAttribute('data-state')).toBe('selected');
    expect(rows[0]!.getAttribute('tabindex')).toBe('0');
    // Said to assistive technology the way a plain table can: the open row is
    // the current one. `aria-selected` belongs to a grid and is not used.
    expect(rows[1]!.getAttribute('aria-current')).toBe('true');
    expect(rows[0]!.hasAttribute('aria-current')).toBe(false);
    expect(rows.some((row) => row.hasAttribute('aria-selected'))).toBe(false);
  });

  it('leaves a click in a popup a row opened (a menu, a dialog) to the popup', () => {
    const open = vi.fn();
    const portaled: Column<Row>[] = [
      ...COLUMNS,
      // What a row menu does: its items live in a portal, outside the row.
      { key: 'menu', header: 'Menu', cell: (row) => createPortal(<span>{`menu of ${row.id}`}</span>, document.body) },
    ];
    render(<DataTable label="Calls" columns={portaled} rows={ROWS} rowKey={(row) => row.id} onRowClick={open} />);
    fireEvent.click(screen.getAllByText('menu of a')[0]!);
    expect(open).not.toHaveBeenCalled();
  });

  it('draws rows picked for a bulk action as selected', () => {
    render(
      <DataTable label="Calls" columns={COLUMNS} rows={ROWS} rowKey={(row) => row.id} isRowSelected={(row) => row.id === 'a'} />,
    );
    const rows = within(table()).getAllByRole('row').slice(1);
    expect(rows[0]!.getAttribute('data-state')).toBe('selected');
    expect(rows[1]!.getAttribute('data-state')).toBeNull();
  });
});

interface Group {
  tool: string;
  calls: number;
}

const GROUPS: Group[] = [
  { tool: 'query_orders', calls: 30 },
  { tool: 'describe_schema', calls: 10 },
];

const BREAKDOWN: BreakdownColumn<Group>[] = [
  { key: 'tool', header: 'Tool', cell: (group) => group.tool },
  { key: 'calls', header: 'Calls', cell: (group) => group.calls, numeric: true, total: 40 },
  { key: 'share', header: 'Share', cell: (group) => <ShareBar share={group.calls / 40} /> },
];

describe('BreakdownTable', () => {
  it('is workspace-2’s card table with a total row', () => {
    render(
      <BreakdownTable title="By tool" description="In this window." columns={BREAKDOWN} rows={GROUPS} rowKey={(group) => group.tool} testId="breakdown" />,
    );
    expect(screen.getByRole('heading', { level: 2, name: 'By tool' })).toBeTruthy();
    const footer = screen.getByTestId('breakdown').querySelector('tfoot')!;
    expect(footer.textContent).toContain('Total');
    expect(footer.textContent).toContain('40');
    expect(screen.getByText('75%')).toBeTruthy();
    expect(screen.getByText('30').className).toContain('text-right');
  });

  it('says it is empty inside the card, with no total', () => {
    render(
      <BreakdownTable title="By tool" columns={BREAKDOWN} rows={[]} rowKey={(group) => group.tool} empty="Nothing in this window." testId="breakdown" />,
    );
    expect(screen.getByText('Nothing in this window.')).toBeTruthy();
    expect(screen.getByTestId('breakdown').querySelector('tfoot')).toBeNull();
  });
});
