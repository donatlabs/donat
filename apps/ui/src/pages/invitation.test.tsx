import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router';

import InvitationPage from './invitation';
import { json, refused, signedInAs, stubEngine, watchNavigation, type Answer } from '../test-engine';

/**
 * Accepting an invitation, against a stubbed engine.
 *
 * The link is the whole of the invitation — whoever holds it may set the
 * account's password — so the cases worth pinning are the ones around that:
 * the screen says whose account it is before asking for anything, a link that
 * no longer opens anything says so, and the one ending that is neither success
 * nor failure (a password set on an account with no role) reads as what it is.
 */

const ID = '3f0c9a52-0d0e-4a57-9d6e-6f3b1f2a7c11';
const ROUTE = `/auth/invitation/${ID}`;

const open = (over: Record<string, unknown> = {}) =>
  json({ email: 'grace@example.test', name: null, password_min_length: 12, ...over });

function show(routes: Record<string, Answer>) {
  const engine = stubEngine(routes);
  render(
    <MemoryRouter initialEntries={[`/invitation/${ID}`]}>
      <Routes>
        <Route path="/invitation/:id" element={<InvitationPage />} />
      </Routes>
    </MemoryRouter>,
  );
  return engine;
}

const type = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

async function accept(password = 'a long enough passphrase') {
  await waitFor(() => expect(screen.getByTestId('invitation-submit')).toBeTruthy());
  type('invitation-password', password);
  fireEvent.click(screen.getByTestId('invitation-submit'));
}

let navigation: ReturnType<typeof watchNavigation>;

beforeEach(() => {
  navigation = watchNavigation();
});

afterEach(() => {
  navigation.restore();
  vi.unstubAllGlobals();
});

