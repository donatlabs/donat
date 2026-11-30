import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';

import SignupPage from './signup';
import { json, refused, signedInAs, stubEngine, watchNavigation, type Answer } from '../test-engine';

/**
 * Registering, against a stubbed engine.
 *
 * Whether anybody may register is the deployment's decision, and the engine
 * says which way it went. The screen has to be right in both: a form that
 * works where it is open, and a sentence — not a form that can only fail —
 * where it is closed.
 */

const offers = (over: Record<string, unknown> = {}) =>
  json({ password: true, signup: true, password_min_length: 12, sso: [], ...over });

function show(routes: Record<string, Answer>, at = '/signup') {
  const engine = stubEngine(routes);
  render(
    <MemoryRouter initialEntries={[at]}>
      <SignupPage />
    </MemoryRouter>,
  );
  return engine;
}

const type = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

async function register(fields: { email?: string; name?: string; password?: string } = {}) {
  await waitFor(() => expect(screen.getByTestId('signup-submit')).toBeTruthy());
  type('signup-email', fields.email ?? 'grace@example.test');
  if (fields.name !== undefined) type('signup-name', fields.name);
  type('signup-password', fields.password ?? 'a long enough passphrase');
  fireEvent.click(screen.getByTestId('signup-submit'));
}

let navigation: ReturnType<typeof watchNavigation>;

beforeEach(() => {
  navigation = watchNavigation();
});

afterEach(() => {
  navigation.restore();
  vi.unstubAllGlobals();
});

describe('registering', () => {
  it('asks for the name first, as sign-up-1 does, and says it may be left out', async () => {
    show({ 'GET /auth/providers': offers() });
    await waitFor(() => expect(screen.getByTestId('signup-submit')).toBeTruthy());

    const order = Array.from(document.querySelectorAll('form input')).map((input) => input.id);
    expect(order).toEqual(['signup-name', 'signup-email', 'signup-password']);
    expect(screen.getByLabelText(/^Name/).id).toBe('signup-name');
    expect(screen.getByText('(optional)')).toBeTruthy();
    // Asked for once, because it can be read back.
    expect(screen.getByRole('button', { name: 'Show password' })).toHaveAttribute('aria-pressed', 'false');
  });

  it('creates the account, and the same answer signs it in', async () => {
    const { calls } = show({
      'GET /auth/providers': offers(),
      'POST /auth/signup': signedInAs('grace@example.test', 'customer'),
    });

    await register({ email: 'grace@example.test', name: '  Grace Hopper ', password: 'a long enough passphrase' });

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
    expect(calls.find((call) => call.path === '/auth/signup')?.body).toEqual({
      email: 'grace@example.test',
      password: 'a long enough passphrase',
      name: 'Grace Hopper',
    });
  });

  it('sends no name at all when none was given, rather than an empty one', async () => {
    const { calls } = show({
      'GET /auth/providers': offers(),
      'POST /auth/signup': signedInAs('grace@example.test', 'customer'),
    });

    await register();

    await waitFor(() => expect(navigation.assign).toHaveBeenCalled());
    expect(calls.find((call) => call.path === '/auth/signup')?.body).toEqual({
      email: 'grace@example.test',
      password: 'a long enough passphrase',
    });
  });

  it('comes back to where somebody was going, and only ever on this origin', async () => {
    show(
      { 'GET /auth/providers': offers(), 'POST /auth/signup': signedInAs('grace@example.test') },
      '/signup?redirect=%2Forders%2F7',
    );
    await register();
    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/orders/7'));
  });

  it('refuses to be sent to another origin afterwards', async () => {
    show(
      { 'GET /auth/providers': offers(), 'POST /auth/signup': signedInAs('grace@example.test') },
      '/signup?redirect=%2F%2Fevil.example%2F',
    );
    await register();
    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
  });

  it('states the shortest password the deployment accepts before anybody types one', async () => {
    show({ 'GET /auth/providers': offers({ password_min_length: 12 }) });

    await waitFor(() =>
      expect(screen.getByTestId('signup-password-hint').textContent).toBe('At least 12 characters.'),
    );
  });

  const refusals: Array<[string, Response, RegExp]> = [
    [
      'an address that already has an account',
      refused(409, 'email_taken', 'an account with this email address already exists'),
      /already exists/i,
    ],
    [
      'something that is not an address',
      refused(400, 'invalid_email', 'that is not an email address'),
      /not an email address/i,
    ],
    [
      'an address outside the domains the deployment lets in',
      refused(403, 'email_not_allowed', 'this email address is not allowed to register here'),
      /not allowed/i,
    ],
    [
      'a password that is too short, in the engine’s own words',
      refused(400, 'weak_password', 'the password must be at least 12 characters long'),
      /must be at least 12 characters long\./i,
    ],
    [
      'too many registrations from one address',
      refused(429, 'too_many_attempts', 'too many registrations from this address'),
      /too many attempts\. try again later\./i,
    ],
    [
      'registration having been closed since the page loaded',
      refused(404, 'signup_disabled'),
      /does not let people register/i,
    ],
  ];

  for (const [what, response, sentence] of refusals) {
    it(`says so for ${what}, and signs nobody in`, async () => {
      show({ 'GET /auth/providers': offers(), 'POST /auth/signup': response });

      await register();

      await waitFor(() => expect(screen.getByTestId('signup-error').textContent).toMatch(sentence));
      expect(navigation.assign).not.toHaveBeenCalled();
      // The form is still there to correct.
      expect(screen.getByTestId('signup-submit')).not.toBeDisabled();
    });
  }
});

describe('where registration is closed', () => {
  it('says so instead of showing a form that can only fail', async () => {
    show({ 'GET /auth/providers': offers({ signup: false }) });

    await waitFor(() => expect(screen.getByTestId('signup-closed')).toBeTruthy());
    expect(screen.getByTestId('signup-closed').textContent).toMatch(
      /does not let people register themselves/i,
    );
    expect(screen.queryByTestId('signup-email')).toBeNull();
    expect(screen.getByRole('link', { name: /back to signing in/i }).getAttribute('href')).toBe(
      '/login',
    );
  });

  it('is closed where the deployment takes no passwords, whatever else it says', async () => {
    show({ 'GET /auth/providers': offers({ password: false, signup: true }) });

    await waitFor(() => expect(screen.getByTestId('signup-closed')).toBeTruthy());
  });

  it('says there is no login at all on a deployment whose engine serves none', async () => {
    show({});

    await waitFor(() => expect(screen.getByTestId('login-off')).toBeTruthy());
    expect(screen.queryByTestId('signup-email')).toBeNull();
  });
});
