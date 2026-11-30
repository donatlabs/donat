import { describe, expect, it, vi } from 'vitest';
import { render, screen } from '@testing-library/react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { StandProvider } from '../stands/stand-context';
import type { Stand, StandResource } from '../stands/types';
import { PersonCell } from './person';

/**
 * A subject is a person where the stand says whose records subjects are, and
 * a role with the whole id otherwise — never eight characters of it.
 */

const related = vi.hoisted(() => ({
  answer: { record: undefined as Record<string, unknown> | undefined, isLoading: false, error: null as unknown },
}));
vi.mock('@refinest/react', () => ({ useRelatedRecord: () => related.answer }));

const PEOPLE: StandResource = {
  name: 'users',
  definition: { displayField: 'user_email' },
  mapping: { table: 'donat_auth_user' } as StandResource['mapping'],
  presentation: { title: 'user_alias', subtitle: 'user_email', avatar: true, subjects: true },
};

function stand(resources: StandResource[]): Stand {
  return { id: 'test', label: 'test', graphqlUrl: '/v1/graphql', role: '', resources };
}

function renderCell(resources: StandResource[], subject: string | null, role = 'support') {
  return render(
    <StandProvider stands={[stand(resources)]}>
      <TooltipProvider>
        <PersonCell subject={subject} role={role} testId="person" />
      </TooltipProvider>
    </StandProvider>,
  );
}

const SUBJECT = '0f9c2b1e-7a7d-4d0e-9b8e-5a1c3d2e4f60';

describe('PersonCell', () => {
  it('without a people resource, is the role and the whole subject', () => {
    renderCell([], SUBJECT);
    const cell = screen.getByTestId('person');
    expect(cell.textContent).toContain('support');
    expect(cell.textContent).toContain(SUBJECT);
  });

  it('says so when nobody was signed in', () => {
    renderCell([PEOPLE], null);
    expect(screen.getByTestId('person').textContent).toBe('support · nobody signed in');
  });

  it('with a people resource the role may read, is the name and the address', () => {
    related.answer = {
      record: { user_id: SUBJECT, user_alias: 'Alice Moreau', user_email: 'alice@example.com' },
      isLoading: false,
      error: null,
    };
    renderCell([PEOPLE], SUBJECT);
    const cell = screen.getByTestId('person');
    expect(cell.textContent).toContain('Alice Moreau');
    expect(cell.textContent).toContain('alice@example.com');
    expect(cell.textContent).not.toContain(SUBJECT);
  });

  it('falls back to the role and id when the record cannot be read', () => {
    related.answer = { record: undefined, isLoading: false, error: new Error('refused') };
    renderCell([PEOPLE], SUBJECT);
    expect(screen.getByTestId('person').textContent).toContain(SUBJECT);
  });
});
