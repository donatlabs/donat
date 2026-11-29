import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  LoginRefusal,
  changePassword,
  explain,
  loadInvitation,
  loadLoginOptions,
  passwordLogin,
  MAX_RETURN_PATH,
  safeRedirect,
  ssoLoginUrl,
} from './login-api';
import { json, refused, signedInAs, stubEngine } from '../test-engine';

afterEach(() => {
  vi.unstubAllGlobals();
});

/**
 * `redirect` arrives in a URL anybody can write. A sign-in screen that
 * forwards to whatever it says is an open redirect on the page people type a
 * password into, so only a path on this origin survives.
 */
describe('where a browser may be sent once it is signed in', () => {
  it('keeps a path on this origin, query and all', () => {
    expect(safeRedirect('/users')).toBe('/users');
    expect(safeRedirect('/orders/7?tab=lines')).toBe('/orders/7?tab=lines');
  });

  it('sends everything else to the start page', () => {
    for (const elsewhere of [
      'https://evil.example/',
      '//evil.example/',
      '/\\evil.example',
      '\\\\evil.example',
      'javascript:alert(1)',
      'users',
      '',
      null,
      undefined,
    ]) {
      expect(safeRedirect(elsewhere), String(elsewhere)).toBe('/');
    }
  });

  it('draws the line on length where the engine draws it', () => {
    // The engine carries the return path through single sign-on in a cookie
    // and gives up past this; a password sign-in must not land somewhere a
    // provider sign-in would not.
    const longest = `/${'a'.repeat(MAX_RETURN_PATH - 1)}`;
    expect(safeRedirect(longest)).toBe(longest);
    expect(safeRedirect(`${longest}a`)).toBe('/');
    // Counted in bytes, as the engine counts.
    expect(safeRedirect(`/${'é'.repeat(MAX_RETURN_PATH / 2)}`)).toBe('/');
  });

  it('refuses a path a browser would read as another site once it drops the control characters', () => {
    // A browser removes tabs and newlines while parsing a URL, so each of
    // these is `//evil.example` by the time it is followed.
    for (const smuggled of ['/\t/evil.example', '/\n/evil.example', '/\r/evil.example', '/a\u0000b', '/a\u007fb']) {
      expect(safeRedirect(smuggled), JSON.stringify(smuggled)).toBe('/');
    }
  });
});

describe('the address that starts single sign-on', () => {
  it('names the provider and where to come back to', () => {
    expect(ssoLoginUrl('google', '/orders/7?tab=lines')).toBe(
      '/sso/login?provider=google&redirect=%2Forders%2F7%3Ftab%3Dlines',
    );
  });

  it('never carries an address on another origin to the engine', () => {
    expect(ssoLoginUrl('generic', 'https://evil.example/')).toBe(
      '/sso/login?provider=generic&redirect=%2F',
    );
  });
});

describe('what the engine says its login offers', () => {
  it('is read as offered: a password, registration, and each provider by name', async () => {
    stubEngine({
      'GET /auth/providers': json({
        password: true,
        signup: true,
        password_min_length: 12,
        sso: [
          { id: 'google', name: 'Google' },
          { id: 'generic', name: 'Acme SSO' },
        ],
      }),
    });

    expect(await loadLoginOptions()).toEqual({
      password: true,
      signup: true,
      // Not said, so not offered: an engine that predates recovery sends none.
      recovery: false,
      passwordMinLength: 12,
      sso: [
        { id: 'google', name: 'Google' },
        { id: 'generic', name: 'Acme SSO' },
      ],
    });
  });

  /**
   * The engine mounts the route only when its login is configured, so a
   * deployment whose callers bring their own tokens answers 404 — with the
   * engine's JSON or with nothing at all, depending on what is in front of it.
   */
  it('is nothing at all on a deployment whose engine serves no login', async () => {
    stubEngine({ 'GET /auth/providers': refused(404, 'not_configured') });
    expect(await loadLoginOptions()).toBeNull();

    stubEngine({});
    expect(await loadLoginOptions()).toBeNull();
  });

  /**
   * A development server with no engine behind it answers every path with the
   * page itself. That is a success with no answer in it, and must not be read
   * as "this deployment offers nothing".
   */
  it('is not taken from a success that is not the engine’s answer', async () => {
    stubEngine({
      'GET /auth/providers': new Response('<!doctype html>', {
        status: 200,
        headers: { 'content-type': 'text/html' },
      }),
    });

    await expect(loadLoginOptions()).rejects.toMatchObject({ code: 'unreachable' });
  });

  it('says the engine could not be reached when it could not', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => {
        throw new Error('offline');
      }),
    );

    await expect(loadLoginOptions()).rejects.toMatchObject({ code: 'unreachable' });
  });
});

