import { describe, expect, it } from 'vitest';
import { PERSON_STATES, personFacts, personStatus } from './people';
import type { ListFilter } from './types';

const LATER = new Date(Date.now() + 86_400_000).toISOString();
const EARLIER = new Date(Date.now() - 86_400_000).toISOString();

describe('what the people list knows about a person', () => {
  it('reads the newest open invitation and the newest sign-in from the relationships', () => {
    expect(
      personFacts({
        invitations: [{ id: 'inv-1', purpose: 'invitation', expires_at: LATER }],
        events: [{ at: '2026-11-02T09:00:00Z' }],
      }),
    ).toEqual({
      last_sign_in: '2026-11-02T09:00:00Z',
      open_invitation: 'inv-1',
      open_invitation_expires: LATER,
      open_invitation_expired: false,
    });
  });

  it('prefers a link that still works over a newer one that ran out', () => {
    expect(
      personFacts({
        invitations: [
          { id: 'newer', expires_at: EARLIER },
          { id: 'older', expires_at: LATER },
        ],
      }),
    ).toMatchObject({ open_invitation: 'older', open_invitation_expired: false });
  });

  it('says nothing it was not given', () => {
    // A row read without the relationships (`derive` runs on every read path,
    // including a mutation's answer) is not known to be waiting on anything.
    expect(personFacts({})).toEqual({
      last_sign_in: null,
      open_invitation: null,
      open_invitation_expires: null,
      open_invitation_expired: false,
    });
  });
});

describe("a person's status", () => {
  const status = (row: Record<string, unknown>) => personStatus({ ...row, ...personFacts(row) }).label;

  it('is Invited while a first link is out and nobody has signed in', () => {
    expect(status({ invitations: [{ id: 'i', expires_at: LATER }] })).toBe('Invited');
  });

  it('says when that link ran out', () => {
    expect(status({ invitations: [{ id: 'i', expires_at: EARLIER }] })).toBe('Invitation expired');
  });

  it('is Active once they have signed in, even with a new link out', () => {
    expect(status({ invitations: [{ id: 'i', expires_at: LATER }], events: [{ at: EARLIER }] })).toBe('Active');
    expect(status({})).toBe('Active');
  });

  it('is Blocked above everything else', () => {
    expect(status({ blocked: true, invitations: [{ id: 'i', expires_at: LATER }] })).toBe('Blocked');
  });
});

/**
 * The Status facet asks the engine for each state through the relationships;
 * the badge works it out from the rows those relationships return. Run both
 * over the same people, the way the engine would read them, and they agree.
 */
describe("the status facet's conditions", () => {
  type Row = Record<string, unknown>;
  const NOW = new Date();

  /** A `ListFilter` read the way the engine reads its bool expression. */
  function holds(filter: ListFilter, row: Row): boolean {
    if ('and' in filter) return filter.and.every((child) => holds(child, row));
    if ('or' in filter) return filter.or.some((child) => holds(child, row));
    if ('not' in filter) return !holds(filter.not, row);
    const value = row[filter.field];
    switch (filter.op) {
      case 'some':
        return ((value as Row[] | undefined) ?? []).some((related) => holds(filter.value as ListFilter, related));
      case 'isNull':
        return value === null || value === undefined;
      case 'eq':
        return value === filter.value;
      case 'in':
        return (filter.value as unknown[]).includes(value);
      case 'gte':
        return new Date(String(value)).getTime() >= new Date(String(filter.value)).getTime();
      default:
        throw new Error(`no ${filter.op} here`);
    }
  }

  /** What the list's selection returns through the relationships: open operator links, sign-ins. */
  function asRead(row: Row): Row {
    const invitations = ((row.invitations as Row[] | undefined) ?? [])
      .filter((link) => link.accepted_at == null && link.purpose === 'invitation')
      .reverse();
    const events = ((row.events as Row[] | undefined) ?? [])
      .filter((event) => ['sign_in', 'sign_in_sso', 'invitation_accepted'].includes(String(event.kind)))
      .reverse();
    const read = { ...row, invitations, events };
    return { ...read, ...personFacts(read) };
  }

  let made = 0;
  const link = (expires: string, extra: Row = {}) => ({
    id: `inv-${(made += 1)}`,
    accepted_at: null,
    purpose: 'invitation',
    expires_at: expires,
    ...extra,
  });
  const PEOPLE: Record<string, Row> = {
    invited: { blocked: false, invitations: [link(LATER)] },
    'invited, an older link ran out': { blocked: false, invitations: [link(EARLIER), link(LATER)] },
    expired: { blocked: false, invitations: [link(EARLIER)] },
    'expired, a recovery link out': { blocked: false, invitations: [link(EARLIER), link(LATER, { purpose: 'recovery' })] },
    'active, signed in': { blocked: false, events: [{ kind: 'sign_in', at: EARLIER }] },
    'active, a fresh link out': { blocked: false, invitations: [link(LATER)], events: [{ kind: 'sign_in_sso', at: EARLIER }] },
    'active, only a refused sign-in': { blocked: false, events: [{ kind: 'sign_in_failed', at: EARLIER }] },
    'active, link used': { blocked: false, invitations: [link(EARLIER, { accepted_at: EARLIER })] },
    blocked: { blocked: true, invitations: [link(LATER)] },
  };

  for (const [name, row] of Object.entries(PEOPLE)) {
    it(`finds "${name}" under the state its badge says, and under no other`, () => {
      const badge = personStatus(asRead(row)).label;
      const found = PERSON_STATES.filter((option) => holds(option.where(NOW), row)).map((option) => option.label);
      expect(found).toEqual([badge]);
    });
  }
});
