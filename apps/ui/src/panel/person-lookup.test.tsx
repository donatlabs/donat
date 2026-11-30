import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { Providers } from '../components/providers';
import { standsFromEnv } from '../stands';
import { PersonCell } from './person';

/**
 * How `PersonCell` asks the engine for people, under the panel's real
 * providers: never for a role whose schema has no people table, and for a
 * role that has one, every person on a page in one request.
 */

const PEOPLE = [
  { id: 'u-ada', user_id: 'u-ada', user_email: 'ada@example.test', user_alias: 'Ada Lovelace' },
  { id: 'u-grace', user_id: 'u-grace', user_email: 'grace@example.test', user_alias: 'Grace Hopper' },
  { id: 'u-alan', user_id: 'u-alan', user_email: 'alan@example.test', user_alias: 'Alan Turing' },
];

function engine(roots: string[]): { queries: { query: string; variables: Record<string, unknown> }[] } {
  const queries: { query: string; variables: Record<string, unknown> }[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (input, init) => {
      const json = (body: unknown) =>
        new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
      const url = String(input);
      if (url.includes('/auth/session')) {
        return json({ authenticated: true, role: 'staff', roles: ['staff'], user: { id: 'u-sam', email: 'sam@example.test', name: null } });
      }
      if (url.includes('/auth/providers')) return json({ password: true, sso: [] });
      const body = JSON.parse(String(init?.body ?? '{}')) as { query?: string; variables?: Record<string, unknown> };
      queries.push({ query: body.query ?? '', variables: body.variables ?? {} });
      if ((body.query ?? '').includes('PanelReadableRoots')) {
        return json({ data: { __type: { fields: roots.map((name) => ({ name })) } } });
      }
      if (!roots.includes('donat_auth_user')) {
        return json({ errors: [{ message: "field 'donat_auth_user' not found in type: 'query_root'", extensions: { code: 'validation-failed', path: '$' } }] });
      }
      const ids = (body.variables?.ids ?? (body.variables?.id ? [body.variables.id] : [])) as unknown[];
      const rows = PEOPLE.filter((person) => ids.includes(person.id));
      return json({ data: (body.query ?? '').includes('_by_pk') ? { item: rows[0] ?? null } : { items: rows } });
    }),
  );
  return { queries };
}

function renderPage(subjects: string[]) {
  const stands = standsFromEnv(undefined, { graphqlUrl: '/v1/graphql', role: '' });
  render(
    <MemoryRouter>
      <Providers stands={stands}>
        <ul>
          {subjects.map((subject, index) => (
            <li key={index}>
              <PersonCell subject={subject} role="staff" testId="person" />
            </li>
          ))}
        </ul>
      </Providers>
    </MemoryRouter>,
  );
}

const peopleQueries = (queries: { query: string; variables: Record<string, unknown> }[]) =>
  queries.filter((entry) => /donat_auth_user(_by_pk)?\(/.test(entry.query));

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('looking people up', () => {
  it('makes no request of the people table for a role whose schema has none', async () => {
    const { queries } = engine(['pet', 'pet_by_pk']);
    renderPage(['u-ada', 'u-grace', 'u-alan']);

    await waitFor(() => expect(screen.getAllByTestId('person')).toHaveLength(3), { timeout: 5000 });
    await waitFor(() => expect(screen.getAllByTestId('person')[0]!.textContent).toContain('u-ada'));
    // Give a lookup, had one been started, the time to be sent.
    await new Promise((resolve) => setTimeout(resolve, 100));
    expect(peopleQueries(queries)).toEqual([]);
    expect(queries.filter((entry) => entry.query.includes('PanelReadableRoots'))).toHaveLength(1);
  });

  it('asks for every person on a page in one batched request, for a role that may read them', async () => {
    const { queries } = engine(['donat_auth_user', 'donat_auth_user_by_pk']);
    renderPage(['u-ada', 'u-grace', 'u-alan', 'u-ada']);

    await screen.findByText('Grace Hopper', undefined, { timeout: 5000 });
    await screen.findByText('Alan Turing');
    const asked = peopleQueries(queries);
    expect(asked).toHaveLength(1);
    expect([...(asked[0]!.variables.ids as string[])].sort()).toEqual(['u-ada', 'u-alan', 'u-grace']);
  });
});
