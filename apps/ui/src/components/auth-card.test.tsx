import { describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { MailCheckIcon } from 'lucide-react';

import { AuthCard, AuthLoading, AuthOutcome, FormError } from './auth-card';

/**
 * The frame every screen outside the shell shares, and the three things said
 * in it the same way everywhere: waiting, an outcome, and a refusal.
 */

describe('AuthCard', () => {
  it('is sign-in-1’s form column: the mark linking to the start, the title, a line, the body', () => {
    render(
      <AuthCard title="Sign in" description="Continue to the panel." testId="card">
        <p>body</p>
      </AuthCard>,
    );
    expect(screen.getByTestId('card').className).toContain('max-w-sm');
    expect(screen.getByRole('link', { name: 'Donat' }).getAttribute('href')).toBe('/');
    expect(screen.getByRole('heading', { level: 1, name: 'Sign in' }).className).toContain('heading-md');
    expect(screen.getByText('Continue to the panel.')).toBeTruthy();
    expect(screen.getByText('body')).toBeTruthy();
    // No chip unless asked for.
    expect(document.querySelector('[data-slot="auth-icon"]')).toBeNull();
  });

  it('draws sign-in-11’s chip above the title when given an icon', () => {
    render(<AuthCard title="Check your mail" icon={MailCheckIcon} />);
    const chip = document.querySelector('[data-slot="auth-icon"]')!;
    expect(chip.className).toContain('size-11');
    expect(chip.className).toContain('rounded-xl');
    expect(chip.className).toContain('bg-muted/50');
  });

  it('waits under its own title, centred and announced, instead of its body', () => {
    render(
      <AuthCard title="Connect a device" loading="Checking your session…">
        <p>body</p>
      </AuthCard>,
    );
    expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Connect a device');
    const waiting = screen.getByTestId('auth-loading');
    expect(waiting).toHaveAttribute('role', 'status');
    expect(waiting).toHaveAttribute('aria-live', 'polite');
    expect(waiting.className).toContain('justify-center');
    expect(waiting.textContent).toBe('Checking your session…');
    expect(screen.queryByText('body')).toBeNull();
  });

  it('puts the footer lines under the body, centred', () => {
    render(
      <AuthCard title="Sign in" footer={<p>Already have one?</p>}>
        <p>body</p>
      </AuthCard>,
    );
    const line = screen.getByText('Already have one?');
    expect(line.parentElement?.className).toContain('text-center');
  });
});

describe('AuthLoading', () => {
  it('says Loading… by default', () => {
    render(<AuthLoading />);
    expect(screen.getByTestId('auth-loading').textContent).toBe('Loading…');
  });
});

describe('AuthOutcome', () => {
  it('says what happened with a chip, announces it, and offers one way on', () => {
    render(
      <MemoryRouter>
        <AuthOutcome
          icon={MailCheckIcon}
          title="Check your mail"
          description="A link is on its way."
          descriptionTestId="said"
          action={{ label: 'Back to signing in', to: '/login' }}
          testId="outcome"
        />
      </MemoryRouter>,
    );
    expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Check your mail');
    expect(screen.getByTestId('said')).toHaveAttribute('role', 'status');
    const back = screen.getByRole('link', { name: 'Back to signing in' });
    expect(back.getAttribute('href')).toBe('/login');
    expect(back.className).toContain('w-full');
    expect(document.querySelector('[data-slot="auth-icon"]')).not.toBeNull();
  });

  it('takes a button for an action that is not a place', () => {
    const onClick = vi.fn();
    render(<AuthOutcome icon={MailCheckIcon} title="Done" description="Done." action={{ label: 'Sign out', onClick }} />);
    fireEvent.click(screen.getByRole('button', { name: 'Sign out' }));
    expect(onClick).toHaveBeenCalledOnce();
  });
});

describe('FormError', () => {
  it('is said the way a field’s error is: FieldError’s line, announced', () => {
    render(<FormError testId="oops">The engine could not answer.</FormError>);
    const error = screen.getByTestId('oops');
    expect(error.tagName).toBe('DIV');
    expect(error).toHaveAttribute('role', 'alert');
    expect(error).toHaveAttribute('data-slot', 'field-error');
    expect(error.className).toContain('font-normal');
    expect(error.id).toBe('oops');
  });

  it('says nothing when there is nothing to say', () => {
    const { container } = render(<FormError testId="oops">{''}</FormError>);
    expect(container.innerHTML).toBe('');
  });
});
