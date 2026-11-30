import { describe, expect, it } from 'vitest';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { formatFullWhen, formatWhen } from './format';
import { When } from './when';

const AT = '2025-06-01T10:00:00Z';

describe('<When>', () => {
  it('is a <time> with the machine-readable moment and the short text', () => {
    render(
      <TooltipProvider>
        <When value={AT} style="date" testId="when" />
      </TooltipProvider>,
    );
    const time = screen.getByTestId('when');
    expect(time.tagName).toBe('TIME');
    expect(time.getAttribute('datetime')).toBe(new Date(AT).toISOString());
    expect(time.textContent).toBe(formatWhen(AT, 'date'));
  });

  it('gives the whole timestamp and zone on hover', async () => {
    render(
      <TooltipProvider>
        <When value={AT} testId="when" />
      </TooltipProvider>,
    );
    fireEvent.mouseEnter(screen.getByTestId('when'));
    fireEvent.pointerEnter(screen.getByTestId('when'));
    fireEvent.focus(screen.getByTestId('when'));
    expect(await screen.findByText(formatFullWhen(AT))).toBeTruthy();
  });

  /** Regression: the tooltip opened on hover only, so a keyboard never reached the full moment. */
  it('can be reached with Tab, and gives the whole timestamp to the keyboard too', async () => {
    render(
      <TooltipProvider delay={0}>
        <When value={AT} testId="when" />
      </TooltipProvider>,
    );
    const time = screen.getByTestId('when');
    expect(time.tabIndex).toBe(0);
    act(() => time.focus());
    fireEvent.focus(time);
    expect(await screen.findByText(formatFullWhen(AT))).toBeTruthy();
  });

  it('draws nothing as a muted dash and other text as it came', () => {
    render(
      <TooltipProvider>
        <When value={null} testId="empty" />
        <When value="soon" testId="text" />
      </TooltipProvider>,
    );
    expect(screen.getByTestId('empty').textContent).toBe('—');
    expect(screen.getByTestId('text').textContent).toBe('soon');
  });
});
