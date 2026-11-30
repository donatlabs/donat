import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';

import LoginPage from './login';
import { json, refused, signedInAs, stubEngine, watchNavigation, type Answer } from '../test-engine';

/**
 * The sign-in screen against a stubbed engine.
 *
 * What is on screen is the engine's answer to "what do you offer", not a build
 * setting — so every case starts from an answer, and the interesting ones are
 * what the screen does with a refusal: a person typed a password and something
 * said no, and the sentence they read is all they have to go on.
 */

const offers = (over: Record<string, unknown> = {}) =>
  json({ password: true, signup: false, password_min_length: 8, sso: [], ...over });

function show(routes: Record<string, Answer>, at = '/login') {
  const engine = stubEngine(routes);
  render(
    <MemoryRouter initialEntries={[at]}>
      <LoginPage />
    </MemoryRouter>,
  );
  return engine;
}

const type = (testId: string, value: string) =>
  fireEvent.change(screen.getByTestId(testId), { target: { value } });

async function signInWith(email = 'ada@example.test', password = 'correct horse') {
  await waitFor(() => expect(screen.getByTestId('login-submit')).toBeTruthy());
  type('login-email', email);
  type('login-password', password);
  fireEvent.click(screen.getByTestId('login-submit'));
}

let navigation: ReturnType<typeof watchNavigation>;

beforeEach(() => {
  navigation = watchNavigation();
});

afterEach(() => {
  navigation.restore();
  vi.unstubAllGlobals();
});

describe('what the sign-in screen offers', () => {
  it('shows a password form where the deployment takes passwords, and nothing else', async () => {
    show({ 'GET /auth/providers': offers() });

    await waitFor(() => expect(screen.getByTestId('login-email')).toBeTruthy());
    expect(screen.getByTestId('login-password')).toBeTruthy();
    expect(screen.queryByText(/continue with/i)).toBeNull();
    expect(screen.queryByTestId('login-signup')).toBeNull();
  });

  it('starts in the email field, with the frame’s larger targets', async () => {
    show({ 'GET /auth/providers': offers() });

    const email = await screen.findByTestId('login-email');
    expect(document.activeElement).toBe(email);
    expect(email.className).toContain('h-10');
    expect(screen.getByTestId('login-submit')).toHaveAttribute('data-slot', 'button');
    expect(screen.getByTestId('login-submit').className).toContain('h-9');
  });

  it('waits under the title it will have, and says it is waiting', async () => {
    show({ 'GET /auth/providers': () => new Promise<Response>(() => {}) as unknown as Response });

    expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Sign in');
    expect(screen.getByTestId('auth-loading')).toHaveAttribute('aria-live', 'polite');
    expect(screen.getByTestId('auth-loading').textContent).toBe('Loading…');
  });

  it('shows one button per provider, and no password form where there is none', async () => {
    show({
      'GET /auth/providers': offers({
        password: false,
        password_min_length: null,
        sso: [
          { id: 'google', name: 'Google' },
          { id: 'generic', name: 'Acme SSO' },
        ],
      }),
    });

    await waitFor(() => expect(screen.getByText('Continue with Google')).toBeTruthy());
    expect(screen.getByText('Continue with Acme SSO')).toBeTruthy();
    expect(screen.queryByTestId('login-email')).toBeNull();
    expect(screen.queryByTestId('login-password')).toBeNull();
  });

  it('shows both when a deployment offers both', async () => {
    show({ 'GET /auth/providers': offers({ sso: [{ id: 'microsoft', name: 'Microsoft' }] }) });

    await waitFor(() => expect(screen.getByTestId('login-email')).toBeTruthy());
    expect(screen.getByText('Continue with Microsoft')).toBeTruthy();
  });

  it('offers to register only where the deployment lets people register', async () => {
    show({ 'GET /auth/providers': offers({ signup: true }) });

    await waitFor(() => expect(screen.getByTestId('login-signup')).toBeTruthy());
    expect(screen.getByTestId('login-signup').getAttribute('href')).toBe('/signup');
  });

  it('offers a way back in for a forgotten password only where the deployment sends one', async () => {
    show({ 'GET /auth/providers': offers({ recovery: true }) });

    await waitFor(() => expect(screen.getByTestId('login-recover')).toBeTruthy());
    expect(screen.getByTestId('login-recover').getAttribute('href')).toBe('/recover');
  });

  it('does not offer one where the deployment sends none', async () => {
    show({ 'GET /auth/providers': offers() });

    await waitFor(() => expect(screen.getByTestId('login-submit')).toBeTruthy());
    expect(screen.queryByTestId('login-recover')).toBeNull();
  });

  /**
   * Registering sets a password, so an engine that takes none has no route for
   * it — whatever it says about a role for new accounts.
   */
  it('does not offer to register where there is no password to register with', async () => {
    show({
      'GET /auth/providers': offers({
        password: false,
        signup: true,
        sso: [{ id: 'google', name: 'Google' }],
      }),
    });

    await waitFor(() => expect(screen.getByText('Continue with Google')).toBeTruthy());
    expect(screen.queryByTestId('login-signup')).toBeNull();
  });

  /**
   * A deployment whose callers bring their own tokens has no login here. An
   * empty card with a title would read as a broken page; a sentence does not.
   */
  it('says plainly that there is no login here when the engine serves none', async () => {
    show({ 'GET /auth/providers': refused(404, 'not_configured') });

    await waitFor(() => expect(screen.getByTestId('login-off')).toBeTruthy());
    expect(screen.getByTestId('login-off').textContent).toMatch(
      /login is not configured on this deployment/i,
    );
    expect(screen.queryByTestId('login-email')).toBeNull();
    expect(screen.queryByTestId('login-submit')).toBeNull();
  });

  it('says the engine could not be reached, and asks again when told to', async () => {
    let attempts = 0;
    show({
      'GET /auth/providers': () => {
        attempts += 1;
        return attempts === 1 ? new Response('upstream gone', { status: 502 }) : offers();
      },
    });

    await waitFor(() => expect(screen.getByTestId('login-unavailable')).toBeTruthy());
    fireEvent.click(screen.getByRole('button', { name: /try again/i }));

    await waitFor(() => expect(screen.getByTestId('login-email')).toBeTruthy());
  });
});

