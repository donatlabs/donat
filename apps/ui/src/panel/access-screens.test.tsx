import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter, useLocation } from 'react-router';
import { deserializeResourceState } from '@refinest/react';
import { AppRoutes } from '../app';
import { Providers } from '../components/providers';
import { standsFromEnv } from '../stands';
import { forgetAgentTools } from './agent';
import type { Presentation } from '../stands/types';
import { facetSelection, nextSort, periodFilters, periodHolds, periodStart, withFacet } from './resource-list';
import { expiryLabel, expiresWithinADay } from './field-value';
import { perDay } from './subject-calls';
import { usersWithRole } from './provisioning';

/**
 * The access screens over the engine's own people — users, a person's page,
 * invitations, the sign-in journal — against a stubbed engine that answers
 * GraphQL as the default deployment's `operator` would and `/mcp` as a
 * deployment whose journal the role reads whole.
 */

const NOW = new Date();
const DAY = 86_400_000;
const iso = (offset: number) => new Date(NOW.getTime() + offset).toISOString();

const ADA = {
  id: 'u-ada',
  user_id: 'u-ada',
  user_email: 'ada@example.test',
  user_alias: 'Ada Lovelace',
  user_role: 'support',
  tenant_id: null,
  blocked: false,
  created_at: '2026-11-28T10:00:00Z',
};
const GRACE = { ...ADA, id: 'u-grace', user_id: 'u-grace', user_email: 'grace@example.test', user_alias: 'Grace Hopper', user_role: null };

const KEYS = [
  {
    id: 'k-1',
    key_id: 'k-1',
    user_id: 'u-ada',
    name: 'Nightly report',
    user_role: 'support',
    created_at: iso(-5 * DAY),
    expires_at: iso(60 * DAY),
    last_used_at: iso(-DAY),
    revoke_at: null,
  },
  {
    id: 'k-2',
    key_id: 'k-2',
    user_id: 'u-ada',
    name: 'Old script',
    user_role: 'support',
    created_at: iso(-20 * DAY),
    expires_at: iso(60 * DAY),
    last_used_at: null,
    revoke_at: iso(-2 * DAY),
  },
];

const EVENTS = [
  { id: 3, event_id: 3, at: iso(-60_000), kind: 'sign_in', user_id: 'u-ada', email: null, address: '10.0.0.1', detail: { method: 'password' } },
  {
    id: 2,
    event_id: 2,
    at: iso(-120_000),
    kind: 'sign_in_failed',
    user_id: null,
    email: 'nobody@example.test',
    address: '10.0.0.9',
    detail: { reason: 'credentials' },
  },
  { id: 1, event_id: 1, at: iso(-180_000), kind: 'key_revoked', user_id: 'u-ada', email: null, address: null, key_id: 'k-2', detail: {} },
];

interface Sent {
  query: string;
  variables: Record<string, unknown>;
}

interface Asked {
  name: string;
  arguments: Record<string, unknown>;
}

function Where(): React.ReactElement {
  const location = useLocation();
  return <output data-testid="location">{`${location.pathname}${location.search}`}</output>;
}

const location = () => screen.getByTestId('location').textContent ?? '';

