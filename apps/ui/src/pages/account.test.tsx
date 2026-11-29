import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';

import { AccountScreen } from './account';
import { AuthProvider } from '../auth/auth-context';
import type { AuthTransport, SessionState } from '../auth/session';
import { json, refused, signedInAs, stubEngine, type Answer } from '../test-engine';

/**
 * The account screen, for whoever the session says is signed in.
 *
 * What it offers follows the engine's answer about the account: a password
 * form where there is a password, a sentence where the account signs in
 * through a provider, and neither where the session was issued somewhere else
 * and names no person at all.
 */

const ADA: SessionState = {
  authenticated: true,
  role: 'support',
  roles: ['support'],
  tenant: null,
  user: { id: 'u-1', email: 'ada@example.test', name: 'Ada Lovelace', password: true },
};

const OFFERS = json({ password: true, signup: false, password_min_length: 12, sso: [] });

function show(session: SessionState, routes: Record<string, Answer> = {}) {
  const engine = stubEngine({ 'GET /auth/providers': () => OFFERS.clone(), ...routes });
  const signOut = vi.fn();
  const transport: AuthTransport = {
    authorize: () => ({ headers: {}, credentials: 'include' }),
    session: async () => session,
    recover: async () => false,
    signOut,
  };
  render(
    <AuthProvider transport={transport}>
      <AccountScreen />
    </AuthProvider>,
  );
  return { ...engine, signOut };
}

const type = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

