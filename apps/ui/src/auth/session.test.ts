import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { createTransport, signIn } from './session';
import { watchNavigation } from '../test-engine';

/**
 * The panel reads the tenant to *say* which store it is looking at. It never
 * sends one: a tenant reaches the engine in the token and nowhere else, so a
 * value the browser could set would be a value the browser could change.
 */
describe('the session a tenanted engine reports', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const answer = (body: unknown) => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(JSON.stringify(body), { status: 200 })),
    );
  };

  it('carries the store the caller is signed into', async () => {
    answer({ authenticated: true, role: 'staff', roles: ['staff'], tenant: 'tenant-alpha' });
    const state = await createTransport().session();
    expect(state.tenant).toBe('tenant-alpha');
    expect(state.role).toBe('staff');
  });

  /**
   * Signed in and in no store yet is the state a store switcher exists for, so
   * it must be distinguishable from being signed out.
   */
  it('says null for somebody signed in and not in a store', async () => {
    answer({ authenticated: true, role: 'platform_visitor', roles: ['platform_visitor'], tenant: null });
    const state = await createTransport().session();
    expect(state.authenticated).toBe(true);
    expect(state.tenant).toBeNull();
  });

  /** A deployment with no tenants omits the field entirely. */
  it('says null when the engine does not mention tenants at all', async () => {
    answer({ authenticated: true, role: 'support', roles: ['support'] });
    const state = await createTransport().session();
    expect(state.tenant).toBeNull();
  });

  it('says null when the engine cannot be reached', async () => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => {
        throw new Error('offline');
      }),
    );
    const state = await createTransport().session();
    expect(state.authenticated).toBe(false);
    expect(state.tenant).toBeNull();
  });
});

/**
 * `user` is there only for somebody the engine's own login signed in. A token
 * another issuer signed names a role and no row here, and the account screen
 * has to be able to tell the two apart.
 */
describe('who the engine says is signed in', () => {
  afterEach(() => {
    vi.unstubAllGlobals();
  });

  const answer = (body: unknown) => {
    vi.stubGlobal(
      'fetch',
      vi.fn(async () => new Response(JSON.stringify(body), { status: 200 })),
    );
  };

  it('carries the person, and whether there is a password to change', async () => {
    answer({
      authenticated: true,
      role: 'support',
      roles: ['support'],
      user: { id: 'u-1', email: 'ada@example.test', name: 'Ada', password: true },
    });
    const state = await createTransport().session();
    expect(state.user).toEqual({
      id: 'u-1',
      email: 'ada@example.test',
      name: 'Ada',
      password: true,
    });
  });

  it('says there is no password for somebody who signs in through a provider', async () => {
    answer({
      authenticated: true,
      role: 'support',
      roles: ['support'],
      user: { id: 'sso|42', email: 'grace@example.test', name: null, password: false },
    });
    const state = await createTransport().session();
    expect(state.user).toMatchObject({ id: 'sso|42', name: null, password: false });
  });

  it('names nobody for a session another issuer signed', async () => {
    answer({ authenticated: true, role: 'support', roles: ['support'] });
    const state = await createTransport().session();
    expect(state.authenticated).toBe(true);
    expect(state.user).toBeUndefined();
  });

  it('asks with the cookie, because the cookie is the only thing that says who', async () => {
    const fetchStub = vi.fn<typeof fetch>(
      async () => new Response(JSON.stringify({ authenticated: false, role: null }), { status: 200 }),
    );
    vi.stubGlobal('fetch', fetchStub);
    await createTransport().session();
    expect(fetchStub).toHaveBeenCalledWith('/auth/session', { credentials: 'include' });
  });
});

/**
 * The only header the panel adds is the one that selects among the roles a
 * session already holds. Nothing it sends can establish one.
 */
describe('what a request carries', () => {
  it('names the role it wants to act as, and sends the cookie', () => {
    expect(createTransport('support').authorize('support')).toEqual({
      headers: { 'X-Donat-Role': 'support' },
      credentials: 'include',
    });
  });

  it('sends no header at all when the session is to decide the role', () => {
    expect(createTransport('').authorize('')).toEqual({ headers: {}, credentials: 'include' });
  });
});

describe('going to sign in', () => {
  let navigation: ReturnType<typeof watchNavigation>;

  beforeEach(() => {
    navigation = watchNavigation();
  });

  afterEach(() => {
    navigation.restore();
  });

  it('goes to this panel’s own screen, carrying where to come back to', () => {
    signIn('/orders/7');
    expect(navigation.assign).toHaveBeenCalledWith('/login?redirect=%2Forders%2F7');
  });

  /** A refused request means the session is gone, and only a person can make another. */
  it('is what a refused request leads to, and it does not ask for a retry', async () => {
    const retry = await createTransport().recover();
    expect(retry).toBe(false);
    expect(navigation.assign).toHaveBeenCalledTimes(1);
    expect(String(navigation.assign.mock.calls[0]?.[0])).toMatch(/^\/login\?redirect=/);
  });

  it('ends a session at the engine, which is what clears the cookie', () => {
    createTransport().signOut();
    expect(navigation.assign).toHaveBeenCalledWith('/auth/logout');
  });
});
