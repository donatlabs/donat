import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { MemoryRouter, Route, Routes, useLocation } from 'react-router';
import { AccessKeysCard, keyLifecycle } from './account-connections';
import { clientName, clientSnippets } from '../panel/client-snippets';
import { AuthProvider } from '../auth/auth-context';
import type { AuthTransport } from '../auth/session';
import { json, stubEngine, type Answer } from '../test-engine';

/**
 * The access keys card beyond issuing and revoking: the ready-to-paste ways
 * to connect an AI client with a key just issued, and one key opened in the
 * inspector with its lifecycle.
 */

const DAY = 86_400_000;
const iso = (offset: number) => new Date(Date.now() + offset).toISOString();

let at = '';
function Where() {
  const location = useLocation();
  at = `${location.pathname}${location.search}`;
  return null;
}

function mount(routes: Record<string, Answer>, path = '/account') {
  const engine = stubEngine({ 'GET /auth/providers': json({ password: true, sso: [] }), ...routes });
  const transport: AuthTransport = {
    authorize: () => ({ headers: {}, credentials: 'include' }),
    session: async () => ({ authenticated: true, role: 'support', roles: ['support'], tenant: null }),
    recover: async () => false,
    signOut: vi.fn(),
  };
  render(
    <MemoryRouter initialEntries={[path]}>
      <AuthProvider transport={transport}>
        <Routes>
          <Route
            path="*"
            element={
              <>
                <AccessKeysCard />
                <Where />
              </>
            }
          />
        </Routes>
      </AuthProvider>
    </MemoryRouter>,
  );
  return engine;
}

let writeText: ReturnType<typeof vi.fn>;
beforeEach(() => {
  writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
});
afterEach(() => {
  vi.unstubAllGlobals();
});

describe('connecting an AI client with a key just issued', () => {
  it('names the server after the key, in each client’s own words', () => {
    expect(clientName('Nightly report')).toBe('nightly-report');
    expect(clientName('  Claude — Ada’s laptop! ')).toBe('claude-ada-s-laptop');
    expect(clientName('🙂')).toBe('donat');
    const snippets = clientSnippets({
      mode: 'key',
      keyName: 'Nightly report',
      key: 'eyJ.k',
      graphql: 'https://d.example/v1/graphql',
      mcp: 'https://d.example/mcp',
    });
    const text = (id: string) => snippets.find((entry) => entry.id === id)!.text;
    expect(text('claude-code')).toBe(
      'claude mcp add --transport http nightly-report https://d.example/mcp --header "Authorization: Bearer eyJ.k"',
    );
    expect(JSON.parse(text('other'))).toEqual({
      mcpServers: {
        'nightly-report': { type: 'http', url: 'https://d.example/mcp', headers: { Authorization: 'Bearer eyJ.k' } },
      },
    });
    expect(text('curl')).toContain('curl https://d.example/v1/graphql -H "Authorization: Bearer eyJ.k"');
  });

  it('offers a snippet per client, and copying one keeps the key', async () => {
    let issued = false;
    mount({
      'GET /auth/keys': () =>
        json({
          keys: issued
            ? [{ id: 'k-1', name: 'Nightly report', created_at: iso(-60_000), expires_at: iso(90 * DAY), last_used_at: null, revoke_at: null }]
            : [],
        }),
      'POST /auth/keys': () => {
        issued = true;
        return json({ id: 'k-1', name: 'Nightly report', key: 'eyJ.secret.value', expires_at: iso(90 * DAY) }, 201);
      },
    });
    fireEvent.click(await screen.findByTestId('key-new'));
    fireEvent.change(await screen.findByTestId('key-name'), { target: { value: 'Nightly report' } });
    fireEvent.click(screen.getByTestId('key-create'));
    const clients = await screen.findByTestId('key-clients');
    const snippet = () => within(clients).getByTestId('key-client-snippet').textContent ?? '';
    expect(snippet()).toBe(
      `claude mcp add --transport http nightly-report ${window.location.origin}/mcp --header "Authorization: Bearer eyJ.secret.value"`,
    );
    // The same clients Settings › Assistants offers, from the one module.
    expect(within(clients).getAllByRole('tab').map((tab) => tab.textContent)).toEqual([
      'Claude Code',
      'Claude Desktop',
      'Cursor',
      'Other clients',
      'curl',
    ]);
    fireEvent.click(within(clients).getByTestId('key-client-cursor'));
    await waitFor(() => expect(snippet()).toContain('"mcpServers"'));
    expect(snippet()).toContain('Bearer eyJ.secret.value');
    fireEvent.click(within(clients).getByTestId('key-client-curl'));
    await waitFor(() => expect(snippet()).toMatch(/^curl /));
    // The dialog still says the key is shown once.
    expect(screen.getByTestId('key-dialog').textContent).toContain('This is the only time it is shown');
    // A snippet holds the key: copying it is keeping it, so Done closes.
    fireEvent.click(within(clients).getByTestId('key-client-copy'));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(expect.stringContaining('Bearer eyJ.secret.value')));
    fireEvent.click(screen.getByTestId('key-done'));
    await waitFor(() => expect(screen.queryByTestId('key-dialog')).toBeNull());
    expect(screen.queryByTestId('key-close-question')).toBeNull();
  });
});

