import { describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { Pager, cursorPager, useCursorPages, useStepBackWhenEmpty } from './pager';

describe('Pager', () => {
  it('is table-1’s pager: a count, then two outline buttons, disabled where there is no page', () => {
    const onNext = vi.fn();
    render(<Pager label="25 calls on page 1" onPrevious={null} onNext={onNext} testId="pager" />);
    expect(screen.getByText('25 calls on page 1').className).toContain('tabular-nums');
    expect(screen.getByRole('button', { name: 'Previous page' })).toBeDisabled();
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    expect(onNext).toHaveBeenCalledOnce();
    expect(screen.getByTestId('pager').className).toContain('flex-wrap');
  });

  it('offers rows per page when given a size', () => {
    render(
      <Pager label="x" onPrevious={null} onNext={null} pageSize={{ value: 25, options: [10, 25, 50], onChange: () => {} }} />,
    );
    expect(screen.getByRole('combobox', { name: 'Rows per page' })).toBeTruthy();
  });
});

describe('useCursorPages', () => {
  it('walks forward and back with the cursors it was given', () => {
    const { result } = renderHook(() => useCursorPages('filters'));
    expect(result.current.after).toBeUndefined();
    expect(result.current.page).toBe(1);
    act(() => result.current.next('c1'));
    act(() => result.current.next('c2'));
    expect(result.current.after).toBe('c2');
    expect(result.current.page).toBe(3);
    act(() => result.current.previous());
    expect(result.current.after).toBe('c1');
    act(() => result.current.reset());
    expect(result.current.page).toBe(1);
  });

  it('starts again at the first page when the question changes, in the same render', () => {
    const seen: (string | undefined)[] = [];
    const { result, rerender } = renderHook(({ key }) => {
      const pages = useCursorPages(key);
      seen.push(pages.after);
      return pages;
    }, { initialProps: { key: '7d' } });
    act(() => result.current.next('c1'));
    seen.length = 0;
    rerender({ key: '30d' });
    // The old cursor is never handed out with the new question.
    expect(seen).not.toContain('c1');
    expect(result.current.page).toBe(1);
  });

  it('gives a Pager its callbacks from the answer’s next cursor', () => {
    const { result } = renderHook(() => useCursorPages());
    const first = cursorPager(result.current, 'c1');
    expect(first.onPrevious).toBeNull();
    act(() => first.onNext!());
    expect(result.current.after).toBe('c1');
    expect(cursorPager(result.current, null).onNext).toBeNull();
  });
});

describe('useStepBackWhenEmpty', () => {
  it('steps back from an emptied last page, and only from one', () => {
    const { result, rerender } = renderHook(
      ({ answer }: { answer?: { rows: number; next: string | null } }) => {
        const pages = useCursorPages();
        useStepBackWhenEmpty(pages, answer);
        return pages;
      },
      { initialProps: {} },
    );
    act(() => result.current.next('c1'));
    rerender({ answer: { rows: 0, next: 'c2' } });
    expect(result.current.page).toBe(2);
    rerender({ answer: { rows: 0, next: null } });
    expect(result.current.page).toBe(1);
    // On the first page an empty answer is simply empty.
    rerender({ answer: { rows: 0, next: null } });
    expect(result.current.page).toBe(1);
  });
});
