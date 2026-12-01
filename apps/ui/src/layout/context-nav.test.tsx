import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { BrowserRouter, useLocation } from 'react-router';
import { AppRoutes } from '../app';
import { Providers } from '../components/providers';
import { forgetAgentTools } from '../panel/agent';
import { standsFromEnv } from '../stands';

/**
 * A stand about one record at a time — a console's organizations — as
 * `VITE_DONAT_STANDS` declares it: the organization is chosen at the top of
 * the sidebar, and its overview and releases are the entries under it.
 */
const STANDS = standsFromEnv(
  JSON.stringify([
    {
      id: 'console',
      label: 'Console',
      role: 'member',
      people: false,
      resources: [
        {
          name: 'organizations',
          table: 'organization',
          label: { single: 'Organization', plural: 'Organizations' },
          idType: 'uuid',
          displayField: 'name',
          context: true,
          fields: [
            { name: 'name', label: 'Name' },
            { name: 'slug', label: 'Address', readonly: true },
          ],
          subtitle: 'slug',
        },
        {
          name: 'releases',
          table: 'release',
          label: { single: 'Release', plural: 'Releases' },
          idType: 'uuid',
          nav: false,
          icon: 'rocket',
          fields: [
            { name: 'number', label: 'Number', readonly: true },
            { name: 'organization_id', label: 'Organization', readonly: true, kind: 'relation', to: 'organizations' },
          ],
        },
      ],
    },
  ]),
  { graphqlUrl: '/v1/graphql', role: 'member' },
);

const ORGANIZATIONS = [
  { id: '00000000-0000-4000-8000-000000000001', name: 'My organization', slug: 'org-1' },
  { id: '00000000-0000-4000-8000-000000000002', name: 'Second', slug: 'second' },
];

function Where(): React.ReactElement {
  const { pathname, search } = useLocation();
  return <output data-testid="where">{pathname + search}</output>;
}

function json(data: unknown): Response {
  return new Response(JSON.stringify(data), { status: 200, headers: { 'content-type': 'application/json' } });
}

function mount(path: string, organizations = ORGANIZATIONS) {
  forgetAgentTools();
  window.history.pushState({}, '', path);
  const fetchStub = vi.fn<typeof fetch>(async (input, init) => {
    const url = String(input);
    if (url.includes('/auth/session')) {
      return json({ authenticated: true, role: 'member', roles: ['member'], user: { id: 'u-1', email: 'pat@example.test', name: 'Pat' } });
    }
    if (url.includes('/mcp')) return json({ jsonrpc: '2.0', id: 1, result: { tools: [] } });
    const body = JSON.parse((init?.body as string) ?? '{}') as { query?: string };
    const query = body.query ?? '';
    if (query.includes('PanelReadableRoots')) {
      return json({ data: { __type: { fields: ['organization', 'organization_by_pk', 'release', 'release_by_pk'].map((name) => ({ name })) } } });
    }
    if (query.includes('aggregate')) return json({ data: { meta: { aggregate: { count: organizations.length } } } });
    if (query.includes('organization_by_pk')) return json({ data: { item: organizations[0] ?? null } });
    if (query.includes('organization(')) return json({ data: { items: organizations } });
    if (query.includes('release(')) {
      return json({ data: { items: [{ id: 'r-1', number: 3, organization_id: organizations[0]?.id ?? null }] } });
    }
    return json({ data: { items: [] } });
  });
  vi.stubGlobal('fetch', fetchStub);
  render(
    <BrowserRouter>
      <Providers stands={STANDS}>
        <AppRoutes />
        <Where />
      </Providers>
    </BrowserRouter>,
  );
  return fetchStub;
}