describe('one key, opened beside the list', () => {
  const KEYS = [
    { id: 'k-soon', name: 'Soon', created_at: iso(-80 * DAY), expires_at: iso(5 * DAY), last_used_at: iso(-2 * 3_600_000), revoke_at: null },
    { id: 'k-rev', name: 'Revoked', created_at: iso(-20 * DAY), expires_at: iso(30 * DAY), last_used_at: null, revoke_at: iso(-DAY) },
  ];

  it('opens from its name, in the address, with its lifecycle in order and what can still be done', async () => {
    mount({ 'GET /auth/keys': () => json({ keys: KEYS }) });
    const open = await screen.findAllByTestId('key-open');
    fireEvent.click(open.find((button) => button.textContent === 'Soon')!);
    await waitFor(() => expect(new URL(at, 'http://panel').searchParams.get('key')).toBe('k-soon'));
    const inspector = await screen.findByTestId('key-inspector');
    expect(inspector.textContent).toContain('k-soon');
    const steps = [...within(inspector).getByTestId('key-lifecycle').querySelectorAll('li')].map(
      (step) => step.getAttribute('data-testid'),
    );
    expect(steps).toEqual(['key-step-created', 'key-step-used', 'key-step-expires']);
    expect(within(inspector).getByTestId('key-step-expires').textContent).toContain('soon');
    expect(within(inspector).getByTestId('key-inspector-replace')).toBeDefined();
    expect(within(inspector).getByTestId('key-inspector-revoke')).toBeDefined();
    // Replace opens the same dialog the row's menu does.
    fireEvent.click(within(inspector).getByTestId('key-inspector-replace'));
    expect(await screen.findByTestId('key-rotate-dialog')).toBeDefined();
  });

  it('shows an ended key without anything to do, and closes back to the list', async () => {
    mount({ 'GET /auth/keys': () => json({ keys: KEYS }) }, '/account?key=k-rev');
    const inspector = await screen.findByTestId('key-inspector', undefined, { timeout: 5000 });
    const steps = [...within(inspector).getByTestId('key-lifecycle').querySelectorAll('li')].map((step) => ({
      id: step.getAttribute('data-testid'),
      text: step.textContent,
    }));
    // "Never used" stays after the step it follows; the dated ones in time order.
    expect(steps.map((step) => step.id)).toEqual(['key-step-created', 'key-step-used', 'key-step-revoked', 'key-step-expires']);
    expect(steps.find((step) => step.id === 'key-step-used')?.text).toContain('Never used yet');
    expect(within(inspector).queryByTestId('key-inspector-replace')).toBeNull();
    expect(within(inspector).queryByTestId('key-inspector-revoke')).toBeNull();
    fireEvent.click(within(inspector).getByRole('button', { name: 'Close' }));
    await waitFor(() => expect(screen.queryByTestId('key-inspector')).toBeNull());
    expect(new URL(at, 'http://panel').searchParams.get('key')).toBeNull();
  });

  it('orders the lifecycle by time and flags an expiry soon or gone', () => {
    const now = Date.parse('2026-11-30T12:00:00Z');
    const key = (fields: Partial<Record<string, string | null>>) => ({
      id: 'k',
      name: 'k',
      createdAt: '2026-11-01T00:00:00Z',
      expiresAt: '2027-01-30T00:00:00Z',
      lastUsedAt: '2026-11-29T00:00:00Z',
      revokeAt: null,
      ...fields,
    });
    expect(keyLifecycle(key({}), now).map((step) => [step.label, step.flag?.label])).toEqual([
      ['Created', undefined],
      ['Last used', undefined],
      ['Expires', undefined],
    ]);
    expect(keyLifecycle(key({ expiresAt: '2026-12-03T00:00:00Z' }), now).at(-1)?.flag?.label).toBe('soon');
    expect(keyLifecycle(key({ expiresAt: '2026-11-29T00:00:00Z' }), now).at(-1)).toMatchObject({ label: 'Expired', flag: { label: 'expired' } });
    expect(keyLifecycle(key({ revokeAt: '2026-12-01T00:00:00Z' }), now).map((step) => step.label)).toEqual([
      'Created',
      'Last used',
      'Stops (replaced)',
      'Expires',
    ]);
  });
});
