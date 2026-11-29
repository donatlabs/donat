import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router';
import type { ReactElement } from 'react';

import { ChangePasswordPage } from './change-password';
import { DevicePage } from './device';
import ConnectPage from './connect';
import { AccessKeysCard, ConnectedApplicationsCard } from './account-connections';
import { AuthProvider } from '../auth/auth-context';
import { normaliseUserCode } from '../auth/account-api';
import type { AuthTransport, SessionState } from '../auth/session';
import { json, refused, stubEngine, watchNavigation, type Answer } from '../test-engine';

/**
 * The panel's half of the engine's newer sign-in features: a password
 * somebody else knows (ADR api-surfaces/021), a device signing in with a code
 * (022), connected applications (020) and access keys (023).
 */

const person: SessionState = {
  authenticated: true,
  role: 'support',
  roles: ['support'],
  tenant: null,
  user: { id: 'u-1', email: 'ada@example.test', name: 'Ada', password: true },
};

function mount(element: ReactElement, routes: Record<string, Answer>, session: SessionState = person, at = '/') {
  const engine = stubEngine({ 'GET /auth/providers': json({ password: true, password_min_length: 12, sso: [] }), ...routes });
  const transport: AuthTransport = {
    authorize: () => ({ headers: {}, credentials: 'include' }),
    session: async () => session,
    recover: async () => false,
    signOut: () => {},
  };
  render(
    <MemoryRouter initialEntries={[at]}>
      <AuthProvider transport={transport}>
        <Routes>
          <Route path="*" element={element} />
        </Routes>
      </AuthProvider>
    </MemoryRouter>,
  );
  return engine;
}

let navigation: ReturnType<typeof watchNavigation>;
beforeEach(() => {
  navigation = watchNavigation();
});
afterEach(() => {
  navigation.restore();
  vi.unstubAllGlobals();
});

describe('a password somebody else knows', () => {
  const mustChange: SessionState = { ...person, passwordChangeRequired: true };

  it('is changed here, and then the person goes where they were going', async () => {
    const engine = mount(
      <ChangePasswordPage />,
      { 'POST /auth/password': json({ role: 'support', user: { id: 'u-1', email: 'ada@example.test' } }) },
      mustChange,
      '/password?redirect=%2Finvitations',
    );

    fireEvent.change(await screen.findByTestId('password-current'), { target: { value: 'typed by an operator' } });
    fireEvent.change(screen.getByTestId('password-new'), { target: { value: 'only mine, and long' } });
    fireEvent.change(screen.getByTestId('password-repeat'), { target: { value: 'only mine, and long' } });
    fireEvent.click(screen.getByTestId('password-submit'));

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/invitations'));
    expect(engine.calls.find((call) => call.path === '/auth/password')?.body).toEqual({
      current_password: 'typed by an operator',
      new_password: 'only mine, and long',
    });
  });

  it('says under the new password why it was refused, until it is edited', async () => {
    mount(
      <ChangePasswordPage />,
      { 'POST /auth/password': refused(400, 'same_password', 'the new password is the current one') },
      mustChange,
      '/password',
    );

    fireEvent.change(await screen.findByTestId('password-current'), { target: { value: 'typed by an operator' } });
    fireEvent.change(screen.getByTestId('password-new'), { target: { value: 'typed by an operator' } });
    fireEvent.change(screen.getByTestId('password-repeat'), { target: { value: 'typed by an operator' } });
    fireEvent.click(screen.getByTestId('password-submit'));

    // Under the new password, not at the bottom of the form.
    expect((await screen.findByTestId('password-new-error')).textContent).toMatch(/one you have now/);
    expect(screen.queryByTestId('password-error')).toBeNull();
    fireEvent.change(screen.getByTestId('password-new'), { target: { value: 'something else entirely' } });
    expect(screen.queryByTestId('password-new-error')).toBeNull();
  });

  it('sends a session that may go anywhere straight on', async () => {
    mount(<ChangePasswordPage />, {}, person, '/password?redirect=%2Fusers');
    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/users'));
  });
});

describe('a session good only for choosing a new password', () => {
  const mustChange: SessionState = { ...person, passwordChangeRequired: true };

  it('is sent to choose it from the consent screen, coming back to the same request', async () => {
    mount(<ConnectPage />, {}, mustChange, '/connect?client_id=c-1&state=s');
    await waitFor(() =>
      expect(navigation.assign).toHaveBeenCalledWith(
        `/password?redirect=${encodeURIComponent('/connect?client_id=c-1&state=s')}`,
      ),
    );
  });

  it('is sent to choose it from the device page, coming back to the same code', async () => {
    mount(<DevicePage />, {}, mustChange, '/device?user_code=ABCD-2345');
    await waitFor(() =>
      expect(navigation.assign).toHaveBeenCalledWith(
        `/password?redirect=${encodeURIComponent('/device?user_code=ABCD-2345')}`,
      ),
    );
  });
});

