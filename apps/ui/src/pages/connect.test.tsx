import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router';

import ConnectPage from './connect';
import { AuthProvider } from '../auth/auth-context';
import type { AuthTransport, SessionState } from '../auth/session';
import { json, stubEngine, watchNavigation, type Answer } from '../test-engine';

/**
 * Letting an application act as you, against a stubbed engine.
 *
 * The decision on this screen hands an application a session of the person's
 * own. So what is pinned is everything around the decision: the person is
 * shown who is asking and where the answer goes before any button exists,
 * nothing is sent to the engine that the person did not choose, nobody who is
 * not signed in gets as far as a button, and a request the engine would not
 * honour never looks approvable.
 */

const REQUEST =
  'response_type=code&client_id=8f2d3c1e-1111-4222-8333-444455556666' +
  '&redirect_uri=http%3A%2F%2Flocalhost%3A33418%2Fcallback' +
  '&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM' +
  '&code_challenge_method=S256&state=client-state';
const ADDRESS = `/connect?${REQUEST}`;
const DESCRIBE = `GET /oauth/client?${REQUEST}`;
const DECIDE = 'POST /oauth/authorize';

const signedIn: SessionState = {
  authenticated: true,
  role: 'support',
  roles: ['support'],
  tenant: null,
  user: { id: 'u-1', email: 'ada@example.test', name: 'Ada', password: true },
};
const signedOut: SessionState = { authenticated: false, role: null, roles: undefined, tenant: null };

const asking = (over: Record<string, unknown> = {}) =>
  json({ client_name: 'Research Agent', redirect_address: 'this computer (port 33418)', ...over });

/** An OAuth-shaped refusal, as the engine's `/oauth/*` routes answer one. */
const oauthRefused = (status: number, error: string, description = '') =>
  json({ error, error_description: description }, status);

