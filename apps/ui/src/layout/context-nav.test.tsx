import { fireEvent, render, screen, waitFor } from '@testing-library/react';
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

  it('opens a tab of the record from the sidebar, in the address', async () => {
    mount(`/organizations/${ORGANIZATIONS[0].id}`);
    const nav = await screen.findByTestId('context-nav', undefined, { timeout: 5000 });
    const releases = [...nav.querySelectorAll('a')].find((link) => link.textContent === 'Releases')!;
    expect(releases.getAttribute('href')).toBe(`/organizations/${ORGANIZATIONS[0].id}?tab=releases`);
    fireEvent.click(releases);
    await waitFor(() => expect(screen.getByTestId('where').textContent).toBe(`/organizations/${ORGANIZATIONS[0].id}?tab=releases`));
    await waitFor(() => expect(nav.querySelector('a[aria-current="page"]')?.textContent).toBe('Releases'));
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