async function change(current: string, next: string, repeat = next) {
  await waitFor(() => expect(screen.getByTestId('account-save-password')).toBeTruthy());
  type('account-current-password', current);
  type('account-new-password', next);
  type('account-repeat-password', repeat);
  fireEvent.click(screen.getByTestId('account-save-password'));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('AccountScreen', () => {
  it('shows who the engine says is signed in, and as which role', async () => {
    show(ADA);

    await waitFor(() => expect(screen.getByTestId('account')).toBeTruthy());
    expect(screen.getByTestId('account-name').textContent).toBe('Ada Lovelace');
    expect(screen.getByTestId('account-email').textContent).toBe('ada@example.test');
    expect(screen.getByTestId('account-role').textContent).toBe('support');
  });

  it('changes the password, and says every other session has ended', async () => {
    const { calls } = show(ADA, { 'POST /auth/password': signedInAs('ada@example.test') });

    await change('the old passphrase', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-notice').textContent).toMatch(
        /password is changed\. every other session of this account has ended/i,
      ),
    );
    const sent = calls.find((call) => call.path === '/auth/password');
    // The account is whichever one the session cookie names: no id is sent,
    // so nothing typed here can reach anybody else's.
    expect(sent?.body).toEqual({
      current_password: 'the old passphrase',
      new_password: 'a new, longer passphrase',
    });
    expect(sent?.credentials).toBe('include');
    // Neither password outlives the request that carried it.
    for (const field of ['account-current-password', 'account-new-password', 'account-repeat-password']) {
      expect((screen.getByTestId(field) as HTMLInputElement).value).toBe('');
    }
  });

  it('says the current password is wrong, and changes nothing', async () => {
    show(ADA, {
      'POST /auth/password': refused(403, 'invalid_credentials', 'the current password is wrong'),
    });

    await change('not the old one', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-error').textContent).toBe('The current password is wrong.'),
    );
    expect(screen.queryByTestId('account-notice')).toBeNull();
  });

  /** A refusal answers what was sent; once the field says something else, it no longer applies. */
  it('stops saying the current password is wrong once it is edited', async () => {
    show(ADA, {
      'POST /auth/password': refused(403, 'invalid_credentials', 'the current password is wrong'),
    });

    await change('not the old one', 'a new, longer passphrase');
    await waitFor(() =>
      expect(screen.getByTestId('account-error').textContent).toBe('The current password is wrong.'),
    );

    type('account-current-password', 'the old passphrase');

    expect(screen.queryByTestId('account-error')).toBeNull();
    expect(screen.getByTestId('account-current-password')).not.toHaveAttribute('aria-invalid');
  });

  it('repeats the minimum the engine enforces when the new one is too short', async () => {
    show(ADA, {
      'POST /auth/password': refused(
        400,
        'weak_password',
        'the password must be at least 12 characters long',
      ),
    });

    await change('the old passphrase', 'short');

    await waitFor(() =>
      expect(screen.getByTestId('account-error').textContent).toBe(
        'The password must be at least 12 characters long.',
      ),
    );
  });

  it('says to try again later after too many wrong attempts', async () => {
    show(ADA, { 'POST /auth/password': refused(429, 'too_many_attempts') });

    await change('guess', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-error').textContent).toBe(
        'Too many attempts. Try again later.',
      ),
    );
  });

  it('says the session has ended when the engine no longer knows the caller', async () => {
    show(ADA, { 'POST /auth/password': refused(401, 'not_signed_in') });

    await change('the old passphrase', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-error').textContent).toMatch(/no longer signed in/i),
    );
  });

  /** There is no reset link to fall back on, so a typo here would lock somebody out. */
  it('will not send two new passwords that differ', async () => {
    const { calls } = show(ADA);
    await waitFor(() => expect(screen.getByTestId('account-save-password')).toBeTruthy());

    type('account-current-password', 'the old passphrase');
    type('account-new-password', 'a new, longer passphrase');
    type('account-repeat-password', 'a new, longer passphrasf');

    expect(screen.getByTestId('account-mismatch')).toBeTruthy();
    expect(screen.getByTestId('account-save-password')).toBeDisabled();
    expect(calls.some((call) => call.path === '/auth/password')).toBe(false);
  });

  it('states the shortest password the deployment accepts', async () => {
    show(ADA);

    await waitFor(() => expect(screen.getByText('At least 12 characters.')).toBeTruthy());
  });

  /**
   * Somebody who only ever signed in through a provider has no password to
   * prove, and the engine refuses to give them one on the strength of a
   * session alone. The form would only ever fail, so it is not offered.
   */
  it('offers no password form to an account that signs in through a provider', async () => {
    show({
      ...ADA,
      user: { id: 'sso|42', email: 'grace@example.test', name: null, password: false },
    });

    await waitFor(() => expect(screen.getByTestId('account-no-password')).toBeTruthy());
    expect(screen.getByTestId('account').textContent).toMatch(/signs in through a provider/i);
    expect(screen.queryByTestId('account-save-password')).toBeNull();
    expect(screen.queryByTestId('account-current-password')).toBeNull();
  });

  /** A token from another issuer names a role and no row here. */
  it('says there is no account here for a session issued somewhere else', async () => {
    show({ authenticated: true, role: 'support', roles: ['support'], tenant: null });

    await waitFor(() => expect(screen.getByTestId('account-external')).toBeTruthy());
    expect(screen.queryByTestId('account-save-password')).toBeNull();
    expect(screen.queryByTestId('account-no-password')).toBeNull();
    // Signing out is still theirs to do.
    expect(screen.getByTestId('account-sign-out')).toBeTruthy();
  });

  it('ends every session of the account, then leaves the way signing out does', async () => {
    const { calls, signOut } = show(ADA, {
      'POST /auth/logout/everywhere': new Response(null, { status: 204 }),
    });
    await waitFor(() => expect(screen.getByTestId('account-sign-out-everywhere')).toBeTruthy());

    fireEvent.click(screen.getByTestId('account-sign-out-everywhere'));

    await waitFor(() => expect(signOut).toHaveBeenCalledTimes(1));
    const call = calls.find((entry) => entry.path === '/auth/logout/everywhere');
    // The caller's own account and nobody else's: the request names no one.
    expect(call).toMatchObject({ method: 'POST', body: {}, credentials: 'include' });
  });

  it('stays signed in, and says why, when the engine would not end the sessions', async () => {
    const { signOut } = show(ADA, {
      'POST /auth/logout/everywhere': refused(401, 'not_signed_in'),
    });
    await waitFor(() => expect(screen.getByTestId('account-sign-out-everywhere')).toBeTruthy());

    fireEvent.click(screen.getByTestId('account-sign-out-everywhere'));

    await waitFor(() => expect(screen.getByTestId('account-everywhere-error')).toBeTruthy());
    expect(signOut).not.toHaveBeenCalled();
  });

  it('offers it to nobody whose session this deployment did not issue', async () => {
    show({ authenticated: true, role: 'support', roles: ['support'], tenant: null });
    await waitFor(() => expect(screen.getByTestId('account-external')).toBeTruthy());

    expect(screen.queryByTestId('account-sign-out-everywhere')).toBeNull();
  });

  it('signs out through the session, not by anything of its own', async () => {
    const { signOut } = show(ADA);
    await waitFor(() => expect(screen.getByTestId('account-sign-out')).toBeTruthy());

    fireEvent.click(screen.getByTestId('account-sign-out'));

    expect(signOut).toHaveBeenCalledTimes(1);
  });
});