describe('an invitation that is still open', () => {
  it('says whose account it is before asking for anything', async () => {
    const { calls } = show({ [`GET ${ROUTE}`]: open() });

    await waitFor(() =>
      expect((screen.getByTestId('invitation-email') as HTMLInputElement).value).toBe('grace@example.test'),
    );
    // Asked for by the id in the address, and with nothing else. (Beside it,
    // who this browser is already signed in as — a question with no body.)
    expect(calls.filter((call) => call.path !== '/auth/session')).toEqual([
      { method: 'GET', path: ROUTE, body: undefined, credentials: 'include', contentType: undefined },
    ]);
    expect(screen.getByText('At least 12 characters.')).toBeTruthy();
  });

  /** A password manager saves the new password under this, and nobody can change whose it is. */
  it('shows the account as the first, read-only field, and marks the name optional', async () => {
    show({ [`GET ${ROUTE}`]: open() });

    const account = (await screen.findByTestId('invitation-email')) as HTMLInputElement;
    expect(account.readOnly).toBe(true);
    expect(account.getAttribute('autocomplete')).toBe('username');
    const fields = Array.from(document.querySelectorAll('form input')).filter((input) => !(input as HTMLInputElement).hidden);
    expect(fields[0]).toBe(account);
    expect(screen.getByLabelText(/^Name/).id).toBe('invitation-name');
    expect(screen.getByText('(optional)')).toBeTruthy();
  });

  it('starts from the name the account already carries', async () => {
    show({ [`GET ${ROUTE}`]: open({ name: 'Grace Hopper' }) });

    await waitFor(() =>
      expect((screen.getByTestId('invitation-name') as HTMLInputElement).value).toBe('Grace Hopper'),
    );
  });

  it('sets the password, and the same answer signs the person in', async () => {
    const { calls } = show({
      [`GET ${ROUTE}`]: open(),
      [`POST ${ROUTE}`]: signedInAs('grace@example.test'),
    });

    await waitFor(() => expect(screen.getByTestId('invitation-name')).toBeTruthy());
    type('invitation-name', 'Grace Hopper');
    await accept('a long enough passphrase');

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
    expect(calls.find((call) => call.method === 'POST')?.body).toEqual({
      password: 'a long enough passphrase',
      name: 'Grace Hopper',
    });
  });

  /**
   * An operator who copies a link they made and opens it to test it is
   * signed in here as themselves: the page says whose the link is, and
   * continuing ends their session first.
   */
  it('warns a browser signed in as somebody else, and signs them out before accepting', async () => {
    const { calls } = show({
      'GET /auth/session': json({ authenticated: true, role: 'operator', user: { id: 'u-op', email: 'operator@example.test' } }),
      [`GET ${ROUTE}`]: open(),
      'POST /auth/logout': json({}),
      [`POST ${ROUTE}`]: signedInAs('grace@example.test'),
    });

    const warning = await screen.findByTestId('invitation-other-session');
    expect(warning.textContent).toContain('You are signed in as operator@example.test');
    expect(warning.textContent).toContain('This link is for grace@example.test. Continuing signs you out here.');
    await accept();

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
    const posts = calls.filter((call) => call.method === 'POST').map((call) => call.path);
    expect(posts).toEqual(['/auth/logout', ROUTE]);
  });

  it('stops saying who is signed in once continuing signed them out, even if the password is refused', async () => {
    show({
      'GET /auth/session': json({ authenticated: true, role: 'operator', user: { id: 'u-op', email: 'operator@example.test' } }),
      [`GET ${ROUTE}`]: open(),
      'POST /auth/logout': json({}),
      [`POST ${ROUTE}`]: refused(400, 'weak_password', 'Choose a longer password.'),
    });

    await screen.findByTestId('invitation-other-session');
    await accept();
    await waitFor(() => expect(screen.getByTestId('invitation-error').textContent).not.toBe(''));
    expect(screen.queryByTestId('invitation-other-session')).toBeNull();
  });

  it('says nothing to the person the link is for, whatever the case of their address', async () => {
    const { calls } = show({
      'GET /auth/session': json({ authenticated: true, role: 'support', user: { id: 'u-g', email: 'Grace@Example.test' } }),
      [`GET ${ROUTE}`]: open(),
      [`POST ${ROUTE}`]: signedInAs('grace@example.test'),
    });

    await waitFor(() => expect(calls.some((call) => call.path === '/auth/session')).toBe(true));
    await screen.findByTestId('invitation-submit');
    expect(screen.queryByTestId('invitation-other-session')).toBeNull();
    await accept();
    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
    expect(calls.filter((call) => call.method === 'POST').map((call) => call.path)).toEqual([ROUTE]);
  });

  it('reads as choosing a new password when the person asked for the link themselves', async () => {
    const { calls } = show({
      [`GET ${ROUTE}`]: open({ name: 'Grace Hopper', purpose: 'recovery' }),
      [`POST ${ROUTE}`]: signedInAs('grace@example.test'),
    });

    await waitFor(() => expect(screen.getByText('Choose a new password')).toBeTruthy());
    // What setting it will do to whoever is signed in under the old one.
    expect(screen.getByText(/signs this account out everywhere else/i)).toBeTruthy();
    expect((screen.getByTestId('invitation-email') as HTMLInputElement).value).toBe('grace@example.test');
    // They have a name here already; a forgotten password is not a reason to
    // ask for it again, or to send one.
    expect(screen.queryByTestId('invitation-name')).toBeNull();
    await accept('a long enough passphrase');

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
    expect(calls.find((call) => call.method === 'POST')?.body).toEqual({
      password: 'a long enough passphrase',
    });
  });

  it('keeps the form for a password that is too short, and says the minimum', async () => {
    show({
      [`GET ${ROUTE}`]: open(),
      [`POST ${ROUTE}`]: refused(
        400,
        'weak_password',
        'the password must be at least 12 characters long',
      ),
    });

    await accept('short');

    await waitFor(() =>
      expect(screen.getByTestId('invitation-error').textContent).toBe(
        'The password must be at least 12 characters long.',
      ),
    );
    // Nothing was spent: the invitation can still be accepted.
    expect(screen.getByTestId('invitation-submit')).not.toBeDisabled();
    expect(navigation.assign).not.toHaveBeenCalled();
  });

  /**
   * Not a failure and not a sign-in: the password is set and the invitation is
   * spent, but nobody has given the account a role, so there is no session to
   * issue. The form must go — submitting again would only say "not found".
   */
  it('says the password is set and a role is still missing, and stops asking', async () => {
    show({
      [`GET ${ROUTE}`]: open(),
      [`POST ${ROUTE}`]: refused(
        403,
        'no_role',
        'the password is set, but this account has no role on this deployment yet',
      ),
    });

    await accept();

    await waitFor(() => expect(screen.getByTestId('invitation-closed')).toBeTruthy());
    expect(screen.getByTestId('invitation-closed').textContent).toMatch(/your password is set/i);
    expect(screen.getByTestId('invitation-closed-reason').textContent).toMatch(
      /no role on this deployment yet/i,
    );
    expect(screen.queryByTestId('invitation-submit')).toBeNull();
    expect(navigation.assign).not.toHaveBeenCalled();
  });

  it('says the link stopped working if it was used while the page was open', async () => {
    show({
      [`GET ${ROUTE}`]: open(),
      [`POST ${ROUTE}`]: refused(404, 'invitation_not_found'),
    });

    await accept();

    await waitFor(() =>
      expect(screen.getByTestId('invitation-closed-reason').textContent).toMatch(
        /does not exist, was already used, or has expired/i,
      ),
    );
    expect(screen.queryByTestId('invitation-submit')).toBeNull();
  });
});

