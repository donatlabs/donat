import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { COPIED_FOR_MS, CopyableValue, IdValue, MASK, SecretValue } from './ids';

/**
 * Ids and secrets are copied whole, never cut in code; the copy button never
 * opens the row it sits in.
 */

let writeText: ReturnType<typeof vi.fn>;

beforeEach(() => {
  writeText = vi.fn(async () => {});
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
});

afterEach(() => {
  vi.useRealTimers();
});

const SUBJECT = 'alice@example.com-0f9c2b1e-7a7d-4d0e';

describe('IdValue', () => {
  it('keeps the whole value in the page and cuts it with CSS only', () => {
    render(
      <TooltipProvider>
        <IdValue value={SUBJECT} label="subject" testId="id" />
      </TooltipProvider>,
    );
    const chip = screen.getByTestId('id');
    expect(chip.textContent).toBe(SUBJECT);
    expect(chip.className).toContain('truncate');
    expect(chip.className).toContain('font-mono');
  });

  it('copies the whole value, turns into a check, and does not reach the row', async () => {
    const onRow = vi.fn();
    render(
      <TooltipProvider>
        <div onClick={onRow}>
          <IdValue value={SUBJECT} label="subject" />
        </div>
      </TooltipProvider>,
    );
    vi.useFakeTimers();
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Copy subject' }));
    });
    expect(writeText).toHaveBeenCalledWith(SUBJECT);
    expect(onRow).not.toHaveBeenCalled();
    expect(screen.getByRole('button', { name: 'Copied' })).toBeTruthy();
    act(() => {
      vi.advanceTimersByTime(COPIED_FOR_MS);
    });
    expect(screen.getByRole('button', { name: 'Copy subject' })).toBeTruthy();
  });

  it('can leave the copy button out', () => {
    render(
      <TooltipProvider>
        <IdValue value="abc" copy={false} />
      </TooltipProvider>,
    );
    expect(screen.queryByRole('button')).toBeNull();
  });
});

describe('SecretValue', () => {
  it('is masked until revealed, and copies the secret either way', async () => {
    render(<SecretValue value="s3cr3t-value" label="invitation link" testId="secret" />);
    expect(screen.getByTestId('secret').textContent).toBe(MASK);
    const reveal = screen.getByRole('button', { name: 'Show invitation link' });
    expect(reveal.getAttribute('aria-pressed')).toBe('false');
    fireEvent.click(reveal);
    expect(screen.getByTestId('secret').textContent).toBe('s3cr3t-value');
    expect(screen.getByRole('button', { name: 'Hide invitation link' }).getAttribute('aria-pressed')).toBe('true');
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Copy invitation link' }));
    });
    expect(writeText).toHaveBeenCalledWith('s3cr3t-value');
  });
});

describe('CopyableValue', () => {
  it('shows the value whole in one line with its copy button', async () => {
    render(<CopyableValue value="https://example.com/scim/v2" label="tenant URL" testId="url" />);
    expect(screen.getByTestId('url').textContent).toBe('https://example.com/scim/v2');
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Copy tenant URL' }));
    });
    expect(writeText).toHaveBeenCalledWith('https://example.com/scim/v2');
  });
});