function mount(
  path: string,
  {
    rows = 'shared' as 'shared' | 'own' | 'none',
    roots = ['donat_auth_user', 'donat_auth_invitation', 'donat_auth_event', 'donat_auth_key'],
    presentation = {},
  }: {
    rows?: 'shared' | 'own' | 'none';
    roots?: string[];
    /** Settings laid over a resource's presentation, for a stand that declares more than the default deployment's. */
    presentation?: Record<string, Partial<Presentation>>;
  } = {},
) {
  const sent: Sent[] = [];
  const asked: Asked[] = [];
  forgetAgentTools();
  const json = (body: unknown) =>
    new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (input, init) => {
      const url = String(input);
      if (url.includes('/auth/session')) {
        return json({
          authenticated: true,
          role: 'support',
          roles: ['support'],
          user: { id: 'u-olive', email: 'olive@example.test', name: 'Olive Operator', password: true },
        });
      }
      if (url.includes('/auth/providers')) return json({ password: true, signup: false, sso: [] });
      if (url === '/mcp') {
        const rpc = JSON.parse(String(init?.body)) as { id: unknown; method: string; params?: { name: string; arguments?: Record<string, unknown> } };
        const answer = (result: unknown) => json({ jsonrpc: '2.0', id: rpc.id, result });
        if (rpc.method === 'tools/list') {
          const tools = rows === 'none' ? [] : ['list_calls', 'call_totals', 'describe_journal'];
          return answer({ tools: tools.map((name) => ({ name })) });
        }
        const name = rpc.params?.name ?? '';
        const args = rpc.params?.arguments ?? {};
        asked.push({ name, arguments: args });
        const ok = (value: unknown) =>
          answer({ content: [{ type: 'text', text: JSON.stringify(value) }], structuredContent: value, isError: false });
        if (name === 'describe_journal') {
          return ok({ retention_days: 30, subject: 'x-donat-user-id', recorded: [], readers: [], your_rows: rows, surfaces: ['mcp'], tenanted: false });
        }
        if (name === 'call_totals') {
          const by = (args.by as string[])[0];
          const totals =
            by === 'status'
              ? [
                  { status: 'ok', calls: 40, ok: 40, refused: 0, error: 0, average_ms: 20 },
                  { status: 'refused', calls: 2, ok: 0, refused: 2, error: 0, average_ms: 5 },
                ]
              : by === 'day'
                ? [{ day: new Date(NOW.getTime() - DAY).toISOString().split('T')[0], calls: 42, ok: 40, refused: 2, error: 0, average_ms: 19 }]
                : [{ tool: 'products_lookup', calls: 42, ok: 40, refused: 2, error: 0, average_ms: 19 }];
          return ok({ totals, next: null });
        }
        if (name === 'list_calls') {
          return ok({
            calls: [
              {
                id: 'c-1',
                started_at: iso(-60_000),
                duration_ms: 12,
                surface: 'mcp',
                operation: 'products_lookup',
                operation_name: null,
                role: 'support',
                subject: 'u-ada',
                recorded: {},
                status: 'ok',
                error_code: null,
                request_id: null,
              },
            ],
            next: null,
          });
        }
        return answer({ content: [{ type: 'text', text: `unknown tool: ${name}` }], isError: true });
      }
      const body = JSON.parse((init?.body as string) ?? '{}') as Sent;
      sent.push(body);
      const { query = '', variables = {} } = body;
      if (query.includes('PanelReadableRoots')) {
        return json({ data: { __type: { fields: roots.flatMap((table) => [table, `${table}_by_pk`]).map((name) => ({ name })) } } });
      }
      if (query.includes('PanelDistinct')) {
        return json({ data: { items: [{ user_role: 'operator' }, { user_role: 'support' }, { user_role: null }] } });
      }
      const users = [ADA, GRACE];
      const byId = (list: Record<string, unknown>[]) => list.find((row) => row.id === variables.id) ?? null;
      const data = query.includes('donat_auth_user_by_pk(')
        ? { item: byId(users) }
        : query.includes('donat_auth_event_by_pk(')
          ? { item: byId(EVENTS) }
          : query.includes('donat_auth_key_by_pk(')
            ? { item: byId(KEYS) }
            : query.includes('donat_auth_key(')
              ? { items: KEYS }
              : query.includes('donat_auth_event(')
                ? { items: EVENTS }
                : query.includes('donat_auth_invitation(')
                  ? { items: [] }
                  : query.includes('donat_auth_user(')
                    ? {
                        items:
                          query.includes('_in') && Array.isArray(variables.ids)
                            ? users.filter((u) => (variables.ids as unknown[]).includes(u.id))
                            : users,
                      }
                    : { items: [] };
      return json({ data });
    }),
  );
  const platform = standsFromEnv(undefined, { graphqlUrl: '/v1/graphql', role: 'support' });
  for (const stand of platform) {
    for (const entry of stand.resources) {
      const extra = presentation[entry.name];
      if (extra) entry.presentation = { ...entry.presentation, ...extra };
    }
  }
  render(
    <MemoryRouter initialEntries={[path]}>
      <Providers stands={platform}>
        <AppRoutes />
        <Where />
      </Providers>
    </MemoryRouter>,
  );
  return { sent, asked };
}

/** Base UI opens a menu on a pointer press, not on a synthetic click alone. */
function openMenu(trigger: HTMLElement): void {
  fireEvent.pointerDown(trigger, { button: 0, pointerType: 'mouse' });
  fireEvent.mouseDown(trigger, { button: 0 });
  fireEvent.click(trigger);
}