describe('a request to the login', () => {
  it('carries the cookie and declares its JSON, and nothing else', async () => {
    const { calls } = stubEngine({ 'POST /auth/login': signedInAs('ada@example.test') });

    const answer = await passwordLogin({ email: 'ada@example.test', password: 'correct horse' });

    expect(calls).toEqual([
      {
        method: 'POST',
        path: '/auth/login',
        body: { email: 'ada@example.test', password: 'correct horse' },
        // The session cookie is set by this answer and sent on every later
        // request; neither happens without it.
        credentials: 'include',
        // The engine's JSON routes refuse a body that does not say it is one.
        contentType: 'application/json',
      },
    ]);
    // Who it was for — never a token: that is in a cookie no script reads.
    expect(answer).toEqual({
      role: 'support',
      user: { id: 'u-1', email: 'ada@example.test', name: null },
      passwordChangeRequired: false,
    });
  });

  /** ADR api-surfaces/021: the session is good for nothing until it changes its password. */
  it('says when the password must be changed before anything else', async () => {
    stubEngine({
      'POST /auth/login': new Response(
        JSON.stringify({
          role: 'support',
          user: { id: 'u-1', email: 'ada@example.test' },
          password_change_required: true,
        }),
        { status: 200, headers: { 'content-type': 'application/json' } },
      ),
    });

    const answer = await passwordLogin({ email: 'ada@example.test', password: 'typed by an operator' });

    expect(answer.passwordChangeRequired).toBe(true);
  });

  it('words the new password refusals for the person, not the engine', () => {
    expect(explain('breached_password')).toMatch(/leaked/);
    expect(explain('same_password')).toMatch(/one you have now/);
    // The engine lists what the password is missing; that sentence is kept.
    expect(
      explain(new LoginRefusal('weak_password', 400, 'a password needs an uppercase letter and a digit')),
    ).toBe('A password needs an uppercase letter and a digit.');
  });

  it('sends a password change under the names the engine reads', async () => {
    const { calls } = stubEngine({ 'POST /auth/password': signedInAs('ada@example.test') });

    await changePassword({ currentPassword: 'old one', newPassword: 'new one, longer' });

    expect(calls[0]?.body).toEqual({
      current_password: 'old one',
      new_password: 'new one, longer',
    });
  });

  it('turns a refusal into its code, its status and when to try again', async () => {
    stubEngine({
      'POST /auth/login': refused(429, 'too_many_attempts', 'too many failed sign-ins', {
        'retry-after': '840',
      }),
    });

    const refusal = await passwordLogin({ email: 'a@b.test', password: 'x' }).catch(
      (cause: unknown) => cause,
    );

    expect(refusal).toBeInstanceOf(LoginRefusal);
    expect(refusal).toMatchObject({ code: 'too_many_attempts', status: 429, retryAfter: 840 });
  });

  /**
   * Every route the engine mounted answers with a code. A 404 without one is
   * a route that is not there: the password routes exist only where a
   * deployment takes passwords.
   */
  it('reads a 404 that carries no code as a route that is not mounted', async () => {
    stubEngine({});

    await expect(loadInvitation('3f0c9a52-0d0e-4a57-9d6e-6f3b1f2a7c11')).rejects.toMatchObject({
      code: 'not_configured',
      status: 404,
    });
  });

  it('escapes an invitation id rather than letting it choose another route', async () => {
    const { calls } = stubEngine({});

    await loadInvitation('../session').catch(() => undefined);

    expect(calls[0]?.path).toBe('/auth/invitation/..%2Fsession');
  });
});

describe('a refusal, said to a person', () => {
  const sentences: Record<string, RegExp> = {
    // Answers of the JSON routes.
    invalid_credentials: /email address or the password is wrong/,
    blocked: /has been blocked/,
    no_role: /no role on this deployment/,
    password_disabled: /does not sign anybody in with a password/,
    signup_disabled: /does not let people register/,
    invalid_email: /not an email address/,
    email_not_allowed: /not allowed to sign in here/,
    weak_password: /too short/,
    email_taken: /already exists/,
    invitation_not_found: /does not exist, was already used, or has expired/,
    not_signed_in: /no longer signed in/,
    no_password: /signs in through a provider/,
    unavailable: /could not be completed/,
    not_configured: /not configured on this deployment/,
    // What the engine sends a browser back with when single sign-on is refused.
    provider_unavailable: /provider could not be reached/,
    no_identity: /did not say who you are/,
    email_not_verified: /has not verified your email address/,
    not_in_group: /not in the group/,
  };

  for (const [code, pattern] of Object.entries(sentences)) {
    it(`explains ${code}`, () => {
      expect(explain(code)).toMatch(pattern);
    });
  }

  it('says when to try again, in the unit somebody would wait in', () => {
    expect(explain(new LoginRefusal('too_many_attempts', 429, '', 840))).toBe(
      'Too many attempts. Try again in 14 minutes.',
    );
    expect(explain(new LoginRefusal('too_many_attempts', 429, '', 40))).toBe(
      'Too many attempts. Try again in 40 seconds.',
    );
    expect(explain(new LoginRefusal('too_many_attempts', 429, '', 1))).toBe(
      'Too many attempts. Try again in 1 second.',
    );
  });

  /** Only the sign-in route says how long; the others just say no. */
  it('says "later" when the engine did not say how long', () => {
    expect(explain(new LoginRefusal('too_many_attempts', 429, ''))).toBe(
      'Too many attempts. Try again later.',
    );
  });

  it('repeats the minimum the engine enforces rather than guessing one', () => {
    expect(
      explain(
        new LoginRefusal('weak_password', 400, 'the password must be at least 12 characters long'),
      ),
    ).toBe('The password must be at least 12 characters long.');
  });

  it('lets a screen say what a code means there', () => {
    expect(
      explain(new LoginRefusal('invalid_credentials', 403, 'the current password is wrong'), {
        invalid_credentials: 'The current password is wrong.',
      }),
    ).toBe('The current password is wrong.');
  });

  it('still says something for a code it has never heard of', () => {
    expect(explain('brand_new_refusal')).toBe('The sign-in was refused (brand_new_refusal).');
    expect(explain(new LoginRefusal('brand_new_refusal', 400, 'the moon is wrong'))).toBe(
      'The moon is wrong.',
    );
  });
});
