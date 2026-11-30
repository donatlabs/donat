import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { COPIED_FOR_MS, CopyButton, CopyableValue, IdValue, MASK, SecretValue, Unbroken } from './ids';
import { notify } from './notify';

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

describe('CopyButton, with words', () => {
  it('says what it does, copies the whole value, says "Copied" for a moment, and is the same button bare', async () => {
    vi.useFakeTimers();
    render(<CopyButton value="https://panel.example/agent/numbers?range=30d" text="Copy link" label="Copy a link" testId="copy" />);
    const button = screen.getByTestId('copy');
    expect(button.textContent).toBe('Copy link');
    // Its words are its name; the longer sentence is its title.
    expect(button.getAttribute('aria-label')).toBeNull();
    expect(button.getAttribute('title')).toBe('Copy a link');
    await act(async () => {
      fireEvent.click(button);
    });
    expect(writeText).toHaveBeenCalledWith('https://panel.example/agent/numbers?range=30d');
    expect(button.textContent).toContain('Copied');
    await act(async () => {
      vi.advanceTimersByTime(COPIED_FOR_MS);
    });
    expect(button.textContent).toBe('Copy link');
  });

  it('says the value in a toast where the page has no clipboard', async () => {
    writeText.mockRejectedValueOnce(new Error('denied'));
    const info = vi.spyOn(notify, 'info').mockImplementation(() => {});
    render(<CopyButton value="https://panel.example/x" text="Copy link" testId="copy" />);
    await act(async () => {
      fireEvent.click(screen.getByTestId('copy'));
    });
    expect(info).toHaveBeenCalledWith('Copy this', 'https://panel.example/x');
    info.mockRestore();
  });
});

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

describe('SecretValue, with no clipboard', () => {
  /**
   * Regression: on a page with no clipboard (plain HTTP) the copy fallback
   * put the whole secret in a toast while it was masked on screen.
   */
  it('never prints the secret in the fallback, and says how to copy it instead', async () => {
    writeText.mockRejectedValue(new Error('not allowed'));
    const info = vi.spyOn(notify, 'info').mockImplementation(() => undefined as never);
    render(<SecretValue value="s3cr3t-value" label="invitation link" testId="secret" />);
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Copy invitation link' }));
    });
    expect(info).toHaveBeenCalledOnce();
    expect(JSON.stringify(info.mock.calls)).not.toContain('s3cr3t-value');
    expect(String(info.mock.calls[0]![0])).toMatch(/Show the invitation link, then select it and copy it/);
    expect(screen.getByTestId('secret').textContent).toBe(MASK);
    info.mockRestore();
  });

  it('still offers a plain id to copy by hand', async () => {
    writeText.mockRejectedValue(new Error('not allowed'));
    const info = vi.spyOn(notify, 'info').mockImplementation(() => undefined as never);
    render(<CopyableValue value="https://example.com/scim/v2" label="tenant URL" />);
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Copy tenant URL' }));
    });
    expect(info).toHaveBeenCalledWith('Copy this', 'https://example.com/scim/v2');
    info.mockRestore();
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

describe('Unbroken', () => {
  const pieces = (element: HTMLElement) =>
    [...element.querySelectorAll(':scope > span')].map((piece) => [piece.textContent, piece.className]);

  /** Regression: "operator@example.com" wrapped as "operator@example.co" / "m" at 1280 px. */
  it('lets an address wrap only after its "@" and before its dots, each piece on one line', () => {
    render(<Unbroken value="operator@example.com" testId="address" />);
    const address = screen.getByTestId('address');
    expect(address.textContent).toBe('operator@example.com');
    expect(pieces(address)).toEqual([
      ['operator@', 'whitespace-nowrap'],
      ['example', 'whitespace-nowrap'],
      ['.com', 'whitespace-nowrap'],
    ]);
    expect(address.querySelectorAll('wbr')).toHaveLength(2);
    expect(address.className).not.toMatch(/break-(all|words)/);
  });

  /** Regression: "…go out as acct-staff" wrapped as "acct" / "-staff". */
  it('keeps an account name with neither on one line', () => {
    render(<Unbroken value="acct-staff" testId="account" />);
    expect(pieces(screen.getByTestId('account'))).toEqual([['acct-staff', 'whitespace-nowrap']]);
    expect(screen.getByTestId('account').querySelector('wbr')).toBeNull();
  });
});
