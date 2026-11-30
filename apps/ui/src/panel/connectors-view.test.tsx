import { describe, expect, it } from 'vitest';
import { act, fireEvent, render, screen } from '@testing-library/react';
import { MemoryRouter, Route, Routes } from 'react-router';
import { AuthProvider } from '../auth/auth-context';
import type { AuthTransport, SessionState } from '../auth/session';
import { ConfirmConnect, ERROR_CODE, connectErrorSentence, pathOf } from './connectors-view';

/**
 * What Servers and Connections share: the connect question and how the
 * engine's connect routes are read back off the address. The screens' own
 * tests cover the list, the detail and disconnecting.
 */

const SIGNED_IN: AuthTransport = {
  authorize: () => ({ headers: {}, credentials: 'include' }),
  session: async () => ({
    authenticated: true,
    role: 'staff',
    roles: ['staff'],
    tenant: null,
    user: { id: 'u-1', email: 'ana@acme.example', name: 'Ana', password: true },
  }),
  recover: async () => false,
  signOut: () => {},
};

describe('the connect flow', () => {
  it('posts to the origin the panel is on, whatever host the engine names', () => {
    expect(pathOf('http://elsewhere.example/connect/jira')).toBe('/connect/jira');
    expect(pathOf('/connect/crm')).toBe('/connect/crm');
  });

  it('takes only code-shaped refusals off the address', () => {
    expect(ERROR_CODE.test('scope_shortfall')).toBe(true);
    expect(ERROR_CODE.test('provider_access-denied')).toBe(true);
    expect(ERROR_CODE.test('<b>hi</b>')).toBe(false);
    expect(ERROR_CODE.test('Scope Shortfall')).toBe(false);
    expect(ERROR_CODE.test('a'.repeat(73))).toBe(false);
  });

  it('says what a refusal means, and something safe for one it does not know', () => {
    expect(connectErrorSentence('cross_origin')).toContain('did not come from this panel');
    expect(connectErrorSentence('provider_denied')).toContain('turned the connection down');
    expect(connectErrorSentence('anything_else')).toBe('The account could not be connected. Nothing was stored; try again.');
  });

  it('names the person signed in, and continues only through a form posted to the engine', async () => {
    render(
      <AuthProvider transport={SIGNED_IN}>
        <MemoryRouter initialEntries={['/agent/servers?confirm=jira']}>
          <Routes>
            <Route
              path="/agent/servers"
              element={<ConfirmConnect name="jira" connectUrl="http://localhost:8080/connect/jira" back="/agent/servers/back" />}
            />
            <Route path="/agent/servers/back" element={<p>Back where it was</p>} />
          </Routes>
        </MemoryRouter>
      </AuthProvider>,
    );
    expect((await screen.findByTestId('connect-confirm-person')).textContent).toBe('ana@acme.example');
    const form = screen.getByTestId('connect-confirm-continue').closest('form')!;
    expect(form.getAttribute('method')).toBe('post');
    expect(form.getAttribute('action')).toBe('/connect/jira');
    fireEvent.click(screen.getByTestId('connect-confirm-cancel'));
    expect(await screen.findByText('Back where it was')).toBeTruthy();
  });

  /** Regression: Continue was offered while the question still said only "you". */
  it('offers Continue only once it has said who is signed in', async () => {
    let answer!: (session: SessionState) => void;
    const slow: AuthTransport = { ...SIGNED_IN, session: () => new Promise<SessionState>((resolve) => (answer = resolve)) };
    render(
      <AuthProvider transport={slow}>
        <MemoryRouter initialEntries={['/?confirm=jira']}>
          <ConfirmConnect name="jira" connectUrl="/connect/jira" back="/" />
        </MemoryRouter>
      </AuthProvider>,
    );
    expect(screen.getByTestId('connect-confirm-continue')).toBeDisabled();
    expect(screen.queryByTestId('connect-confirm-person')).toBeNull();
    expect(screen.getByTestId('connect-confirm').textContent).not.toMatch(/connected for you/);
    await act(async () => answer(await SIGNED_IN.session()));
    expect(screen.getByTestId('connect-confirm-person').textContent).toBe('ana@acme.example');
    expect(screen.getByTestId('connect-confirm-continue')).toBeEnabled();
  });
});
