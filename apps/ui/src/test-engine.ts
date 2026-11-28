import { vi } from 'vitest';

/**
 * A stand-in for the engine's login routes, for the screens that speak to
 * them.
 *
 * Keyed by method and path, because that is the whole of what these screens
 * depend on: which route they called, with what body, and what came back. A
 * route a case did not script answers 404 with no body — which is also what
 * the real engine does for a login route it has not mounted, so an unscripted
 * call fails the way a misconfigured deployment would rather than passing
 * silently.
 */

export type Answer = Response | (() => Response);

export interface EngineCall {
  readonly method: string;
  readonly path: string;
  /** The parsed JSON body, when there was one. */
  readonly body: unknown;
  readonly credentials: RequestCredentials | undefined;
  readonly contentType: string | undefined;
}

export const json = (body: unknown, status = 200, headers: Record<string, string> = {}): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json', ...headers },
  });

/** A refusal in the engine's own shape: a stable code and a sentence. */
export const refused = (
  status: number,
  error: string,
  message = '',
  headers: Record<string, string> = {},
): Response => json({ error, message }, status, headers);

/** The answer to a sign-in that worked. The cookie is the browser's business. */
export const signedInAs = (email: string, role = 'support'): Response =>
  json({ authenticated: true, role, user: { id: 'u-1', email, name: null } });

export function stubEngine(routes: Record<string, Answer>): { calls: EngineCall[] } {
  const calls: EngineCall[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (input, init) => {
      const method = (init?.method ?? 'GET').toUpperCase();
      const path = String(input);
      calls.push({
        method,
        path,
        body: typeof init?.body === 'string' ? JSON.parse(init.body) : undefined,
        credentials: init?.credentials,
        contentType: (init?.headers as Record<string, string> | undefined)?.['content-type'],
      });
      const answer = routes[`${method} ${path}`];
      if (!answer) return new Response(null, { status: 404 });
      // A `Response` can be read once; a case that expects a route to be
      // called twice scripts a function.
      return typeof answer === 'function' ? answer() : answer;
    }),
  );
  return { calls };
}

/**
 * Watch the browser being sent somewhere, without jsdom trying to go.
 *
 * `restore` puts the real `location` back. Leaving the replacement in place
 * freezes the address for every later case in the file, which then routes on
 * whatever this one left behind.
 */
export function watchNavigation(): { assign: ReturnType<typeof vi.fn>; restore: () => void } {
  const original = window.location;
  const assign = vi.fn();
  Object.defineProperty(window, 'location', {
    configurable: true,
    value: { ...original, assign },
  });
  return {
    assign,
    restore: () =>
      Object.defineProperty(window, 'location', { configurable: true, value: original }),
  };
}