describe('signing in with a password', () => {
  it('posts the credentials and loads the page somebody was on their way to', async () => {
    const { calls } = show(
      { 'GET /auth/providers': offers(), 'POST /auth/login': signedInAs('ada@example.test') },
      '/login?redirect=%2Forders%2F7',
    );

    await signInWith('ada@example.test', 'correct horse');

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/orders/7'));
    const login = calls.find((call) => call.path === '/auth/login');
    expect(login?.body).toEqual({ email: 'ada@example.test', password: 'correct horse' });
    expect(login?.credentials).toBe('include');
  });

  it('goes to the start page when nothing asked to come back anywhere', async () => {
    show({ 'GET /auth/providers': offers(), 'POST /auth/login': signedInAs('ada@example.test') });

    await signInWith();

    await waitFor(() => expect(navigation.assign).toHaveBeenCalledWith('/'));
  });

  /**
   * The parameter is in a link anybody can send. Each of these would hand a
   * freshly signed-in browser to another origin.
   */
  for (const elsewhere of [
    'https://evil.example/',
    '//evil.example/',
    '/\\evil.example',
    'javascript:alert(1)',
  ]) {
    it(`refuses to be sent to ${elsewhere} afterwards`, async () => {
      show(
        { 'GET /auth/providers': offers(), 'POST /auth/login': signedInAs('ada@example.test') },
        `/login?redirect=${encodeURIComponent(elsewhere)}`,
      );

      await signInWith();

      await waitFor(() => expect(navigation.assign).toHaveBeenCalled());
      expect(navigation.assign).toHaveBeenCalledWith('/');
    });
  }

  /**
   * A wrong address or password is the password field's refusal: said under
   * it, with `aria-invalid`, where the person retypes — not above the button.
   */
  it('says under the password that the address or the password is wrong', async () => {
    show({
      'GET /auth/providers': offers(),
      'POST /auth/login': refused(401, 'invalid_credentials', 'the email address or the password is wrong'),
    });

    await signInWith();

    await waitFor(() =>
      expect(screen.getByTestId('login-password-error').textContent).toMatch(
        /email address or the password is wrong/i,
      ),
    );
    expect(screen.getByTestId('login-password')).toHaveAttribute('aria-invalid', 'true');
    expect(screen.getByTestId('login-password')).toHaveAttribute('aria-describedby', 'login-password-error');
    expect(screen.queryByTestId('login-error')).toBeNull();
    expect(navigation.assign).not.toHaveBeenCalled();

    type('login-password', 'another guess');
    expect(screen.queryByTestId('login-password-error')).toBeNull();
    expect(screen.getByTestId('login-password')).not.toHaveAttribute('aria-invalid');
  });

  const refusals: Array<[string, Response, RegExp]> = [
    ['a blocked account', refused(403, 'blocked', 'this account has been blocked'), /blocked/i],
    [
      'an account nobody gave a role',
      refused(403, 'no_role', 'this account has no role on this deployment'),
      /no role on this deployment/i,
    ],
    [
      'a deployment that takes no passwords',
      refused(404, 'password_disabled'),
      /does not sign anybody in with a password/i,
    ],
    [
      'an engine that could not finish',
      refused(500, 'unavailable', 'the sign-in could not be completed'),
      /could not be completed/i,
    ],
  ];

  for (const [what, response, sentence] of refusals) {
    it(`says so for ${what}, and signs nobody in`, async () => {
      show({ 'GET /auth/providers': offers(), 'POST /auth/login': response });

      await signInWith();

      await waitFor(() => expect(screen.getByTestId('login-error').textContent).toMatch(sentence));
      expect(navigation.assign).not.toHaveBeenCalled();
    });
  }

  it('says when to try again after too many attempts', async () => {
    show({
      'GET /auth/providers': offers(),
      'POST /auth/login': refused(429, 'too_many_attempts', 'too many failed sign-ins', {
        'retry-after': '840',
      }),
    });

    await signInWith();

    await waitFor(() =>
      expect(screen.getByTestId('login-error').textContent).toBe(
        'Too many attempts. Try again in 14 minutes.',
      ),
    );
  });

  it('forgets the password it was given once the engine has refused it', async () => {
    show({
      'GET /auth/providers': offers(),
      'POST /auth/login': refused(401, 'invalid_credentials'),
    });

    await signInWith('ada@example.test', 'not the password');

    await waitFor(() => expect(screen.getByTestId('login-password-error')).toBeTruthy());
    expect((screen.getByTestId('login-password') as HTMLInputElement).value).toBe('');
    // The address stays: it is the half somebody is unlikely to have got wrong.
    expect((screen.getByTestId('login-email') as HTMLInputElement).value).toBe('ada@example.test');
  });
});

