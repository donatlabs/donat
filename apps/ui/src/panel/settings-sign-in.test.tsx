import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { SignInSettingsScreen } from './settings-sign-in';
import { json, stubEngine, type Answer } from '../test-engine';

/**
 * The Sign-in settings screen reads two public documents: `/auth/providers`
 * (the ways a person gets in) and the authorization server's metadata (how an
 * assistant signs a person in). A route the deployment does not mount is
 * "off", never an error.
 */

const PROVIDERS = {
  password: true,
  signup: false,
  recovery: true,
  password_min_length: 12,
  sso: [{ id: 'google', name: 'Google' }],
};

const SERVER = {
  issuer: 'https://app.example.com',
  authorization_endpoint: 'https://app.example.com/oauth/authorize',
  token_endpoint: 'https://app.example.com/oauth/token',
  registration_endpoint: 'https://app.example.com/oauth/register',
  device_authorization_endpoint: 'https://app.example.com/oauth/device_authorization',
};

function show(routes: Record<string, Answer>) {
  const engine = stubEngine(routes);
  render(
    <TooltipProvider>
      <MemoryRouter>
        <SignInSettingsScreen />
      </MemoryRouter>
    </TooltipProvider>,
  );
  return engine;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('SignInSettingsScreen', () => {
  it('says which ways in are on, as the engine says them', async () => {
    show({
      'GET /auth/providers': () => json(PROVIDERS),
      'GET /.well-known/oauth-authorization-server': () => json(SERVER),
    });
    expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Sign-in');
    const facts = await screen.findByTestId('sign-in-facts');
    expect(within(facts).getByTestId('sign-in-password').textContent).toBe('On');
    expect(within(facts).getByTestId('sign-in-min-length').textContent).toBe('12 characters');
    expect(within(facts).getByTestId('sign-in-signup').textContent).toBe('By invitation only');
    expect(within(facts).getByTestId('sign-in-recovery').textContent).toBe('On');
    expect(within(facts).getByTestId('sign-in-sso').textContent).toBe('Google');
    // Each card says where it is declared, and nothing offers to change it.
    expect(within(screen.getByTestId('sign-in-people').closest('[data-slot="card"]') as HTMLElement).getByTestId('declared-in').textContent).toContain(
      'DONAT_AUTH_*',
    );
    expect(screen.queryByRole('textbox', { name: /password/i })).toBeNull();
  });

  it('gives the single sign-on redirect address on the deployment’s public address', async () => {
    show({
      'GET /auth/providers': () => json(PROVIDERS),
      'GET /.well-known/oauth-authorization-server': () => json(SERVER),
    });
    const card = await screen.findByTestId('sign-in-sso-card');
    expect(await within(card).findByDisplayValue('https://app.example.com/sso/callback')).toBeTruthy();
    expect(within(card).getByRole('button', { name: 'Copy the redirect address' })).toBeTruthy();
    expect(within(card).getByTestId('declared-in').textContent).toContain('DONAT_SSO_*');
  });

  it('lists the addresses an assistant’s client signs in through, each to copy', async () => {
    show({
      'GET /auth/providers': () => json(PROVIDERS),
      'GET /.well-known/oauth-authorization-server': () => json(SERVER),
    });
    const endpoints = await screen.findByTestId('sign-in-endpoints');
    const labels = within(endpoints).getAllByRole('term').map((term) => term.textContent);
    expect(labels).toEqual(['Discovery', 'Issuer', 'Authorization', 'Token', 'Registration', 'Device authorization']);
    expect(within(endpoints).getByTestId('sign-in-discovery').textContent).toContain(
      'https://app.example.com/.well-known/oauth-authorization-server',
    );
    expect(within(endpoints).getByRole('button', { name: 'Copy token address' })).toBeTruthy();
    expect(screen.getByTestId('sign-in-connect-assistant').getAttribute('href')).toBe('/settings/assistants');
  });

  it('says both are off where the deployment does not sign people in itself', async () => {
    show({});
    expect((await screen.findByTestId('sign-in-off')).textContent).toContain('does not sign people in itself');
    expect((await screen.findByTestId('sign-in-assistants-off')).textContent).toContain('No assistant can sign in');
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByTestId('sign-in-sso-card')).toBeNull();
  });

  it('leaves out what is off: no shortest password without passwords, no single sign-on card without providers', async () => {
    show({
      'GET /auth/providers': () => json({ ...PROVIDERS, password: false, password_min_length: null, sso: [] }),
    });
    const facts = await screen.findByTestId('sign-in-facts');
    expect(within(facts).getByTestId('sign-in-password').textContent).toBe('Off');
    expect(within(facts).queryByTestId('sign-in-min-length')).toBeNull();
    expect(within(facts).getByTestId('sign-in-sso').textContent).toBe('None');
    expect(screen.queryByTestId('sign-in-sso-card')).toBeNull();
  });

  it('says what went wrong when the engine cannot be read', async () => {
    show({ 'GET /auth/providers': () => new Response('', { status: 502 }) });
    expect((await screen.findByRole('alert')).textContent).toContain('502');
  });
});