describe('a stand about one record at a time', () => {
  beforeEach(() => window.localStorage.clear());
  afterEach(() => {
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    window.localStorage.clear();
  });

  it('waits for the organizations before choosing, rather than taking "not asked yet" for "none"', async () => {
    // Nothing else asks for the list first here (on a phone the sidebar is
    // not drawn until it is opened): the landing's own request is the only
    // one, and until it answers there is nowhere to go yet.
    let answer: (response: Response) => void = () => {};
    const pending = new Promise<Response>((resolve) => {
      answer = resolve;
    });
    const width = window.innerWidth;
    Object.defineProperty(window, 'innerWidth', { configurable: true, value: 390 });
    onTestFinished(() => {
      Object.defineProperty(window, 'innerWidth', { configurable: true, value: width });
    });
    const fetchStub = mount('/');
    const original = fetchStub.getMockImplementation()!;
    fetchStub.mockImplementation(async (input, init) => {
      const query = (JSON.parse((init?.body as string) ?? '{}') as { query?: string }).query ?? '';
      if (query.includes('organization(')) return pending;
      return original(input, init);
    });
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(screen.getByTestId('where').textContent).toBe('/');
    answer(json({ data: { items: ORGANIZATIONS } }));
    await waitFor(() => expect(screen.getByTestId('where').textContent).toBe(`/organizations/${ORGANIZATIONS[0].id}`), { timeout: 5000 });
  });

  it('opens on the first organization, named at the top, with its own entries under it', async () => {
    mount('/');
    await waitFor(() => expect(screen.getByTestId('where').textContent).toBe(`/organizations/${ORGANIZATIONS[0].id}`), { timeout: 5000 });
    const switcher = await screen.findByTestId('context-switcher');
    await waitFor(() => expect(switcher.textContent).toContain('My organization'));
    expect(switcher.textContent).toContain('org-1');
    const nav = await screen.findByTestId('context-nav');
    expect([...nav.querySelectorAll('a')].map((link) => link.textContent)).toEqual(['Overview', 'Releases']);
    expect(nav.querySelector('a[aria-current="page"]')?.textContent).toBe('Overview');
    // The list itself is not a sidebar entry: it is the switcher (the
    // breadcrumb still leads to it).
    const sidebar = document.querySelector('[data-sidebar="content"]')!;
    expect([...sidebar.querySelectorAll('a')].map((link) => link.textContent)).not.toContain('Organizations');
  });

  it('opens a section as a page of its own, showing only the chosen organization’s rows', async () => {
    mount(`/organizations/${ORGANIZATIONS[0].id}`);
    const nav = await screen.findByTestId('context-nav', undefined, { timeout: 5000 });
    // The organization's page is its overview and details: its sections are
    // the sidebar's, not a strip of tabs repeating it.
    await screen.findByTestId('record-tab-strip', undefined, { timeout: 5000 });
    expect(screen.queryByRole('tab', { name: 'Releases' })).toBeNull();
    const releases = [...nav.querySelectorAll('a')].find((link) => link.textContent === 'Releases')!;
    const href = new URL(releases.getAttribute('href')!, 'http://panel.test');
    expect(href.pathname).toBe('/releases');
    const state = href.searchParams.get('releases.filters')!;
    expect(JSON.parse(atob(state.replace(/-/g, '+').replace(/_/g, '/')))).toEqual({
      v: 1,
      filters: [{ field: 'organization_id', op: 'eq', value: ORGANIZATIONS[0].id }],
    });
    fireEvent.click(releases);
    await waitFor(() => expect(screen.getByTestId('where').textContent).toMatch(/^\/releases\?/));
    // Still about the same organization, and the sidebar says which section is open.
    await waitFor(() => expect(screen.getByTestId('context-switcher').textContent).toContain('My organization'));
    await waitFor(() => expect(nav.querySelector('a[aria-current="page"]')?.textContent).toBe('Releases'));
    // The organization is the page's scope, not a filter the person chose:
    // no chip to remove it, no column repeating its name on every row.
    await screen.findByRole('columnheader', { name: /number/i }, { timeout: 5000 });
    expect(screen.queryByRole('columnheader', { name: /organization/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /stop showing only those for this organization/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /^reset/i })).toBeNull();
  });

  it('makes a section’s new row inside the chosen organization, and closes back to that section', async () => {
    window.localStorage.setItem('donat.context.console', ORGANIZATIONS[1].id);
    mount('/releases/create');
    const dialog = await screen.findByTestId('pageCreate', undefined, { timeout: 5000 });
    fireEvent.click(within(dialog).getByRole('button', { name: /cancel/i }));
    await waitFor(() => expect(screen.getByTestId('where').textContent).toMatch(/^\/releases\?/));
    const href = new URL(screen.getByTestId('where').textContent!, 'http://panel.test');
    const state = href.searchParams.get('releases.filters')!;
    expect(JSON.parse(atob(state.replace(/-/g, '+').replace(/_/g, '/'))).filters).toEqual([
      { field: 'organization_id', op: 'eq', value: ORGANIZATIONS[1].id },
    ]);
  });

  it('draws a section’s create form only once the chosen organization is known', async () => {
    let answer: (response: Response) => void = () => {};
    const pending = new Promise<Response>((resolve) => {
      answer = resolve;
    });
    const fetchStub = mount('/releases/create');
    const original = fetchStub.getMockImplementation()!;
    fetchStub.mockImplementation(async (input, init) => {
      const query = (JSON.parse((init?.body as string) ?? '{}') as { query?: string }).query ?? '';
      if (query.includes('organization(')) return pending;
      return original(input, init);
    });
    await new Promise((resolve) => setTimeout(resolve, 300));
    // A form filled in now would make the row in no organization.
    expect(screen.queryByTestId('pageCreate')).toBeNull();
    answer(json({ data: { items: ORGANIZATIONS } }));
    await screen.findByTestId('pageCreate', undefined, { timeout: 5000 });
  });

  it('opens a section’s page from an address made when sections were tabs', async () => {
    mount(`/organizations/${ORGANIZATIONS[0].id}?tab=releases`);
    await waitFor(() => expect(screen.getByTestId('where').textContent).toMatch(/^\/releases\?/), { timeout: 5000 });
  });

  it('opens on the one last chosen in this browser', async () => {
    window.localStorage.setItem('donat.context.console', ORGANIZATIONS[1].id);
    mount('/');
    await waitFor(() => expect(screen.getByTestId('where').textContent).toBe(`/organizations/${ORGANIZATIONS[1].id}`), { timeout: 5000 });
  });

  it('opens on the list while there is no organization yet', async () => {
    mount('/', []);
    await waitFor(() => expect(screen.getByTestId('where').textContent).toBe('/organizations'), { timeout: 5000 });
    expect(screen.queryByTestId('context-nav')).toBeNull();
  });
});