describe('an invitation that opens nothing', () => {
  /** One answer for all three, on purpose: which it was is not the holder's to learn. */
  it('says it does not exist, was used, or has expired — and asks for no password', async () => {
    show({
      [`GET ${ROUTE}`]: refused(
        404,
        'invitation_not_found',
        'this invitation does not exist, was already used, or has expired',
      ),
    });

    await waitFor(() => expect(screen.getByTestId('invitation-closed')).toBeTruthy());
    expect(screen.getByTestId('invitation-closed-reason').textContent).toMatch(
      /does not exist, was already used, or has expired/i,
    );
    expect(screen.queryByTestId('invitation-password')).toBeNull();
    expect(screen.getByRole('link', { name: /back to signing in/i }).getAttribute('href')).toBe(
      '/login',
    );
  });

  /**
   * The engine mounts the invitation route only where it takes passwords, so
   * on a deployment that does not, the answer is a 404 with nothing in it.
   * That is not a missing invitation and should not be described as one.
   */
  it('says the deployment takes no passwords when the route is not there at all', async () => {
    show({});

    await waitFor(() => expect(screen.getByTestId('invitation-closed')).toBeTruthy());
    expect(screen.getByTestId('invitation-closed-reason').textContent).toMatch(
      /does not sign anybody in with a password/i,
    );
  });

  /**
   * An engine that could not answer has said nothing about the link. Calling
   * the invitation unusable then would send somebody away from one that works.
   */
  it('does not blame the link when the engine could not answer, and asks again when told to', async () => {
    let attempts = 0;
    show({
      [`GET ${ROUTE}`]: () => {
        attempts += 1;
        return attempts === 1
          ? refused(500, 'unavailable', 'the sign-in could not be completed')
          : open();
      },
    });

    await waitFor(() =>
      expect(screen.getByTestId('invitation-unavailable').textContent).toMatch(
        /could not be completed/i,
      ),
    );
    expect(screen.queryByTestId('invitation-closed')).toBeNull();

    fireEvent.click(screen.getByRole('button', { name: /try again/i }));

    await waitFor(() =>
      expect((screen.getByTestId('invitation-email') as HTMLInputElement).value).toBe('grace@example.test'),
    );
  });
});
