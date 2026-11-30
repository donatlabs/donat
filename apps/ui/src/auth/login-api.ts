/**
 * The engine's login, as this panel speaks to it.
 *
 * The engine keeps its own users and signs them in — by a password, through a
 * single sign-on provider, or both — and every screen that takes part
 * (`pages/login.tsx`, `signup.tsx`, `invitation.tsx`, `account.tsx`) does it
 * through the handful of routes here. They are on this origin, they answer in
 * JSON, and a successful one sets an `HttpOnly` session cookie that this code
 * never sees: what comes back in the body is who signed in, not a credential.
 *
 * A password passes through here on its way to the engine and is kept nowhere
 * — not in storage, not in a module variable, not in an error.
 */

import type { SessionUser } from './session';

const AUTH = '/auth';
const SSO_LOGIN = '/sso/login';

/** One single sign-on provider the deployment configured. */
export interface SsoProvider {
  readonly id: string;
  /** What to call it on a button. */
  readonly name: string;
}

/** What a sign-in screen may offer, as the engine reports it. */
export interface LoginOptions {
  readonly password: boolean;
  /** Whether somebody may register themselves. */
  readonly signup: boolean;
  /** Whether somebody who forgot their password may ask for a link. */
  readonly recovery: boolean;
  /** The shortest password the deployment accepts, where it takes passwords. */
  readonly passwordMinLength: number | null;
  readonly sso: readonly SsoProvider[];
}

/** Whose invitation a link is, and what password it will accept. */
export interface Invitation {
  readonly email: string | null;
  readonly name: string | null;
  /** A link the person asked for themselves, to replace a password they have. */
  readonly recovery: boolean;
  readonly passwordMinLength: number | null;
}

/** Who a successful sign-in was for. */
export interface SignedIn {
  readonly role: string;
  readonly user: Pick<SessionUser, 'id' | 'email' | 'name'>;
  /** Signed in, but only to choose a new password first (ADR api-surfaces/021). */
  readonly passwordChangeRequired: boolean;
}

/**
 * A refusal: the engine's stable `error` code, and what it said.
 *
 * The code is what the screens act on (`explain` turns it into a sentence);
 * the engine's own `message` is kept for the one case where it knows something
 * this panel does not — how long a password has to be.
 */
export class LoginRefusal extends Error {
  constructor(
    readonly code: string,
    readonly status: number,
    message: string,
    /** Seconds until the engine will listen again, when it said. */
    readonly retryAfter?: number,
  ) {
    super(message);
    this.name = 'LoginRefusal';
  }
}

const text = (value: unknown): string | null =>
  typeof value === 'string' && value !== '' ? value : null;

const count = (value: unknown): number | null =>
  typeof value === 'number' && Number.isFinite(value) ? value : null;

export async function jsonBody(response: Response): Promise<Record<string, unknown>> {
  try {
    const body: unknown = await response.json();
    return body !== null && typeof body === 'object' ? (body as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

/**
 * Turn a response that is not a success into a {@link LoginRefusal}.
 *
 * A route the engine mounted always answers with a code. A 404 that carries
 * none is therefore a route that is not there at all — the engine mounts the
 * login only when it is configured, and the password routes only where it
 * takes passwords — so it is read as `not_configured` rather than as a missing
 * record.
 */
export async function refusal(response: Response): Promise<LoginRefusal> {
  const body = await jsonBody(response);
  const code =
    text(body.error) ?? (response.status === 404 ? 'not_configured' : 'unavailable');
  const seconds = Number(response.headers.get('retry-after'));
  return new LoginRefusal(
    code,
    response.status,
    // `/oauth/*` answers in OAuth's shape: the sentence is `error_description`.
    text(body.message) ?? text(body.error_description) ?? '',
    Number.isFinite(seconds) && seconds > 0 ? seconds : undefined,
  );
}

async function send(path: string, body?: unknown): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(`${AUTH}${path}`, {
      method: body === undefined ? 'GET' : 'POST',
      credentials: 'include',
      ...(body === undefined
        ? {}
        : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }),
    });
  } catch {
    throw new LoginRefusal('unreachable', 0, '');
  }
  if (!response.ok) throw await refusal(response);
  return response;
}

function signedIn(body: Record<string, unknown>): SignedIn {
  const user = (body.user ?? {}) as Record<string, unknown>;
  return {
    role: text(body.role) ?? '',
    user: { id: text(user.id) ?? '', email: text(user.email), name: text(user.name) },
    passwordChangeRequired: body.password_change_required === true,
  };
}

/**
 * What the sign-in screen should offer, or `null` when this deployment's
 * engine serves no login — one whose callers bring their own tokens.
 */
