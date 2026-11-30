import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { TooltipProvider } from '@/components/ui/tooltip';
import { AuthProvider } from '../auth/auth-context';
import type { AuthTransport } from '../auth/session';
import { StandProvider } from '../stands/stand-context';
import type { Stand, StandResource } from '../stands/types';
import { PersonCell } from './person';
import { READABLE_ROOTS } from './readable';

/**
 * A subject is a person where the stand says whose records subjects are, and
 * the role may read them; a role with the whole id otherwise — never eight
 * characters of it.
 */

const related = vi.hoisted(() => ({
  answer: { record: undefined as Record<string, unknown> | undefined, isLoading: false, error: null as unknown },
  asked: [] as unknown[],
}));
vi.mock('@refinest/react', () => ({
  // The people resource as the app registers it: named by its address.
  useApp: () => ({ registry: { get: () => ({ name: 'users', displayField: 'user_email' }) } }),
  useRelatedRecord: (_resource: string, id: unknown) => {
    related.asked.push(id);
    return related.answer;
  },
}));

const PEOPLE: StandResource = {
  name: 'users',
  // What `defineResource` hands a stand: a handle, not the definition — its
  // display field is the registry's to answer (`useApp` above).
  definition: { kind: 'resource', ref: 'users' },
  mapping: { table: 'donat_auth_user' } as StandResource['mapping'],
  presentation: { title: 'user_alias', subtitle: 'user_email', avatar: true, subjects: true },
};

function stand(resources: StandResource[]): Stand {
  return { id: 'test', label: 'test', graphqlUrl: '/v1/graphql', role: '', resources };
}

const TRANSPORT: AuthTransport = {
  authorize: () => ({ headers: {}, credentials: 'include' }),
  session: async () => ({ authenticated: true, role: 'support', roles: ['support'], tenant: null }),
  recover: async () => false,
  signOut: () => {},
};

/** The engine's per-role schema: the query roots `roots` names. */
function schemaWith(roots: string[]): { bodies: string[] } {
  const bodies: string[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (_input, init) => {
      const body = String(init?.body ?? '');
      bodies.push(body);
      const data = body.includes('PanelReadableRoots') ? { __type: { fields: roots.map((name) => ({ name })) } } : {};
      return new Response(JSON.stringify({ data }), { status: 200, headers: { 'content-type': 'application/json' } });
    }),
  );
  return { bodies };
}

function renderCell(resources: StandResource[], subject: string | null, role = 'support') {
  return render(
    <AuthProvider transport={TRANSPORT}>
      <QueryClientProvider client={new QueryClient()}>
        <StandProvider stands={[stand(resources)]}>
          <TooltipProvider>
            <PersonCell subject={subject} role={role} testId="person" />
          </TooltipProvider>
        </StandProvider>
      </QueryClientProvider>
    </AuthProvider>,
  );
}

const SUBJECT = '0f9c2b1e-7a7d-4d0e-9b8e-5a1c3d2e4f60';

afterEach(() => {
  vi.unstubAllGlobals();
  related.asked = [];
});

describe('PersonCell', () => {
  it('without a people resource, is the role and the whole subject, and asks nothing', () => {
    const { bodies } = schemaWith([]);
    renderCell([], SUBJECT);
    const cell = screen.getByTestId('person');
    expect(cell.textContent).toContain('support');
    expect(cell.textContent).toContain(SUBJECT);
    expect(bodies).toEqual([]);
  });

  it('says so when nobody was signed in', () => {
    schemaWith(['donat_auth_user']);
    renderCell([PEOPLE], null);
    expect(screen.getByTestId('person').textContent).toBe('support · nobody signed in');
  });

  it('with a people resource the role may read, is the name and the address', async () => {
    schemaWith(['donat_auth_user', 'donat_auth_user_by_pk']);
    related.answer = {
      record: { user_id: SUBJECT, user_alias: 'Alice Moreau', user_email: 'alice@example.com' },
      isLoading: false,
      error: null,
    };
    renderCell([PEOPLE], SUBJECT);
    await screen.findByText('Alice Moreau');
    const cell = screen.getByTestId('person');
    expect(cell.textContent).toContain('alice@example.com');
    expect(cell.textContent).not.toContain(SUBJECT);
  });

  /** Regression: somebody invited without a name was drawn as a bare id. */
  it('names somebody with no name by their address, not their id', async () => {
    schemaWith(['donat_auth_user', 'donat_auth_user_by_pk']);
    related.answer = {
      record: { user_id: SUBJECT, user_alias: null, user_email: 'linus@example.com' },
      isLoading: false,
      error: null,
    };
    renderCell([PEOPLE], SUBJECT);
    await screen.findByText('linus@example.com');
    expect(screen.getByTestId('person').textContent).not.toContain(SUBJECT);
  });

  it('falls back to the role and id when the record cannot be read', async () => {
    schemaWith(['donat_auth_user']);
    related.answer = { record: undefined, isLoading: false, error: new Error('refused') };
    renderCell([PEOPLE], SUBJECT);
    expect((await screen.findByTestId('person')).textContent).toContain(SUBJECT);
  });

  /**
   * Regression: a manager, who may not read the users table, had every cell
   * look its person up; each lookup was refused and journalled, so the Calls
   * screen listed the panel's own refused queries between the real calls.
   */
  it('looks nobody up for a role whose schema has no people table: role and id, from the schema read alone', async () => {
    const { bodies } = schemaWith(['pet', 'pet_by_pk']);
    related.answer = { record: { user_alias: 'Should not be asked' }, isLoading: false, error: null };
    renderCell([PEOPLE], SUBJECT, 'manager');

    await vi.waitFor(() => expect(screen.getByTestId('person').textContent).toContain(SUBJECT));
    expect(screen.getByTestId('person').textContent).toContain('manager');
    expect(related.asked).toEqual([]);
    // The one request is the schema's, by name; no query of the people table.
    expect(bodies).toHaveLength(1);
    expect(JSON.parse(bodies[0]!).query).toBe(READABLE_ROOTS);
  });

  it('looks nobody up when the engine answers no schema at all', async () => {
    vi.stubGlobal('fetch', vi.fn<typeof fetch>(async () => new Response(null, { status: 500 })));
    renderCell([PEOPLE], SUBJECT);
    await vi.waitFor(() => expect(screen.getByTestId('person').textContent).toContain(SUBJECT));
    expect(related.asked).toEqual([]);
  });
});
