import { describe, expect, it } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { FilterChips, filteredHref, searchWith } from './filters';
import { utcDays } from './stacked-bars';

/**
 * The filter primitives: links that narrow a list keep every other
 * parameter, a deep link leaves out what is empty, and a chip removes only
 * its own filter.
 */

describe('links that narrow a list', () => {
  it('change only what they name, and drop what they empty', () => {
    const current = new URLSearchParams('range=30d&tool=a&call=c1');
    expect(searchWith(current, { tool: 'b' })).toBe('?range=30d&tool=b&call=c1');
    expect(searchWith(current, { tool: null, call: null })).toBe('?range=30d');
    expect(searchWith(new URLSearchParams(''), { view: null })).toBe('');
  });

  it('link to another screen already narrowed, leaving out what has no value', () => {
    expect(filteredHref('/agent/calls', { subject: 'u 1', tool: undefined, from: '', to: null })).toBe('/agent/calls?subject=u+1');
    expect(filteredHref('/agent/calls', {})).toBe('/agent/calls');
  });
});

describe('FilterChips', () => {
  it('says each filter that is on, removes one at a time, and clears them all', () => {
    const removed: string[] = [];
    let cleared = false;
    render(
      <FilterChips
        fields={[
          { key: 'status', label: 'Outcome', chip: false, options: [{ value: 'ok', label: 'Answered' }] },
          { key: 'surface', label: 'Surface', options: [{ value: 'mcp', label: 'MCP' }] },
          { key: 'role', label: 'Role' },
        ]}
        values={{ status: 'ok', surface: 'mcp' }}
        onRemove={(key) => removed.push(key)}
        onClear={() => (cleared = true)}
      />,
    );
    // The outcome is said by its own control; only the surface is a chip, in its option's words.
    expect(screen.getAllByTestId('filter-chip').map((chip) => chip.textContent)).toEqual(['Surface:MCP']);
    fireEvent.click(screen.getByRole('button', { name: 'Remove the filter Surface' }));
    expect(removed).toEqual(['surface']);
    fireEvent.click(screen.getByRole('button', { name: 'Clear all' }));
    expect(cleared).toBe(true);
  });

  it('draws nothing when no filter is on', () => {
    const { container } = render(<FilterChips fields={[{ key: 'role', label: 'Role' }]} values={{}} onRemove={() => {}} onClear={() => {}} />);
    expect(container.textContent).toBe('');
  });
});

describe('utcDays', () => {
  it('names every UTC day of a window, and none of an open one', () => {
    expect(utcDays('2026-11-28T12:00:00.000Z', '2026-11-30T12:01:00.000Z')).toEqual(['2026-11-28', '2026-11-29', '2026-11-30']);
    expect(utcDays(undefined, '2026-11-30T12:00:00.000Z')).toEqual([]);
    expect(utcDays('2026-01-01T00:00:00.000Z', '2027-01-01T00:00:00.000Z', 10)).toHaveLength(10);
  });
});