/** Pick `label` in the select whose trigger has `testId`. */
async function choose(testId: string, label: string) {
  const trigger = await screen.findByTestId(testId, undefined, { timeout: 5000 });
  fireEvent.pointerDown(trigger, { pointerType: 'mouse', button: 0 });
  fireEvent.mouseDown(trigger, { button: 0 });
  fireEvent.click(trigger);
  const option = await screen.findByRole('option', { name: label });
  fireEvent.pointerDown(option, { pointerType: 'mouse', button: 0 });
  fireEvent.mouseDown(option, { button: 0 });
  fireEvent.pointerUp(option, { pointerType: 'mouse', button: 0 });
  fireEvent.mouseUp(option, { button: 0 });
  fireEvent.click(option);
}

const lastList = (sent: Sent[], table: string) => sent.filter((body) => body.query.includes(`List_${table}`)).at(-1);

const urlState = (resource: string) =>
  deserializeResourceState(new URL(location(), 'http://panel').searchParams, {
    resource,
    defaults: { filters: [], sort: [], page: 1, pageSize: 10, search: '', visibleColumns: null },
  });

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('the people list', () => {
  it('opens newest first, said on the Created header, the id breaking ties', async () => {
    const { sent } = mount('/users');
    await waitFor(() => expect(lastList(sent, 'donat_auth_user')?.query).toContain('order_by: [{created_at: desc}, {user_id: desc}]'), {
      timeout: 5000,
    });
    // No page of people was read in another order first.
    expect(sent.filter((body) => body.query.includes('List_donat_auth_user') && !body.query.includes('created_at: desc'))).toEqual([]);
    const header = await screen.findByRole('button', { name: 'Sort by created' });
    expect(header.closest('th')?.getAttribute('aria-sort')).toBe('descending');
    // A click turns it round; it is not swallowed by the default being written back.
    fireEvent.click(header);
    await waitFor(() => expect(urlState('users').sort).toEqual([{ field: 'created_at', direction: 'asc' }]));
  });

  it('filters by the roles people already have, and by having none', async () => {
    const { sent } = mount('/users');
    const facet = await screen.findByRole('button', { name: /^role/i }, { timeout: 5000 });
    openMenu(facet);
    const offered = (await screen.findAllByRole('menuitemcheckbox')).map((item) => item.textContent);
    expect(offered).toEqual(['operator', 'support', 'No role']);
    const distinct = sent.find((body) => body.query.includes('PanelDistinct'));
    expect(distinct?.query).toContain('donat_auth_user(distinct_on: user_role, order_by: { user_role: asc }) { user_role }');
    fireEvent.click(screen.getByRole('menuitemcheckbox', { name: 'support' }));
    await waitFor(() => expect(lastList(sent, 'donat_auth_user')?.variables.where).toEqual({ user_role: { _in: ['support'] } }));
    await waitFor(() => expect(facet.textContent).toContain('support'));
    fireEvent.click(screen.getByRole('menuitemcheckbox', { name: 'No role' }));
    await waitFor(() =>
      expect(lastList(sent, 'donat_auth_user')?.variables.where).toEqual({
        _or: [{ user_role: { _in: ['support'] } }, { user_role: { _is_null: true } }],
      }),
    );
  });

  it('opens a person’s calls from their row, where the role reads everybody’s', async () => {
    mount('/users');
    const trigger = await screen.findAllByRole('button', { name: 'Actions for Ada Lovelace' }, { timeout: 5000 });
    openMenu(trigger[0]!);
    const calls = await screen.findByTestId('row-calls');
    expect(calls.getAttribute('href')).toBe('/agent/calls?subject=u-ada');
  });

  it('lands a row’s Calls on the Calls screen, asking the engine for that person’s calls', async () => {
    const { asked } = mount('/users');
    const trigger = await screen.findAllByRole('button', { name: 'Actions for Ada Lovelace' }, { timeout: 5000 });
    openMenu(trigger[0]!);
    fireEvent.click(await screen.findByTestId('row-calls'));
    await screen.findByTestId('agent-journal', undefined, { timeout: 5000 });
    await waitFor(() => expect(asked.filter((call) => call.name === 'list_calls').at(-1)?.arguments).toMatchObject({ subject: 'u-ada' }));
  });

  it('opens on a role from Provisioning’s group link, the role ticked in its facet', async () => {
    // The link Settings › Provisioning puts on a group's people count.
    const { sent } = mount(usersWithRole('support'));
    await waitFor(() => expect(lastList(sent, 'donat_auth_user')?.variables.where).toEqual({ user_role: { _in: ['support'] } }), {
      timeout: 5000,
    });
    // Never read unfiltered first, and said in the facet as if picked there.
    expect(sent.filter((body) => body.query.includes('List_donat_auth_user') && !body.variables.where)).toEqual([]);
    const facet = await screen.findByRole('button', { name: /^role/i });
    await waitFor(() => expect(facet.textContent).toContain('support'));
  });

  it('offers no Calls to a role that reads only its own calls', async () => {
    const { asked } = mount('/users', { rows: 'own' });
    const trigger = await screen.findAllByRole('button', { name: 'Actions for Ada Lovelace' }, { timeout: 5000 });
    await waitFor(() => expect(asked.some((call) => call.name === 'describe_journal')).toBe(true));
    // Its answer read, not only asked for.
    await new Promise((resolve) => setTimeout(resolve, 100));
    openMenu(trigger[0]!);
    await screen.findAllByRole('menuitem');
    expect(screen.queryByTestId('row-calls')).toBeNull();
  });
});