export async function loadLoginOptions(): Promise<LoginOptions | null> {
  let response: Response;
  try {
    response = await send('/providers');
  } catch (cause) {
    if (cause instanceof LoginRefusal && cause.status === 404) return null;
    throw cause;
  }
  const body = await jsonBody(response);
  // A success that is not this answer came from something other than the
  // engine — a development server answering every path with the page itself
  // is the usual one. Offering nothing on the strength of it would be a claim
  // about a deployment nobody asked.
  if (typeof body.password !== 'boolean') throw new LoginRefusal('unreachable', 0, '');
  const sso = Array.isArray(body.sso) ? body.sso : [];
  return {
    password: body.password === true,
    signup: body.signup === true,
    recovery: body.recovery === true,
    passwordMinLength: count(body.password_min_length),
    sso: sso.flatMap((entry: unknown) => {
      const provider = (entry ?? {}) as Record<string, unknown>;
      const id = text(provider.id);
      return id === null ? [] : [{ id, name: text(provider.name) ?? id }];
    }),
  };
}

export async function passwordLogin(credentials: {
  email: string;
  password: string;
}): Promise<SignedIn> {
  return signedIn(await jsonBody(await send('/login', credentials)));
}

export async function signUp(registration: {
  email: string;
  password: string;
  name?: string;
}): Promise<SignedIn> {
  return signedIn(await jsonBody(await send('/signup', registration)));
}

export async function loadInvitation(id: string): Promise<Invitation> {
  const body = await jsonBody(await send(`/invitation/${encodeURIComponent(id)}`));
  return {
    email: text(body.email),
    name: text(body.name),
    recovery: body.purpose === 'recovery',
    passwordMinLength: count(body.password_min_length),
  };
}

/**
 * Ask for a link to choose a new password.
 *
 * The engine answers the same whoever the address belongs to — an account, no
 * account, an account with no password — so this resolves the same way for
 * all of them, and the screen can only say "if".
 */
export async function requestRecovery(email: string): Promise<void> {
  await send('/recovery', { email });
}

/**
 * End every session of the signed-in person's account: every browser, and
 * every application they connected. This browser's cookie goes with them.
 */
export async function signOutEverywhere(): Promise<void> {
  await send('/logout/everywhere', {});
}

/**
 * End this browser's session and nothing else, by asking rather than by
 * navigating: the page that asks stays in charge of where the browser goes
 * next — back to the same request, once somebody else has signed in.
 */
export async function endThisSession(): Promise<void> {
  await send('/logout', {});
}

export async function acceptInvitation(
  id: string,
  acceptance: { password: string; name?: string },
): Promise<SignedIn> {
  return signedIn(
    await jsonBody(await send(`/invitation/${encodeURIComponent(id)}`, acceptance)),
  );
}

/**
 * Change the signed-in person's password.
 *
 * The engine ends every session issued before the change and answers with a
 * new one for this browser, so the caller stays signed in and nobody who knew
 * the old password does.
 */
export async function changePassword(change: {
  currentPassword: string;
  newPassword: string;
}): Promise<SignedIn> {
  return signedIn(
    await jsonBody(
      await send('/password', {
        current_password: change.currentPassword,
        new_password: change.newPassword,
      }),
    ),
  );
}

/**
 * Where a browser may be sent once it is signed in: a path on this origin and
 * nothing else.
 *
 * `redirect` arrives in a URL anybody can write, and a sign-in screen that
 * forwards to whatever it says is an open redirect on the one page people
 * type a password into. The rule is the engine's own for the same parameter —
 * starts with one `/`, not two, carries no backslash and no control character,
 * and is no longer than the engine will remember through a single sign-on —
 * and anything else is the start page. The same rule on both sides, so that
 * where somebody lands does not depend on how they signed in.
 */
export const MAX_RETURN_PATH = 2000;

export function safeRedirect(requested: string | null | undefined): string {
  if (
    typeof requested === 'string' &&
    // Bytes, as the engine counts them.
    new TextEncoder().encode(requested).length <= MAX_RETURN_PATH &&
    requested.startsWith('/') &&
    !requested.startsWith('//') &&
    !requested.includes('\\') &&
    !CONTROL_CHARACTER.test(requested)
  ) {
    return requested;
  }
  return '/';
}

/**
 * A tab, a newline, or any other control character.
 *
 * Refused in a path because a browser drops tabs and newlines while parsing a
 * URL: `/<tab>/evil.example` is `//evil.example` — another site — by the time
 * it is followed.
 */
const CONTROL_CHARACTER = /[\u0000-\u001f\u007f]/;

/**
 * The address that starts single sign-on with one provider.
 *
 * A link to follow, never a request to make: the engine answers it by sending
 * the browser to the provider, and brings it back to `redirect` signed in — or
 * to `/login?error=<code>` when the provider's answer is refused.
 */
export function ssoLoginUrl(providerId: string, redirect: string): string {
  const query = new URLSearchParams({ provider: providerId, redirect: safeRedirect(redirect) });
  return `${SSO_LOGIN}?${query.toString()}`;
}

