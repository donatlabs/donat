import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';

import RecoverPage from './recover';
import { json, refused, stubEngine, type Answer } from '../test-engine';

/**
 * Asking for a way back in, against a stubbed engine.
 *
 * The engine answers the same whoever the address belongs to, so what matters
 * here is what the screen says with that: one sentence, beginning with "if",
 * for an account and for nobody alike — and a plain statement, not a form
 * that can only fail, where the deployment sends no links at all.
 */

const offers = (over: Record<string, unknown> = {}) =>
  json({ password: true, signup: false, recovery: true, password_min_length: 12, sso: [], ...over });

function show(routes: Record<string, Answer>) {
  const engine = stubEngine(routes);
  render(
    <MemoryRouter initialEntries={['/recover']}>
      <RecoverPage />
    </MemoryRouter>,
  );
  return engine;
}

async function ask(email: string) {
  await waitFor(() => expect(screen.getByTestId('recover-submit')).toBeTruthy());
  fireEvent.change(screen.getByTestId('recover-email'), { target: { value: email } });
  fireEvent.click(screen.getByTestId('recover-submit'));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('a forgotten password', () => {
  it('sends the address, and says a link is on its way if there is such an account', async () => {
    const { calls } = show({
      'GET /auth/providers': offers(),
      'POST /auth/recovery': new Response(null, { status: 204 }),
    });

    await ask('  ada@example.test ');

    await waitFor(() => expect(screen.getByTestId('recover-sent')).toBeTruthy());
    expect(calls.find((call) => call.path === '/auth/recovery')?.body).toEqual({
      email: 'ada@example.test',
    });
    const said = screen.getByTestId('recover-sent-message').textContent ?? '';
    // It cannot know, so it does not claim to.
    expect(said.startsWith('If an account signs in with a password at ada@example.test')).toBe(true);
    expect(said).toContain('Your current password keeps working');
    expect(screen.queryByTestId('recover-submit')).toBeNull();
    // An outcome, not a dead end: one way on, in the words every screen uses.
    expect(screen.getByTestId('recover-sent-message')).toHaveAttribute('role', 'status');
    expect(screen.getByRole('link', { name: 'Back to signing in' }).getAttribute('href')).toBe('/login');
  });

  it('says when to try again after too many requests, and keeps the form', async () => {
    show({
      'GET /auth/providers': offers(),
      'POST /auth/recovery': refused(429, 'too_many_attempts', '', { 'retry-after': '120' }),
    });

    await ask('ada@example.test');

    await waitFor(() =>
      expect(screen.getByTestId('recover-error').textContent).toBe(
        'Too many attempts. Try again in 2 minutes.',
      ),
    );
    expect(screen.getByTestId('recover-submit')).toBeTruthy();
  });

  it('says the engine could not be reached rather than that a link was sent', async () => {
    show({
      'GET /auth/providers': offers(),
      'POST /auth/recovery': refused(503, 'unavailable'),
    });

    await ask('ada@example.test');

    await waitFor(() => expect(screen.getByTestId('recover-error')).toBeTruthy());
    expect(screen.queryByTestId('recover-sent')).toBeNull();
  });

  it('asks for nothing where the deployment sends no links, and says who can help', async () => {
    const { calls } = show({ 'GET /auth/providers': offers({ recovery: false }) });

    await waitFor(() => expect(screen.getByTestId('recover-closed')).toBeTruthy());
    expect(screen.getByTestId('recover-closed-reason').textContent).toContain(
      'Ask whoever manages its people for a new invitation',
    );
    expect(screen.queryByTestId('recover-email')).toBeNull();
    expect(calls.some((call) => call.path === '/auth/recovery')).toBe(false);
  });
});
