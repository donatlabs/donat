import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';

import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { AccountScreen } from './account';
import { AuthProvider } from '../auth/auth-context';
import type { AuthTransport, SessionState } from '../auth/session';
import { forgetAgentTools } from '../panel/agent';
import { StandProvider } from '../stands/stand-context';
import type { Stand } from '../stands/types';
import { json, refused, signedInAs, stubEngine, type Answer } from '../test-engine';

const STAND: Stand = { id: 'test', label: 'test', graphqlUrl: '/v1/graphql', role: '', resources: [] };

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
  // Inside the shell the account page has a stand and a router: its
  // connected-accounts card asks `/mcp` which tools the role is given, and
  // an open key is in the address.
  forgetAgentTools();
  render(
    <AuthProvider transport={transport}>
      <StandProvider stands={[STAND]}>
        <TooltipProvider>
          <MemoryRouter>
            <AccountScreen />
          </MemoryRouter>
        </TooltipProvider>
      </StandProvider>
    </AuthProvider>,
  );
  return { ...engine, signOut };
}

const type = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

/** settings-9: the card is closed until somebody asks to change the password. */
async function openPasswordForm() {
  fireEvent.click(await screen.findByTestId('account-change-password'));
  await waitFor(() => expect(screen.getByTestId('account-save-password')).toBeTruthy());
}

async function change(current: string, next: string, repeat = next) {
  await openPasswordForm();
  type('account-current-password', current);
  type('account-new-password', next);
  type('account-repeat-password', repeat);
  fireEvent.click(screen.getByTestId('account-save-password'));
}

afterEach(() => {
  vi.unstubAllGlobals();
  window.location.hash = '';
});