describe('signing in through a provider', () => {
  it('links to the engine’s own route, naming the provider and where to come back to', async () => {
    show(
      {
        'GET /auth/providers': offers({
          sso: [
            { id: 'google', name: 'Google' },
            { id: 'generic', name: 'Acme SSO' },
          ],
        }),
      },
      '/login?redirect=%2Forders%2F7',
    );

    await waitFor(() => expect(screen.getByTestId('login-sso-google')).toBeTruthy());
    expect(screen.getByTestId('login-sso-google').getAttribute('href')).toBe(
      '/sso/login?provider=google&redirect=%2Forders%2F7',
    );
    expect(screen.getByTestId('login-sso-generic').getAttribute('href')).toBe(
      '/sso/login?provider=generic&redirect=%2Forders%2F7',
    );
  });

  it('never hands the engine an address on another origin to come back to', async () => {
    show(
      { 'GET /auth/providers': offers({ sso: [{ id: 'google', name: 'Google' }] }) },
      '/login?redirect=https%3A%2F%2Fevil.example%2F',
    );

    await waitFor(() => expect(screen.getByTestId('login-sso-google')).toBeTruthy());
    expect(screen.getByTestId('login-sso-google').getAttribute('href')).toBe(
      '/sso/login?provider=google&redirect=%2F',
    );
  });

  /**
   * A refused single sign-on is a navigation, not an answer to a request: the
   * engine sends the browser back here with a code and nothing else.
   */
  const comebacks: Array<[string, RegExp]> = [
    ['provider_unavailable', /provider could not be reached/i],
    ['no_identity', /did not say who you are/i],
    ['email_not_verified', /has not verified your email address/i],
    ['email_not_allowed', /not allowed to sign in here/i],
    ['not_in_group', /not in the group/i],
    ['no_role', /no role on this deployment/i],
    ['blocked', /blocked/i],
    ['unavailable', /could not be completed/i],
  ];

  for (const [code, sentence] of comebacks) {
    it(`explains ?error=${code} when the engine sends the browser back with it`, async () => {
      show(
        { 'GET /auth/providers': offers({ sso: [{ id: 'google', name: 'Google' }] }) },
        `/login?error=${code}`,
      );

      await waitFor(() => expect(screen.getByTestId('login-error').textContent).toMatch(sentence));
      // And the way in is still there to try again with.
      expect(screen.getByTestId('login-sso-google')).toBeTruthy();
    });
  }
});