describe('a person’s page', () => {
  it('lists their access keys, read-only, an ended one muted', async () => {
    mount('/users/u-ada');
    const card = await screen.findByTestId('related-keys', undefined, { timeout: 5000 });
    await waitFor(() => expect(within(card).getByText('Nightly report')).toBeDefined());
    expect(card.textContent).toContain('donat auth key');
    const old = within(card).getByText('Old script').closest('tr')!;
    expect(old.getAttribute('data-ended')).toBe('true');
    expect(within(old).getByText('Revoked')).toBeDefined();
    expect(within(within(card).getByText('Nightly report').closest('tr')!).getByText('Active')).toBeDefined();
    // Nothing on it issues, replaces or ends a key.
    expect(within(card).queryByRole('button', { name: /new|revoke|replace/i })).toBeNull();
    expect(screen.getByRole('tab', { name: 'Access keys' })).toBeDefined();
  });

  it('has no keys tab where the role may not read keys', async () => {
    mount('/users/u-ada', { roots: ['donat_auth_user', 'donat_auth_invitation', 'donat_auth_event'] });
    await screen.findByTestId('related-invitations', undefined, { timeout: 5000 });
    expect(screen.queryByTestId('related-keys')).toBeNull();
    expect(screen.queryByRole('tab', { name: 'Access keys' })).toBeNull();
  });

  it('counts their calls on a tile that opens the Calls tab, with the tab’s figures, chart and tools', async () => {
    const { asked } = mount('/users/u-ada');
    const tile = await screen.findByTestId('subject-calls-tile', undefined, { timeout: 5000 });
    await waitFor(() => expect(tile.textContent).toContain('42'));
    expect(tile.textContent).toContain('2 refused');
    const totals = asked.find((call) => call.name === 'call_totals');
    expect(totals?.arguments).toMatchObject({ by: ['status'], subject: 'u-ada' });
    fireEvent.click(tile);
    // Every day of the window, not the engine's default of the 100 busiest.
    await waitFor(() =>
      expect(asked.find((call) => call.name === 'call_totals' && (call.arguments.by as string[])[0] === 'day')?.arguments.limit).toBe(1000),
    );
    fireEvent.click(tile);
    const tab = await screen.findByTestId('subject-calls');
    await waitFor(() => expect(within(tab).getByTestId('subject-calls-tiles').textContent).toContain('42'));
    await waitFor(() => expect(within(tab).getByTestId('subject-calls-tools').textContent).toContain('products_lookup'));
    expect(within(tab).getByRole('link', { name: 'Calls of products_lookup' }).getAttribute('href')).toBe(
      '/agent/calls?subject=u-ada&tool=products_lookup&range=7d',
    );
    // Each way out keeps the tab's window, so Calls counts what the tab counted.
    expect(within(tab).getByTestId('subject-calls-all').getAttribute('href')).toBe('/agent/calls?subject=u-ada&range=7d');
    await waitFor(() => expect(within(tab).getByTestId('subject-calls-newest').textContent).toContain('products_lookup'));
    for (const call of asked.filter((entry) => entry.name === 'call_totals' || entry.name === 'list_calls')) {
      expect(call.arguments.subject).toBe('u-ada');
    }
  });

  it('lands a top tool of their Calls tab on the Calls screen, narrowed to them and that tool', async () => {
    const { asked } = mount('/users/u-ada');
    fireEvent.click(await screen.findByTestId('subject-calls-tile', undefined, { timeout: 5000 }));
    const tab = await screen.findByTestId('subject-calls');
    fireEvent.click(await within(tab).findByRole('link', { name: 'Calls of products_lookup' }));
    await screen.findByTestId('agent-journal', undefined, { timeout: 5000 });
    await waitFor(() =>
      expect(asked.filter((call) => call.name === 'list_calls').at(-1)?.arguments).toMatchObject({ subject: 'u-ada', tool: 'products_lookup' }),
    );
    await waitFor(() => expect(location()).toBe('/agent/calls?subject=u-ada&tool=products_lookup&range=7d'));
  });

  it('shows neither the tile nor the tab to a role that reads only its own calls', async () => {
    const { asked } = mount('/users/u-ada', { rows: 'own' });
    await screen.findByTestId('related-keys', undefined, { timeout: 5000 });
    await waitFor(() => expect(asked.some((call) => call.name === 'describe_journal')).toBe(true));
    expect(screen.queryByTestId('subject-calls-tile')).toBeNull();
    expect(screen.queryByTestId('tab-calls')).toBeNull();
    expect(asked.filter((call) => call.name === 'call_totals' || call.name === 'list_calls')).toEqual([]);
  });
});

