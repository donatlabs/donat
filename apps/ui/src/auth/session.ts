/**
 * How a request from this panel is authenticated.
 *
 * There is one way, and it is the same way every other client of this engine
 * is authenticated: a verified token. The panel does not hold that token — the
 * engine put it in an `HttpOnly` session cookie when somebody signed in, no
 * script can read it, and the browser attaches it because every request goes
 * to the engine's own origin (`credentials: 'include'`).
 *
 * So there is nothing here to store, refresh or clear. What is left is the
 * one header that still matters — `X-Donat-Role`, which *selects* among the
 * roles the token already grants and can never add one — and what to do when
 * the engine says the session is gone.
 */

import { DONAT_ROLE, LOGOUT_PATH, SESSION_PATH } from '../env';

/** The panel's own sign-in route; see `pages/login.tsx`. */
export const LOGIN_ROUTE = '/login';

/** What to attach to one outbound GraphQL request. */
export interface RequestAuth {
  readonly headers: Record<string, string>;
  readonly credentials: RequestCredentials;
}

/**
 * Who is signed in, when the engine itself signed them in.
 *
 * A row of the engine's own users. A session whose token another issuer
 * signed names a role and nobody here, and then there is no such record.
 */
export interface SessionUser {
  readonly id: string;
  readonly email: string | null;
  readonly name: string | null;
  /**
   * Whether the account has a password to change. False for somebody who
   * only ever signed in through a single sign-on provider.
   */
  readonly password: boolean;
}

/** What the engine says about the caller it is looking at. */
export interface SessionState {
  readonly authenticated: boolean;
  /** The role this request runs as — the unauthorized one when not signed in. */
  readonly role: string | null;
  /**
   * Every role the caller's token grants.
   *
   * The panel asks the engine to act as one particular role (a stand *is* a
   * role), and a token that does not grant it is refused. Knowing the list is
   * what lets the panel say "this account cannot use this panel" instead of
   * showing an error with a Retry button that can never work.
   *
   * `undefined` means the engine did not say — an older one — which is not the
   * same as an empty list, and must not be read as "this account holds none".
   */
  readonly roles: readonly string[] | undefined;
  /**
   * The tenant this session is in, on a deployment that has tenants.
   *
   * `null` means either that the deployment has none or that this person is
   * signed in and not in one yet — the state a store switcher exists for. The
   * panel reads it to *say* which store it is looking at; it never sends it.
   * The tenant reaches the engine in the token and nowhere else, so a value
   * the browser could set would be a value the browser could change.
   */
  readonly tenant: string | null;
  /**
   * The person, when the engine's own login signed them in. Absent for a
   * caller who brought a token from somewhere else, and for nobody at all.
   */
  readonly user?: SessionUser;
  /**
   * The session is good for nothing but choosing a new password: an operator
   * typed this one, or it was found in a breach list. Only changing it, this
   * report and signing out are answered (ADR api-surfaces/021).
   */
  readonly passwordChangeRequired?: boolean;
}

export interface AuthTransport {
  /** Headers + credentials for one request, as the given role. */
  authorize(role: string): RequestAuth;
  /**
   * Ask the engine who this browser is.
   *
   * Necessary rather than convenient: a deployment that sets an unauthorized
   * role answers an unauthenticated request *successfully*, as that role, so
   * "not signed in" and "this role may see nothing" are identical from here.
   * Without asking, the panel would render an empty screen instead of sending
   * the operator to log in.
   */
  session(): Promise<SessionState>;
  /**
   * Called after the engine rejects a request with 401/403. Nothing here can
   * silently re-authenticate — only a person signing in again can — so this
   * hands the browser to the sign-in screen and answers false: the caller
   * must not retry.
   */
  recover(): Promise<boolean>;
  /** End the session at the engine. */
  signOut(): void;
}

const SIGNED_OUT: SessionState = {
  authenticated: false,
  role: null,
  roles: undefined,
  tenant: null,
};

const text = (value: unknown): string | null =>
  typeof value === 'string' && value !== '' ? value : null;

/** The `user` of a session answer, or nothing when it is not shaped like one. */
function sessionUser(raw: unknown): SessionUser | undefined {
  if (raw === null || typeof raw !== 'object') return undefined;
  const record = raw as Record<string, unknown>;
  const id = text(record.id);
  if (id === null) return undefined;
  return {
    id,
    email: text(record.email),
    name: text(record.name),
    // Only an explicit `true` offers the form: an engine that does not say is
    // not an account known to have a password.
    password: record.password === true,
  };
}

export function createTransport(defaultRole: string = DONAT_ROLE): AuthTransport {
  return {
    // The role is per request because the panel serves several stands, and a
    // stand IS a role: which one is asked for changes with the stand the
    // operator is looking at. It still only selects among the roles the
    // session's token already granted — asking for another is denied.
    //
    // Empty means *let the token decide*. A deployment that grants its
    // operator exactly one role has nothing to select between, and asking it
    // to name that role here is asking it to repeat, at build time, something
    // the token already says. Sending no header is not a weaker request: the
    // engine reads the token's own default role, and a role that token never
    // granted is refused either way.
    authorize: (role = defaultRole) => ({
      headers: { ...(role ? { 'X-Donat-Role': role } : {}) } as Record<string, string>,
      credentials: 'include',
    }),
    async session() {
      try {
        const response = await fetch(SESSION_PATH, { credentials: 'include' });
        if (!response.ok) return SIGNED_OUT;
        const body = (await response.json()) as Record<string, unknown>;
        const user = sessionUser(body.user);
        return {
          authenticated: body.authenticated === true,
          role: typeof body.role === 'string' ? body.role : null,
          // Absent stays absent: an older engine saying nothing is not an
          // account holding nothing, and only one of those is a refusal.
          roles: Array.isArray(body.roles)
            ? body.roles.filter((role): role is string => typeof role === 'string' && role !== '')
            : undefined,
          tenant: text(body.tenant),
          ...(user ? { user } : {}),
          ...(body.password_change_required === true ? { passwordChangeRequired: true } : {}),
        };
      } catch {
        // An engine that cannot be reached is not a signed-out browser; say
        // so rather than bouncing the operator to a login that will not help.
        return SIGNED_OUT;
      }
    },
    async recover() {
      signIn();
      return false;
    },
    signOut() {
      // A navigation rather than a fetch: the engine clears the cookie and
      // sends the browser back to the start, where the shell finds nobody
      // signed in and shows the sign-in screen.
      window.location.assign(LOGOUT_PATH);
    },
  };
}

/**
 * Go and sign in.
 *
 * To this panel's own screen, which asks the engine what it offers — a
 * password, single sign-on, or both — and carries `redirect` through whichever
 * the person picks. Only a path on this origin ever comes back out of it; see
 * `safeRedirect` in `login-api.ts`.
 *
 * A full-page navigation, deliberately. This is reached when a session has
 * ended under a running panel as well as when there never was one, and
 * loading the page again is what guarantees that nothing the last session
 * fetched is still in memory when the next one starts.
 */
export function signIn(returnTo: string = window.location.pathname): void {
  window.location.assign(`${LOGIN_ROUTE}?redirect=${encodeURIComponent(returnTo)}`);
}
