import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { ProvisioningScreen } from './provisioning';

/**
 * The Provisioning screen reads the engine's public
 * `/scim/v2/ServiceProviderConfig`: on, it shows where a provider sends
 * people and what it may do; off (404), it says so and how to set it up.
 */

function stubConfig(respond: () => Response | Promise<Response>) {
  const fetch = vi.fn(async (url: string) => {
    expect(url).toBe('/scim/v2/ServiceProviderConfig');
    return respond();
  });
  vi.stubGlobal('fetch', fetch);
  return fetch;
}

function show() {
  render(
    <MemoryRouter>
      <ProvisioningScreen />
    </MemoryRouter>,
  );
}

const CONFIG = {
  patch: { supported: true },
  bulk: { supported: false },
  filter: { supported: true, maxResults: 200 },
  changePassword: { supported: false },
  sort: { supported: false },
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('ProvisioningScreen', () => {
  it('shows the endpoint and what the provider may do when SCIM is served', async () => {
    stubConfig(() => new Response(JSON.stringify(CONFIG), { status: 200 }));
    show();
    const endpoint = await screen.findByTestId('provisioning-endpoint');
    expect(within(endpoint).getByText('On')).toBeTruthy();
    expect(screen.getByTestId('provisioning-url').textContent).toBe(`${window.location.origin}/scim/v2`);
    const served = screen.getByTestId('provisioning-served');
    const row = (name: string) => within(served).getByText(name).closest('tr')!;
    expect(within(row('Rename and change address')).getByText('Yes')).toBeTruthy();
    expect(within(row('Set passwords')).getByText('No')).toBeTruthy();
    expect(within(row('Groups and bulk')).getByText('No')).toBeTruthy();
    expect(row('Find by address').textContent).toContain('up to 200 a page');
  });

  it('says provisioning is off, and how to set it up, when the engine serves no SCIM', async () => {
    stubConfig(() => new Response('{}', { status: 404 }));
    show();
    const endpoint = await screen.findByTestId('provisioning-endpoint');
    expect(within(endpoint).getByText('Off')).toBeTruthy();
    expect(screen.getByTestId('provisioning-off').textContent).toContain('scim.yaml');
    expect(screen.queryByTestId('provisioning-served')).toBeNull();
    expect(screen.getAllByText('scim.yaml').length).toBeGreaterThan(0);
  });

  it('says what went wrong when the engine cannot be read', async () => {
    stubConfig(() => new Response('', { status: 502 }));
    show();
    expect((await screen.findByRole('alert')).textContent).toContain('502');
  });
});
