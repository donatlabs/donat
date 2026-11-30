import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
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

let signOut: ReturnType<typeof vi.fn<() => void>>;

function mount(element: ReactElement, routes: Record<string, Answer>, session: SessionState = person, at = '/') {
  const engine = stubEngine({ 'GET /auth/providers': json({ password: true, password_min_length: 12, sso: [] }), ...routes });
  signOut = vi.fn<() => void>();
  const transport: AuthTransport = {
    authorize: () => ({ headers: {}, credentials: 'include' }),
    session: async () => session,
    recover: async () => false,
    signOut,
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
let writeText: ReturnType<typeof vi.fn>;
beforeEach(() => {
  navigation = watchNavigation();
  writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
});
afterEach(() => {
  navigation.restore();
  vi.unstubAllGlobals();
});

const lastNavigation = () => String(navigation.assign.mock.calls.at(-1)?.[0]);

describe('a password somebody else knows', () => {
  const mustChange: SessionState = { ...person, passwordChangeRequired: true };

  it('is changed here, asked for once, and then the person goes where they were going', async () => {
    const engine = mount(
      <ChangePasswordPage />,
      { 'POST /auth/password': json({ role: 'support', user: { id: 'u-1', email: 'ada@example.test' } }) },
      mustChange,
      '/password?redirect=%2Finvitations',
    );

    fireEvent.change(await screen.findByTestId('password-current'), { target: { value: 'typed by an operator' } });
    fireEvent.change(screen.getByTestId('password-new'), { target: { value: 'only mine, and long' } });
    // It can be read back instead of typed twice.
    expect(screen.queryByTestId('password-repeat')).toBeNull();
    fireEvent.click(screen.getByTestId('password-submit'));

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/invitations'));
    expect(engine.calls.find((call) => call.path === '/auth/password')?.body).toEqual({
      current_password: 'typed by an operator',
      new_password: 'only mine, and long',
    });
  });

  it('names the account for a password manager, and uses settings-9’s labels', async () => {
    mount(<ChangePasswordPage />, {}, mustChange, '/password');

    const username = (await screen.findByTestId('password-username')) as HTMLInputElement;
    expect(username.value).toBe('ada@example.test');
    expect(username.readOnly).toBe(true);
    expect(username.getAttribute('autocomplete')).toBe('username');
    expect(screen.getByLabelText('Current password')).toBeTruthy();
    expect(screen.getByLabelText('New password')).toBeTruthy();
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
    fireEvent.click(screen.getByTestId('password-submit'));

    // Under the new password, not at the bottom of the form.
    expect((await screen.findByTestId('password-new-error')).textContent).toMatch(/one you have now/);
    expect(screen.getByTestId('password-new')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.queryByTestId('password-error')).toBeNull();
    fireEvent.change(screen.getByTestId('password-new'), { target: { value: 'something else entirely' } });
    expect(screen.queryByTestId('password-new-error')).toBeNull();
  });

  it('lets somebody who is not this person sign out, and come back to choose theirs', async () => {
    const engine = mount(
      <ChangePasswordPage />,
      { 'POST /auth/logout': new Response(null, { status: 204 }) },
      mustChange,
      '/password?redirect=%2Fusers',
    );

    fireEvent.click(await screen.findByTestId('password-sign-out'));

    await waitFor(() => expect(lastNavigation()).toBe(`/login?redirect=${encodeURIComponent('/password?redirect=%2Fusers')}`));
    expect(engine.calls.some((call) => call.method === 'POST' && call.path === '/auth/logout')).toBe(true);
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

describe('the consent screen', () => {
  const REQUEST = 'client_id=c-1&state=s';

  it('lets somebody who is not the person named sign out, and come back to the same request', async () => {
    const engine = mount(
      <ConnectPage />,
      {
        [`GET /oauth/client?${REQUEST}`]: json({ client_name: 'Research Agent', redirect_address: 'this computer' }),
        'POST /auth/logout': new Response(null, { status: 204 }),
      },
      person,
      `/connect?${REQUEST}`,
    );

    const line = (await screen.findByTestId('connect-sign-out')).closest('p')!;
    expect(line.textContent).toBe('Not you? Sign out');
    fireEvent.click(screen.getByTestId('connect-sign-out'));

    await waitFor(() => expect(lastNavigation()).toBe(`/login?redirect=${encodeURIComponent(`/connect?${REQUEST}`)}`));
    expect(engine.calls.some((call) => call.method === 'POST' && call.path === '/auth/logout')).toBe(true);
  });

  it('offers the way back to the panel when the request cannot be approved', async () => {
    mount(
      <ConnectPage />,
      { [`GET /oauth/client?${REQUEST}`]: json({ error: 'invalid_client' }, 400) },
      person,
      `/connect?${REQUEST}`,
    );

    const outcome = await screen.findByTestId('connect-refused');
    expect(within(outcome).getByRole('link', { name: 'Go to the panel' }).getAttribute('href')).toBe('/');
    expect(outcome.querySelector('[data-slot="auth-icon"]')).not.toBeNull();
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
    // Not a dead end: where the connection can be ended.
    expect(screen.getByRole('link', { name: 'Your account' }).getAttribute('href')).toBe('/account#applications');
  });

  it('offers to connect another device after turning one away', async () => {
    mount(
      <DevicePage />,
      {
        'GET /oauth/device?user_code=ABCD-2345': json({ client_name: 'CI Agent', user_code: 'ABCD-2345' }),
        'POST /oauth/device': json({ status: 'denied' }),
      },
      person,
      '/device?user_code=ABCD-2345',
    );

    fireEvent.click(await screen.findByTestId('device-deny'));
    expect((await screen.findByTestId('device-status')).textContent).toMatch(/was not connected/);
    fireEvent.click(screen.getByRole('button', { name: 'Connect another device' }));

    expect(((await screen.findByTestId('device-code')) as HTMLInputElement).value).toBe('');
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
    await waitFor(() => expect(lastNavigation()).toMatch(/^\/login\?redirect=.*device/));
  });

  it('says under the code that it did not check out, without saying which way it failed', async () => {
    mount(
      <DevicePage />,
      { 'GET /oauth/device?user_code=ZZZZ-9999': refused(404, 'invalid_user_code') },
      person,
      '/device?user_code=ZZZZ-9999',
    );
    expect((await screen.findByTestId('device-code-error')).textContent).toMatch(
      /does not exist, was already used, or has expired/,
    );
    const field = screen.getByTestId('device-code');
    expect(field).toHaveAttribute('aria-invalid', 'true');
    expect(field).toHaveAttribute('aria-describedby', 'device-code-error');
    expect(screen.queryByTestId('device-error')).toBeNull();
  });

  it('takes the code in two groups of four, upper-cased, and says it is checking it', async () => {
    let answer!: (response: Response) => void;
    mount(
      <DevicePage />,
      { 'GET /oauth/device?user_code=ABCD-2345': () => new Promise<Response>((resolve) => (answer = resolve)) as unknown as Response },
      person,
      '/device',
    );

    const field = (await screen.findByTestId('device-code')) as HTMLInputElement;
    // sign-in-11's InputOTP: eight slots, two groups and a separator between them.
    expect(document.querySelectorAll('[data-slot="input-otp-group"]')).toHaveLength(2);
    expect(document.querySelectorAll('[data-slot="input-otp-slot"]')).toHaveLength(8);
    expect(document.querySelector('[data-slot="input-otp-separator"]')).not.toBeNull();
    expect(screen.getByTestId('device-check')).toBeDisabled();

    fireEvent.change(field, { target: { value: 'abcd2345' } });
    expect(field.value).toBe('ABCD2345');

    fireEvent.click(screen.getByTestId('device-check'));
    await waitFor(() => expect(screen.getByTestId('device-check').textContent).toBe('Checking…'));
    await act(async () => answer(json({ client_name: 'CI Agent', user_code: 'ABCD-2345' })));
    expect((await screen.findByTestId('device-client')).textContent).toBe('CI Agent');
  });

  it('drops the dash and spaces from a pasted code', async () => {
    mount(<DevicePage />, {}, person, '/device');
    const field = (await screen.findByTestId('device-code')) as HTMLInputElement;

    fireEvent.paste(field, { clipboardData: { getData: () => 'abcd-23 45' } });

    await waitFor(() => expect(field.value).toBe('ABCD2345'));
  });

  it('lets somebody who is not the person named sign out, and come back to the same code', async () => {
    mount(
      <DevicePage />,
      {
        'GET /oauth/device?user_code=ABCD-2345': json({ client_name: 'CI Agent', user_code: 'ABCD-2345' }),
        'POST /auth/logout': new Response(null, { status: 204 }),
      },
      person,
      '/device?user_code=ABCD-2345',
    );

    fireEvent.click(await screen.findByTestId('device-sign-out'));

    await waitFor(() =>
      expect(lastNavigation()).toBe(`/login?redirect=${encodeURIComponent('/device?user_code=ABCD-2345')}`),
    );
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
