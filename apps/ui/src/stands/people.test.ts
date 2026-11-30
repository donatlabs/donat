import { describe, expect, it } from 'vitest';
import { personFacts, personStatus } from './people';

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

  it('says nothing it was not given', () => {
    // A role that cannot read the far tables is not answered them; the row
    // then carries neither field, and the person is simply not known to wait.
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