function show(routes: Record<string, Answer>, session: SessionState = signedIn, at = ADDRESS) {
  const engine = stubEngine(routes);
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
          <Route path="/connect" element={<ConnectPage />} />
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

describe('a request the engine accepted', () => {
  it('says who is asking, where the answer goes and whom it would act as', async () => {
    const { calls } = show({ [DESCRIBE]: asking() });

    await waitFor(() =>
      expect(screen.getByTestId('connect-client').textContent).toBe('Research Agent'),
    );
    expect(screen.getByTestId('connect-destination').textContent).toBe('this computer (port 33418)');
    expect(screen.getByTestId('connect-who').textContent).toBe('ada@example.test');
    expect(screen.getByTestId('connect-role').textContent).toBe('support');
    // The request went back to the engine exactly as it arrived, to be
    // checked again — and nothing has been decided yet.
    expect(calls).toEqual([
      {
        method: 'GET',
        path: `/oauth/client?${REQUEST}`,
        body: undefined,
        credentials: 'include',
        contentType: undefined,
      },
    ]);
  });

  it('does not present an application with no name as anything in particular', async () => {
    show({ [DESCRIBE]: asking({ client_name: null }) });

    await waitFor(() =>
      expect(screen.getByTestId('connect-client').textContent).toBe('An application'),
    );
  });

  it('sends the answer the person gave and goes where the engine says', async () => {
    const { calls } = show({
      [DESCRIBE]: asking(),
      [DECIDE]: json({ redirect_to: 'http://localhost:33418/callback?code=abc&state=client-state' }),
    });

    await waitFor(() => expect(screen.getByTestId('connect-allow')).toBeTruthy());
    fireEvent.click(screen.getByTestId('connect-allow'));

    await waitFor(() =>
      expect(navigation.assign).toHaveBeenCalledWith(
        'http://localhost:33418/callback?code=abc&state=client-state',
      ),
    );
    const decision = calls.find((call) => call.method === 'POST');
    expect(decision?.contentType).toBe('application/json');
    expect(decision?.credentials).toBe('include');
    expect(decision?.body).toEqual({
      response_type: 'code',
      client_id: '8f2d3c1e-1111-4222-8333-444455556666',
      redirect_uri: 'http://localhost:33418/callback',
      code_challenge: 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM',
      code_challenge_method: 'S256',
      state: 'client-state',
      approve: true,
    });
  });

  it('tells the application no when the person says no', async () => {
    const { calls } = show({
      [DESCRIBE]: asking(),
      [DECIDE]: json({
        redirect_to: 'http://localhost:33418/callback?error=access_denied&state=client-state',
      }),
    });

    await waitFor(() => expect(screen.getByTestId('connect-deny')).toBeTruthy());
    fireEvent.click(screen.getByTestId('connect-deny'));

    await waitFor(() =>
      expect(navigation.assign).toHaveBeenCalledWith(
        'http://localhost:33418/callback?error=access_denied&state=client-state',
      ),
    );
    expect(
      (calls.find((call) => call.method === 'POST')?.body as { approve: boolean }).approve,
    ).toBe(false);
  });

  /**
   * The address is written by whoever sent the person here. An `approve` in
   * it is theirs, not the person's: the answer sent is the button pressed.
   */
  it('sends the button the person pressed, whatever the address says about approving', async () => {
    const forged = `${REQUEST}&approve=true`;
    const { calls } = show(
      {
        [`GET /oauth/client?${forged}`]: asking(),
        [DECIDE]: json({ redirect_to: 'http://localhost:33418/callback?error=access_denied' }),
      },
      signedIn,
      `/connect?${forged}`,
    );
    await waitFor(() => expect(screen.getByTestId('connect-deny')).toBeTruthy());

    fireEvent.click(screen.getByTestId('connect-deny'));

    await waitFor(() => expect(navigation.assign).toHaveBeenCalled());
    const sent = calls.find((call) => call.method === 'POST')?.body as Record<string, unknown>;
    expect(sent.approve).toBe(false);
    // And it is about the request that was described on screen.
    expect(sent.client_id).toBe('8f2d3c1e-1111-4222-8333-444455556666');
    expect(sent.redirect_uri).toBe('http://localhost:33418/callback');
  });

  it('keeps the screen and says so when the answer could not be recorded', async () => {
    show({ [DESCRIBE]: asking(), [DECIDE]: oauthRefused(500, 'server_error') });

    await waitFor(() => expect(screen.getByTestId('connect-allow')).toBeTruthy());
    fireEvent.click(screen.getByTestId('connect-allow'));

    await waitFor(() =>
      expect(screen.getByTestId('connect-error').textContent).toBe(
        'The request could not be completed. Try again in a moment.',
      ),
    );
    expect(navigation.assign).not.toHaveBeenCalled();
    expect((screen.getByTestId('connect-allow') as HTMLButtonElement).disabled).toBe(false);
  });
});

describe('somebody who is not signed in', () => {
  it('is sent to sign in first, and back to exactly this request', async () => {
    const { calls } = show({ [DESCRIBE]: asking() }, signedOut);

    await waitFor(() =>
      expect(navigation.assign).toHaveBeenCalledWith(
        `/login?redirect=${encodeURIComponent(ADDRESS)}`,
      ),
    );
    // Nothing about the request was asked or decided for nobody.
    expect(calls).toEqual([]);
    expect(screen.queryByTestId('connect-allow')).toBeNull();
  });

  it('is sent to sign in when the session ended while the screen was open', async () => {
    show({ [DESCRIBE]: asking(), [DECIDE]: oauthRefused(401, 'login_required') });

    await waitFor(() => expect(screen.getByTestId('connect-allow')).toBeTruthy());
    fireEvent.click(screen.getByTestId('connect-allow'));

    await waitFor(() =>
      expect(navigation.assign).toHaveBeenCalledWith(
        `/login?redirect=${encodeURIComponent(ADDRESS)}`,
      ),
    );
  });
});

describe('a request the engine would not honour', () => {
  it('offers nothing to approve for an application that is not registered', async () => {
    show({
      [DESCRIBE]: oauthRefused(400, 'invalid_client', 'this application is not registered here'),
    });

    await waitFor(() =>
      expect(screen.getByTestId('connect-refused-reason').textContent).toBe(
        'This application is not registered here, or asked to be answered somewhere it did not register. Nothing was shared with it.',
      ),
    );
    expect(screen.queryByTestId('connect-allow')).toBeNull();
    expect(screen.queryByTestId('connect-deny')).toBeNull();
  });

  it('says so when this deployment connects no applications at all', async () => {
    // The route is not mounted: a 404 with no body.
    show({});

    await waitFor(() =>
      expect(screen.getByTestId('connect-refused-reason').textContent).toBe(
        'This deployment does not connect applications.',
      ),
    );
  });

  it('does not take an answer that is not the engine’s for a request to approve', async () => {
    // A development server answering every path with the page itself.
    show({ [DESCRIBE]: json({ unrelated: true }) });

    await waitFor(() => expect(screen.getByTestId('connect-refused')).toBeTruthy());
    expect(screen.queryByTestId('connect-allow')).toBeNull();
  });
});