describe('the invitations list', () => {
  const encoded = (filters: unknown[]) =>
    btoa(JSON.stringify({ v: 1, filters })).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');

  it('asks again about "waiting" now, when its address was made days ago', async () => {
    const then = new Date(Date.now() - 3 * DAY).toISOString();
    const old = [{ or: [{ and: [{ field: 'accepted_at', op: 'isNull' }, { field: 'expires_at', op: 'gte', value: then }] }] }];
    const { sent } = mount(`/invitations?invitations.filters=${encoded(old)}`);
    await waitFor(
      () => {
        const where = lastList(sent, 'donat_auth_invitation')?.variables.where as { _and: { expires_at?: { _gte: string } }[] };
        const from = new Date(where._and[1]!.expires_at!._gte).getTime();
        expect(Math.abs(Date.now() - from)).toBeLessThan(60_000);
      },
      { timeout: 5000 },
    );
  });

  it('keeps every link when "All time" is picked over them, rather than going back to the waiting ones', async () => {
    // A list that opens on a default view and is narrowed by a period: an
    // address left with no filters at all would be filled with the default
    // view again, undoing the person's "Show all".
    const { sent } = mount(`/invitations?invitations.filters=${encoded([{ and: [] }])}`, {
      presentation: { invitations: { timeRange: 'created_at' } },
    });
    await waitFor(() => expect(lastList(sent, 'donat_auth_invitation')?.variables.where).toBeUndefined(), { timeout: 5000 });
    await choose('list-range', 'Last 7 days');
    await waitFor(() => expect(urlState('invitations').filters).toEqual([{ field: 'created_at', op: 'gte', value: expect.any(String) }]));
    await choose('list-range', 'All time');
    await waitFor(() => expect(urlState('invitations').filters).toEqual([{ and: [] }]));
    await waitFor(() => expect(lastList(sent, 'donat_auth_invitation')?.variables.where).toBeUndefined());
    // And it stays so: the default view is not written back after a moment.
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(urlState('invitations').filters).toEqual([{ and: [] }]);
  });

  it('clears a search that matched nothing to every link, not back to the waiting ones', async () => {
    const { sent } = mount('/invitations?invitations.q=nobody');
    const clear = await screen.findAllByRole('button', { name: 'Clear filters' }, { timeout: 5000 });
    fireEvent.click(clear[0]!);
    await waitFor(() => expect(urlState('invitations').filters).toEqual([{ and: [] }]));
    await waitFor(() => expect(lastList(sent, 'donat_auth_invitation')?.variables.where).toBeUndefined());
  });
});

