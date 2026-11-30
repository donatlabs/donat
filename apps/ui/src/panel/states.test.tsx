import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { ScrollTextIcon } from 'lucide-react';
import { EmptyState } from './states';

/** Nothing yet, nothing yet with what will come, nothing matching: three ways, one component. */

describe('EmptyState', () => {
  it('with items, is empty-section-2: a heading, a line, and an item for each thing to come', () => {
    render(
      <MemoryRouter>
        <EmptyState
          title="No calls yet"
          description="Calls appear here as they are made."
          items={[{ icon: ScrollTextIcon, title: 'Approvals', description: 'Calls waiting for a person.', to: '/agent/approvals' }]}
          testId="empty"
        />
      </MemoryRouter>,
    );
    expect(screen.getByRole('heading', { level: 2, name: 'No calls yet' })).toBeTruthy();
    expect(screen.getByText('Calls waiting for a person.')).toBeTruthy();
    expect(screen.getByRole('link', { name: 'Open Approvals' }).getAttribute('href')).toBe('/agent/approvals');
  });

  it('with no items, is the dashed empty block rather than a bare heading', () => {
    render(<EmptyState title="Nothing connected" description="No servers are declared." items={[]} testId="empty" />);
    const empty = screen.getByTestId('empty');
    expect(empty.getAttribute('data-slot')).toBe('empty');
    expect(empty.className).toContain('border-dashed');
    expect(empty.querySelector('svg')?.getAttribute('class')).toContain('lucide-inbox');
  });

  it('filtered, shows a SearchX and a Clear button that clears', () => {
    const onClear = vi.fn();
    render(<EmptyState title="Nothing matches" filtered onClear={onClear} testId="empty" />);
    expect(screen.getByTestId('empty').querySelector('svg')?.getAttribute('class')).toContain('lucide-search-x');
    fireEvent.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect(onClear).toHaveBeenCalledOnce();
  });

  it('filtered without a way to clear, offers no button', () => {
    render(<EmptyState title="Nothing matches" filtered />);
    expect(screen.queryByRole('button')).toBeNull();
  });
});