describe('a device signing in with a code', () => {
  it('normalises a code however it was typed', () => {
    expect(normaliseUserCode('abcd 2345')).toBe('ABCD-2345');
    expect(normaliseUserCode('ABCD-2345')).toBe('ABCD-2345');
  });

  it('shows who asks for the code in the link, and approves it', async () => {
    const engine = mount(
      <DevicePage />,
      {
        'GET /oauth/device?user_code=ABCD-2345': json({ client_name: 'CI Agent', user_code: 'ABCD-2345' }),
        'POST /oauth/device': json({ status: 'approved' }),
      },
      person,
      '/device?user_code=abcd-2345',
    );

    expect((await screen.findByTestId('device-client')).textContent).toBe('CI Agent');
    expect(screen.getByTestId('device-user-code').textContent).toBe('ABCD-2345');
    fireEvent.click(screen.getByTestId('device-allow'));

    expect((await screen.findByTestId('device-status')).textContent).toMatch(/now acts as you/);
    expect(engine.calls.find((call) => call.method === 'POST')?.body).toEqual({
      user_code: 'ABCD-2345',
      approve: true,
    });
  });

  it('signs in again when the session ended while the page was open, back to the same code', async () => {
    mount(
      <DevicePage />,
      {
        'GET /oauth/device?user_code=ABCD-2345': json({ client_name: 'CI Agent', user_code: 'ABCD-2345' }),
        'POST /oauth/device': json({ error: 'login_required', error_description: 'sign in first' }, 401),
      },
      person,
      '/device?user_code=ABCD-2345',
    );
    fireEvent.click(await screen.findByTestId('device-allow'));
    await waitFor(() => expect(String(navigation.assign.mock.calls.at(-1)?.[0])).toMatch(/^\/login\?redirect=.*device/));
  });

  it('asks for the code again, without saying which way it failed', async () => {
    mount(
      <DevicePage />,
      { 'GET /oauth/device?user_code=ZZZZ-9999': refused(404, 'invalid_user_code') },
      person,
      '/device?user_code=ZZZZ-9999',
    );
    expect((await screen.findByTestId('device-refused')).textContent).toMatch(/does not exist, was already used, or has expired/);
    expect(screen.getByTestId('device-code')).toBeDefined();
  });
});

describe('the account’s connections', () => {
  it('lists connected applications and ends one', async () => {
    let ended = false;
    const engine = mount(<ConnectedApplicationsCard />, {
      'GET /auth/applications': () =>
        json({
          applications: ended
            ? []
            : [{ id: 'g-1', client_name: 'Claude Desktop', redirect_address: 'this computer (port 33418)', connected_at: '2026-11-29T10:00:00Z', last_used_at: null }],
        }),
      'DELETE /auth/applications/g-1': () => {
        ended = true;
        return new Response(null, { status: 204 });
      },
    });

    expect(await screen.findByText('Claude Desktop')).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: /^end$/i }));
    fireEvent.click(await screen.findByTestId('application-end-confirm'));

    await waitFor(() => expect(screen.queryByText('Claude Desktop')).toBeNull());
    expect(engine.calls.some((call) => call.method === 'DELETE' && call.path === '/auth/applications/g-1')).toBe(true);
  });

  it('says what each key is now, and offers only what can still be done to it', async () => {
    const day = 86_400_000;
    const iso = (offset: number) => new Date(Date.now() + offset).toISOString();
    mount(<AccessKeysCard />, {
      'GET /auth/keys': json({
        keys: [
          { id: 'k-live', name: 'Live', created_at: iso(-day), expires_at: iso(30 * day), last_used_at: null, revoke_at: null },
          { id: 'k-rot', name: 'Rotating', created_at: iso(-day), expires_at: iso(30 * day), last_used_at: null, revoke_at: iso(day) },
          { id: 'k-rev', name: 'Revoked', created_at: iso(-2 * day), expires_at: iso(30 * day), last_used_at: null, revoke_at: iso(-day) },
          { id: 'k-exp', name: 'Old', created_at: iso(-90 * day), expires_at: iso(-day), last_used_at: null, revoke_at: null },
        ],
      }),
    });
    const rows = await screen.findAllByTestId('key');
    const row = (name: string) => rows.find((r) => r.textContent?.includes(name))!;
    const buttons = (name: string) => Array.from(row(name).querySelectorAll('button')).map((b) => b.textContent);

    expect(row('Live').textContent).toMatch(/Active/);
    expect(buttons('Live')).toEqual(['Replace', 'Revoke']);
    expect(row('Rotating').textContent).toMatch(/Stops/);
    expect(buttons('Rotating')).toEqual(['Revoke']);
    expect(row('Revoked').textContent).toMatch(/Revoked/);
    expect(buttons('Revoked')).toEqual([]);
    expect(row('Old').textContent).toMatch(/Expired/);
    expect(buttons('Old')).toEqual([]);
  });

  it('issues a key, shows its value once, and lists it without the value', async () => {
    let issued = false;
    const engine = mount(<AccessKeysCard />, {
      'GET /auth/keys': () =>
        json({
          keys: issued
            ? [{ id: 'k-1', name: 'Nightly report', created_at: '2026-11-29T10:00:00Z', expires_at: '2027-02-27T10:00:00Z', last_used_at: null, revoke_at: null }]
            : [],
        }),
      'POST /auth/keys': () => {
        issued = true;
        return json({ id: 'k-1', name: 'Nightly report', key: 'eyJ.secret.value', expires_at: '2027-02-27T10:00:00Z' }, 201);
      },
    });

    fireEvent.click(await screen.findByTestId('key-new'));
    fireEvent.change(await screen.findByTestId('key-name'), { target: { value: 'Nightly report' } });
    fireEvent.click(screen.getByTestId('key-create'));

    expect((await screen.findByTestId('key-value')).textContent).toBe('eyJ.secret.value');
    expect(engine.calls.find((call) => call.path === '/auth/keys' && call.method === 'POST')?.body).toEqual({
      name: 'Nightly report',
      expires_in_days: 90,
    });
    fireEvent.click(screen.getByTestId('key-done'));

    await waitFor(() => expect(screen.getByTestId('key')).toBeDefined());
    // Listed by name and dates; the value is gone for good.
    expect(screen.queryByText('eyJ.secret.value')).toBeNull();
  });
});