describe('the sign-in journal', () => {
  it('says why a sign-in was refused, on the entry', async () => {
    mount('/journal');
    const feed = await screen.findByTestId('activity', undefined, { timeout: 5000 });
    await waitFor(() => expect(within(feed).getByText('Sign-in refused · wrong password')).toBeDefined());
  });

  it('is narrowed to a period from the toolbar, its name in the address', async () => {
    const { sent } = mount('/journal');
    await screen.findByTestId('activity', undefined, { timeout: 5000 });
    await choose('list-range', 'Last 7 days');
    await waitFor(() => expect(new URL(location(), 'http://panel').searchParams.get('range')).toBe('7d'));
    await waitFor(() => expect(lastList(sent, 'donat_auth_event')?.variables.where).toHaveProperty('at._gte'));
    const from = new Date(String((lastList(sent, 'donat_auth_event')?.variables.where as { at: { _gte: string } }).at._gte));
    expect(Math.abs(Date.now() - 7 * DAY - from.getTime())).toBeLessThan(2 * 60_000);
    await choose('list-range', 'All time');
    await waitFor(() => expect(lastList(sent, 'donat_auth_event')?.variables.where).toBeUndefined());
    expect(new URL(location(), 'http://panel').searchParams.get('range')).toBeNull();
  });

  it('says "Since" a period picked another day, rather than calling it the last seven days', async () => {
    const old = new Date(Date.now() - 30 * DAY).toISOString();
    const filters = btoa(JSON.stringify({ v: 1, filters: [{ field: 'at', op: 'gte', value: old }] }))
      .replace(/\+/g, '-')
      .replace(/\//g, '_')
      .replace(/=+$/, '');
    // Even where the address still names the period it was picked as.
    mount(`/journal?journal.filters=${filters}&range=7d`);
    const trigger = await screen.findByTestId('list-range', undefined, { timeout: 5000 });
    expect(trigger.textContent).toMatch(/^Since /);
  });

  it('is searched by the person or by the address typed', async () => {
    const { sent } = mount('/journal');
    const box = await screen.findByRole('searchbox', { name: 'Search by person or address' }, { timeout: 5000 });
    fireEvent.change(box, { target: { value: 'lovelace' } });
    await waitFor(() =>
      expect(lastList(sent, 'donat_auth_event')?.variables.where).toEqual({
        _or: [
          { email: { _ilike: '%lovelace%' } },
          { user: { _or: [{ user_email: { _ilike: '%lovelace%' } }, { user_alias: { _ilike: '%lovelace%' } }] } },
        ],
      }),
    );
  });

  it('opens an entry beside the feed, and moves to the next with j', async () => {
    mount('/journal');
    const feed = await screen.findByTestId('activity', undefined, { timeout: 5000 });
    const refused = await within(feed).findByRole('button', { name: 'Sign-in refused · wrong password' });
    fireEvent.click(refused);
    await waitFor(() => expect(new URL(location(), 'http://panel').searchParams.get('event')).toBe('2'));
    // The entry stays on this page: no record page was opened.
    expect(new URL(location(), 'http://panel').pathname).toBe('/journal');
    const inspector = await screen.findByTestId('entry-inspector');
    expect(within(inspector).getByText('Why')).toBeDefined();
    expect(within(inspector).getByText('wrong password')).toBeDefined();
    expect(within(inspector).getByText('nobody@example.test')).toBeDefined();
    fireEvent.keyDown(window, { key: 'j' });
    await waitFor(() => expect(new URL(location(), 'http://panel').searchParams.get('event')).toBe('1'));
    fireEvent.keyDown(window, { key: 'k' });
    await waitFor(() => expect(new URL(location(), 'http://panel').searchParams.get('event')).toBe('2'));
  });

  it('leads from an entry to every event of the person it is about', async () => {
    mount('/journal?event=3');
    const inspector = await screen.findByTestId('entry-inspector', undefined, { timeout: 5000 });
    const narrow = await within(inspector).findByTestId('entry-inspector-narrow');
    expect(narrow.textContent).toBe('Every event for this person');
    fireEvent.click(narrow);
    await waitFor(() => expect(urlState('journal').filters).toEqual([{ field: 'user_id', op: 'eq', value: 'u-ada' }]));
  });
});

describe('the pieces, alone', () => {
  it('turns a sort round on the default column rather than clearing it back to itself', () => {
    const preset = { field: 'created_at', direction: 'desc' as const };
    expect(nextSort([preset], 'created_at', preset)).toEqual([{ field: 'created_at', direction: 'asc' }]);
    expect(nextSort([{ field: 'created_at', direction: 'asc' }], 'created_at', preset)).toEqual([preset]);
    expect(nextSort([preset], 'user_alias', preset)).toEqual([{ field: 'user_alias', direction: 'asc' }]);
    // Another column runs the usual round and lands on the default again, said as it is.
    expect(nextSort([{ field: 'user_alias', direction: 'desc' }], 'user_alias', preset)).toEqual([preset]);
    expect(nextSort([{ field: 'user_alias', direction: 'desc' }], 'user_alias')).toEqual([]);
  });

  it('believes a period’s name only while its pinned start still fits it', () => {
    const now = new Date('2026-11-30T15:42:10Z');
    const start = periodStart('7d', now)!;
    expect(periodHolds('7d', start, now)).toBe(true);
    // An hour on, still the last seven days; three weeks on, it is not.
    expect(periodHolds('7d', start, new Date(now.getTime() + 3_600_000))).toBe(true);
    expect(periodHolds('7d', start, new Date(now.getTime() + 21 * DAY))).toBe(false);
    expect(periodHolds('today', periodStart('today', now), now)).toBe(true);
    expect(periodHolds('today', periodStart('today', new Date(now.getTime() - DAY)), now)).toBe(false);
    expect(periodHolds('all', start, now)).toBe(false);
  });

  it('reads back what a facet wrote, values and none alike', () => {
    const both = withFacet([], 'user_role', ['support', '__none__']);
    expect(both).toEqual([{ or: [{ field: 'user_role', op: 'in', value: ['support'] }, { field: 'user_role', op: 'isNull' }] }]);
    expect(facetSelection(both, 'user_role')?.picked).toEqual(['support', '__none__']);
    expect(withFacet(both, 'user_role', [])).toEqual([]);
  });

  it('says "every row" when a period is dropped from a list that opens filtered, and nothing more where it does not', () => {
    const now = new Date('2026-11-30T12:00:00.000Z');
    const week = { field: 'at', op: 'gte', value: '2026-11-23T12:00:00.000Z' };
    expect(periodFilters([{ and: [] }], 'at', 'all', { opensFiltered: true, now })).toEqual([{ and: [] }]);
    expect(periodFilters([week], 'at', 'all', { opensFiltered: true, now })).toEqual([{ and: [] }]);
    expect(periodFilters([week], 'at', 'all', { now })).toEqual([]);
    // Another condition stays, and is enough on its own.
    const other = { field: 'kind', op: 'eq', value: 'sign_in' };
    expect(periodFilters([other, week], 'at', 'all', { opensFiltered: true, now })).toEqual([other]);
    expect(periodFilters([{ and: [] }], 'at', '7d', { opensFiltered: true, now })).toEqual([week]);
  });

  it('starts a period at the reader’s midnight for today, else so many hours back', () => {
    const at = new Date('2026-11-30T15:42:10Z');
    const midnight = new Date(at);
    midnight.setHours(0, 0, 0, 0);
    expect(periodStart('today', at)).toBe(midnight.toISOString());
    expect(periodStart('24h', at)).toBe('2026-11-29T15:42:00.000Z');
    expect(periodStart('all', at)).toBeUndefined();
  });

  it('says an expiry in words, both ways', () => {
    const now = new Date('2026-11-30T12:00:00Z');
    const at = (hours: number) => new Date(now.getTime() + hours * 3_600_000);
    expect(expiryLabel(at(3 * 24 + 1), now)).toBe('Expires in 3 days');
    expect(expiryLabel(at(30), now)).toBe('Expires tomorrow');
    expect(expiryLabel(at(5), now)).toBe('Expires today');
    expect(expiryLabel(at(-5), now)).toBe('Expired today');
    expect(expiryLabel(at(-30), now)).toBe('Expired yesterday');
    expect(expiryLabel(at(-24 * 4 - 1), now)).toBe('Expired 4 days ago');
    expect(expiresWithinADay(at(5), now)).toBe(true);
    expect(expiresWithinADay(at(30), now)).toBe(false);
    expect(expiresWithinADay(at(-1), now)).toBe(false);
  });

  it('draws every day of a window, a quiet one at zero', () => {
    const days = perDay(
      [{ day: '2026-11-29', calls: 3, ok: 3, refused: 0, error: 0, average_ms: 1 }],
      '2026-11-27T12:00:00Z',
      '2026-11-30T12:01:00Z',
    );
    expect(days.map((day) => [day.day, day.calls])).toEqual([
      ['2026-11-27', 0],
      ['2026-11-28', 0],
      ['2026-11-29', 3],
      ['2026-11-30', 0],
    ]);
  });
});
