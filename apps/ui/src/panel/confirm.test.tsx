import { describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { useState } from 'react';
import { ConfirmDialog } from './confirm';

/** dialog-1's destructive panel: named action, consequences, type-to-confirm, not dismissable while running. */

function Harness({
  onConfirm,
  confirmText,
}: {
  onConfirm: () => Promise<unknown> | void;
  confirmText?: string;
}) {
  const [open, setOpen] = useState(true);
  return (
    <>
      <p data-testid="state">{open ? 'open' : 'closed'}</p>
      <ConfirmDialog
        open={open}
        onOpenChange={setOpen}
        title="Delete this user?"
        description="Alice can no longer sign in, and every session she holds ends. This cannot be undone."
        actionLabel="Delete user"
        pendingLabel="Deleting…"
        confirmText={confirmText}
        onConfirm={onConfirm}
        testId="confirm"
      />
    </>
  );
}

describe('ConfirmDialog', () => {
  it('names the action with its object and says what happens, beside a warning chip', () => {
    render(<Harness onConfirm={() => {}} />);
    const dialog = screen.getByRole('alertdialog');
    expect(dialog.textContent).toContain('every session she holds ends');
    expect(screen.getByRole('button', { name: 'Delete user' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeTruthy();
    const chip = dialog.querySelector('[data-slot="alert-dialog-media"]')!;
    expect(chip.className).toContain('rounded-full');
    expect(chip.className).toContain('bg-destructive/10');
  });

  it('offers the action only once the name is typed', () => {
    render(<Harness onConfirm={() => {}} confirmText="alice@example.com" />);
    const action = screen.getByRole('button', { name: 'Delete user' });
    expect(action).toBeDisabled();
    fireEvent.change(screen.getByLabelText(/To confirm, type/), { target: { value: 'alice@example' } });
    expect(action).toBeDisabled();
    fireEvent.change(screen.getByLabelText(/To confirm, type/), { target: { value: 'alice@example.com' } });
    expect(action).not.toBeDisabled();
  });

  it('cannot be dismissed while it runs, and closes when it is done', async () => {
    let finish!: () => void;
    const onConfirm = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    render(<Harness onConfirm={onConfirm} />);
    fireEvent.click(screen.getByRole('button', { name: 'Delete user' }));
    expect(onConfirm).toHaveBeenCalledOnce();
    await waitFor(() => expect(screen.getByRole('button', { name: /Deleting…/ })).toBeDisabled());
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeDisabled();
    fireEvent.keyDown(screen.getByRole('alertdialog'), { key: 'Escape' });
    expect(screen.getByTestId('state').textContent).toBe('open');
    await act(async () => finish());
    await waitFor(() => expect(screen.getByTestId('state').textContent).toBe('closed'));
  });

  it('stays open and says why when it fails', async () => {
    render(<Harness onConfirm={() => Promise.reject(new Error('The engine refused: permission denied.'))} />);
    fireEvent.click(screen.getByRole('button', { name: 'Delete user' }));
    expect((await screen.findByRole('alert')).textContent).toBe('The engine refused: permission denied.');
    expect(screen.getByTestId('state').textContent).toBe('open');
    expect(screen.getByRole('button', { name: 'Delete user' })).not.toBeDisabled();
  });
});