/** The sentence under a new-password field, where the deployment states a minimum. */
export function passwordHint(minLength: number | null): string | undefined {
  return minLength === null ? undefined : `At least ${minLength} characters.`;
}

/** "in 40 seconds", "in 12 minutes" — when a throttled route listens again. */
function retryIn(seconds: number): string {
  if (seconds < 60) {
    const whole = Math.max(1, Math.ceil(seconds));
    return `in ${whole} second${whole === 1 ? '' : 's'}`;
  }
  const minutes = Math.ceil(seconds / 60);
  return `in ${minutes} minute${minutes === 1 ? '' : 's'}`;
}

/** The engine's own sentence, as a sentence: capitalised, with its full stop. */
function sentence(message: string): string {
  const trimmed = message.trim();
  if (trimmed === '') return '';
  const capitalised = trimmed.charAt(0).toUpperCase() + trimmed.slice(1);
  return /[.!?]$/.test(capitalised) ? capitalised : `${capitalised}.`;
}

/**
 * Every refusal the engine's login can answer with, said to a person.
 *
 * Both kinds are here: the `error` of a JSON answer, and the `?error=` the
 * engine sends a browser back to `/login` with when single sign-on is refused.
 * They share a vocabulary — `blocked` means the same thing either way — so
 * they share a table.
 */
const SENTENCES: Record<string, string> = {
  invalid_credentials: 'The email address or the password is wrong.',
  blocked: 'This account has been blocked.',
  no_role:
    'This account has no role on this deployment yet. Somebody who manages its people has to give it one.',
  password_disabled: 'This deployment does not sign anybody in with a password.',
  signup_disabled: 'This deployment does not let people register themselves.',
  recovery_disabled:
    'This deployment does not send password recovery links. Ask whoever manages its people for a new invitation.',
  invalid_email: 'That is not an email address.',
  email_not_allowed: 'This email address is not allowed to sign in here.',
  weak_password: 'That password is too short.',
  breached_password:
    'That password appears in a public list of leaked passwords. Choose one nobody could have seen.',
  same_password: 'The new password is the one you have now. Choose a different one.',
  invalid_user_code: 'This code does not exist, was already used, or has expired. Ask the device for a new one.',
  login_required: 'You are no longer signed in.',
  unauthorized_client: 'This deployment does not let that application connect.',
  too_many_requests: 'Too many attempts. Wait a moment and try again.',
  server_error: 'The engine could not answer. Try again in a moment.',
  application_not_found: 'That application is no longer connected.',
  key_not_found: 'That key no longer exists.',
  key_name_taken: 'This account already has a live key with that name.',
  invalid_name: 'A key needs a name.',
  invalid_expiry: 'A key lives between 1 and 365 days.',
  invalid_grace: 'The old key can go on working for at most 7 days.',
  email_taken: 'An account with this email address already exists.',
  invitation_not_found: 'This invitation does not exist, was already used, or has expired.',
  not_signed_in: 'You are no longer signed in.',
  no_password: 'This account signs in through a provider and has no password to change.',
  not_configured: 'The login is not configured on this deployment.',
  unavailable: 'The sign-in could not be completed. Try again in a moment.',
  unreachable: 'The engine could not be reached. Check the connection and try again.',
  provider_unavailable:
    'The sign-in provider could not be reached, or is no longer configured here. Try again.',
  no_identity: 'The provider did not say who you are, so nobody was signed in.',
  email_not_verified: 'The provider has not verified your email address yet.',
  not_in_group: 'Your account is not in the group this deployment lets in.',
};

/**
 * A sentence for a refusal.
 *
 * `overrides` is for a screen where a code means something more specific than
 * it does in general — "the *current* password is wrong" — and is consulted
 * first. A code nothing here knows is still answered: with the engine's own
 * words when it sent any, and with the code otherwise, because a refusal with
 * no explanation at all reads as a broken page.
 */
export function explain(
  refusal: LoginRefusal | string,
  overrides: Record<string, string> = {},
): string {
  const code = typeof refusal === 'string' ? refusal : refusal.code;
  const said = typeof refusal === 'string' ? '' : refusal.message;
  const retryAfter = typeof refusal === 'string' ? undefined : refusal.retryAfter;

  if (overrides[code]) return overrides[code];
  if (code === 'too_many_attempts') {
    return `Too many attempts. Try again ${retryAfter === undefined ? 'later' : retryIn(retryAfter)}.`;
  }
  // The engine states the minimum it enforces; repeating it beats guessing.
  if (code === 'weak_password' && said) return sentence(said);
  return SENTENCES[code] ?? (sentence(said) || `The sign-in was refused (${code}).`);
}

/** {@link explain}, for whatever a `catch` caught. */
export function explainFailure(cause: unknown, overrides?: Record<string, string>): string {
  if (cause instanceof LoginRefusal) return explain(cause, overrides);
  return SENTENCES.unavailable;
}