describe('AccountScreen', () => {
  it('shows who the engine says is signed in, and as which role', async () => {
    show(ADA);

    await waitFor(() => expect(screen.getByTestId('account')).toBeTruthy());
    expect(screen.getByTestId('account-name').textContent).toBe('Ada Lovelace');
    expect(screen.getByTestId('account-email').textContent).toBe('ada@example.test');
    expect(screen.getByTestId('account-role').textContent).toBe('support');
  });

  it('keeps the password card closed until asked, and closes it again on Cancel', async () => {
    show(ADA);

    await screen.findByTestId('account-change-password');
    expect(screen.queryByTestId('account-current-password')).toBeNull();

    await openPasswordForm();
    // settings-9's labels, one column, a ghost Cancel beside the primary action.
    expect(screen.getByLabelText('Current password')).toBeTruthy();
    expect(screen.getByLabelText('New password')).toBeTruthy();
    expect(screen.getByLabelText('Confirm new password')).toBeTruthy();
    expect(screen.queryByTestId('account-change-password')).toBeNull();

    type('account-current-password', 'typed, then abandoned');
    fireEvent.click(screen.getByTestId('account-cancel-password'));

    expect(screen.queryByTestId('account-current-password')).toBeNull();
    await openPasswordForm();
    expect((screen.getByTestId('account-current-password') as HTMLInputElement).value).toBe('');
  });

  it('names the account for a password manager, without drawing it twice', async () => {
    show(ADA);
    await openPasswordForm();

    const username = screen.getByTestId('account-username') as HTMLInputElement;
    expect(username.getAttribute('autocomplete')).toBe('username');
    expect(username.value).toBe('ada@example.test');
    expect(username.readOnly).toBe(true);
    expect(username.hidden).toBe(true);
  });

  it('changes the password, closes the form and says every other session has ended', async () => {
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
    expect(screen.queryByTestId('account-current-password')).toBeNull();
    await openPasswordForm();
    for (const field of ['account-current-password', 'account-new-password', 'account-repeat-password']) {
      expect((screen.getByTestId(field) as HTMLInputElement).value).toBe('');
    }
  });

  it('says under the current password that it is wrong, and changes nothing', async () => {
    show(ADA, {
      'POST /auth/password': refused(403, 'invalid_credentials', 'the current password is wrong'),
    });

    await change('not the old one', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-current-password-error').textContent).toBe(
        'The current password is wrong.',
      ),
    );
    expect(screen.getByTestId('account-current-password')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.queryByTestId('account-notice')).toBeNull();
    expect(screen.queryByTestId('account-password-error')).toBeNull();
  });

  /** A refusal answers what was sent; once the field says something else, it no longer applies. */
  it('stops saying the current password is wrong once it is edited', async () => {
    show(ADA, {
      'POST /auth/password': refused(403, 'invalid_credentials', 'the current password is wrong'),
    });

    await change('not the old one', 'a new, longer passphrase');
    await screen.findByTestId('account-current-password-error');

    type('account-current-password', 'the old passphrase');

    expect(screen.queryByTestId('account-current-password-error')).toBeNull();
    expect(screen.getByTestId('account-current-password')).not.toHaveAttribute('aria-invalid');
  });

  it('repeats the minimum the engine enforces under the new password when it is too short', async () => {
    show(ADA, {
      'POST /auth/password': refused(
        400,
        'weak_password',
        'the password must be at least 12 characters long',
      ),
    });

    await change('the old passphrase', 'short');

    await waitFor(() =>
      expect(screen.getByTestId('account-new-password-error').textContent).toBe(
        'The password must be at least 12 characters long.',
      ),
    );
  });

  it('says to try again later after too many wrong attempts, above the action', async () => {
    show(ADA, { 'POST /auth/password': refused(429, 'too_many_attempts') });

    await change('guess', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-password-error').textContent).toBe(
        'Too many attempts. Try again later.',
      ),
    );
  });

  it('says the session has ended when the engine no longer knows the caller', async () => {
    show(ADA, { 'POST /auth/password': refused(401, 'not_signed_in') });

    await change('the old passphrase', 'a new, longer passphrase');

    await waitFor(() =>
      expect(screen.getByTestId('account-password-error').textContent).toMatch(/no longer signed in/i),
    );
  });

  /** There is no reset link to fall back on, so a typo here would lock somebody out. */
  it('will not send two new passwords that differ', async () => {
    const { calls } = show(ADA);
    await openPasswordForm();

    type('account-current-password', 'the old passphrase');
    type('account-new-password', 'a new, longer passphrase');
    type('account-repeat-password', 'a new, longer passphrasf');

    expect(screen.getByTestId('account-mismatch')).toBeTruthy();
    expect(screen.getByTestId('account-save-password')).toBeDisabled();
    expect(calls.some((call) => call.path === '/auth/password')).toBe(false);
  });

  it('states the shortest password the deployment accepts', async () => {
    show(ADA);
    await openPasswordForm();

    await waitFor(() => expect(screen.getByText('At least 12 characters.')).toBeTruthy());
  });

  it('lets each password be read back, saying whether it is shown', async () => {
    show(ADA);
    await openPasswordForm();

    const field = screen.getByTestId('account-new-password') as HTMLInputElement;
    const group = field.closest('[data-slot="input-group"]') as HTMLElement;
    const reveal = within(group).getByRole('button', { name: 'Show password' });
    expect(field.type).toBe('password');
    expect(reveal).toHaveAttribute('aria-pressed', 'false');

    fireEvent.click(reveal);

    expect(field.type).toBe('text');
    expect(within(group).getByRole('button', { name: 'Hide password' })).toHaveAttribute('aria-pressed', 'true');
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
    expect(screen.queryByTestId('account-change-password')).toBeNull();
    expect(screen.queryByTestId('account-current-password')).toBeNull();
  });

  /** A token from another issuer names a role and no row here. */
  it('says there is no account here for a session issued somewhere else', async () => {
    show({ authenticated: true, role: 'support', roles: ['support'], tenant: null });

    await waitFor(() => expect(screen.getByTestId('account-external')).toBeTruthy());
    expect(screen.queryByTestId('account-change-password')).toBeNull();
    expect(screen.queryByTestId('account-no-password')).toBeNull();
    // Signing out is still theirs to do.
    expect(screen.getByTestId('account-sign-out')).toBeTruthy();
    // And the sections it does not have are not offered either.
    const nav = screen.getByRole('navigation', { name: 'Account sections' });
    expect(within(nav).getAllByRole('link').map((link) => link.textContent)).toEqual(['Profile']);
  });

  /**
   * Regression: signing out everywhere ended every browser, application and
   * key on one click, while ending one application asked first.
   */
  it('asks before signing out everywhere, naming what ends with the counts the cards read', async () => {
    const day = 86_400_000;
    const iso = (offset: number) => new Date(Date.now() + offset).toISOString();
    const { calls, signOut } = show(ADA, {
      'GET /auth/applications': json({
        applications: [
          { id: 'g-1', client_name: 'Claude Desktop', redirect_address: null, connected_at: null, last_used_at: null },
          { id: 'g-2', client_name: 'Research Agent', redirect_address: null, connected_at: null, last_used_at: null },
        ],
      }),
      'GET /auth/keys': json({
        keys: [
          { id: 'k-1', name: 'Nightly', created_at: iso(-day), expires_at: iso(60 * day), last_used_at: null, revoke_at: null },
          // Ended already: nothing left to end.
          { id: 'k-2', name: 'Old', created_at: iso(-90 * day), expires_at: iso(-day), last_used_at: null, revoke_at: null },
        ],
      }),
    });
    await screen.findAllByTestId('application');
    await screen.findAllByTestId('key');

    fireEvent.click(screen.getByTestId('account-sign-out-everywhere'));

    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.textContent).toMatch(/this browser, every other browser, 2 connected applications and 1 access key/);
    // Nothing has happened yet.
    expect(calls.some((call) => call.path === '/auth/logout/everywhere')).toBe(false);

    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByRole('alertdialog')).toBeNull());
    expect(calls.some((call) => call.path === '/auth/logout/everywhere')).toBe(false);
    expect(signOut).not.toHaveBeenCalled();
  });

  it('ends every session of the account once confirmed, then leaves the way signing out does', async () => {
    const { calls, signOut } = show(ADA, {
      'POST /auth/logout/everywhere': new Response(null, { status: 204 }),
    });
    fireEvent.click(await screen.findByTestId('account-sign-out-everywhere'));

    const dialog = await screen.findByRole('alertdialog');
    // The cards could not say how many: it is said without a number.
    expect(dialog.textContent).toMatch(/every application you allowed to act as you and every access key/);
    fireEvent.click(within(dialog).getByRole('button', { name: 'Sign out everywhere' }));

    await waitFor(() => expect(signOut).toHaveBeenCalledTimes(1));
    const call = calls.find((entry) => entry.path === '/auth/logout/everywhere');
    // The caller's own account and nobody else's: the request names no one.
    expect(call).toMatchObject({ method: 'POST', body: {}, credentials: 'include' });
  });

  it('stays signed in, and says why in the dialog, when the engine would not end the sessions', async () => {
    const { signOut } = show(ADA, {
      'POST /auth/logout/everywhere': refused(401, 'not_signed_in'),
    });
    fireEvent.click(await screen.findByTestId('account-sign-out-everywhere'));
    const dialog = await screen.findByRole('alertdialog');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Sign out everywhere' }));

    await waitFor(() =>
      expect(screen.getByTestId('account-everywhere-error').textContent).toMatch(/no longer signed in/i),
    );
    expect(screen.getByRole('alertdialog')).toBeTruthy();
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

  it('marks the section in view, following the address', async () => {
    show(ADA);
    const nav = await screen.findByRole('navigation', { name: 'Account sections' });
    const current = () => within(nav).getByRole('link', { current: 'location' }).textContent;

    expect(current()).toBe('Profile');

    act(() => {
      window.location.hash = '#keys';
      window.dispatchEvent(new HashChangeEvent('hashchange'));
    });

    // On the event, not the tick: the marker follows once React has rendered.
    await waitFor(() => expect(current()).toBe('Access keys'));
  });

  /** account-1 below `lg`: the side navigation is hidden, so the sections are listed, ending with Sign out. */
  it('lists the sections for a phone, ending with the one Sign out it has there', async () => {
    const { signOut } = show(ADA);
    const list = await screen.findByRole('navigation', { name: 'Account' });

    expect(list.className).toContain('lg:hidden');
    expect(within(list).getAllByRole('link').map((link) => link.getAttribute('href'))).toEqual([
      '#profile',
      '#password',
      '#applications',
      '#keys',
      '#sessions',
    ]);
    // The header's Sign out is hidden where this list is shown, so there is one at any width.
    expect(screen.getByTestId('account-sign-out').className).toContain('max-lg:hidden');

    fireEvent.click(within(list).getByRole('button', { name: 'Sign out' }));
    expect(signOut).toHaveBeenCalledTimes(1);
  });
});
