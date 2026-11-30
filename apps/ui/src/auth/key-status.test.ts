import { describe, expect, it } from 'vitest';
import type { AccessKey } from './account-api';
import { EXPIRING_SOON_DAYS, expiresInLabel, keyCounts, keyEnded, keyStatus } from './key-status';

const NOW = Date.parse('2026-11-30T12:00:00Z');
const DAY = 86_400_000;
const iso = (offset: number) => new Date(NOW + offset).toISOString();

const key = (over: Partial<AccessKey> = {}): AccessKey => ({
  id: 'k',
  name: 'k',
  createdAt: iso(-DAY),
  expiresAt: iso(90 * DAY),
  lastUsedAt: null,
  revokeAt: null,
  ...over,
});

describe('keyStatus', () => {
  it('calls a key with time to go active', () => {
    expect(keyStatus(key(), NOW)).toEqual({ kind: 'active' });
  });

  it(`counts the days of a key expiring within ${EXPIRING_SOON_DAYS}`, () => {
    expect(keyStatus(key({ expiresAt: iso(5 * DAY + 60_000) }), NOW)).toEqual({ kind: 'expiring', days: 5 });
    expect(keyStatus(key({ expiresAt: iso(EXPIRING_SOON_DAYS * DAY + 60_000) }), NOW)).toEqual({ kind: 'active' });
  });

  it('says when a replaced key stops', () => {
    expect(keyStatus(key({ revokeAt: iso(DAY) }), NOW)).toEqual({ kind: 'ending', at: iso(DAY) });
  });

  it('tells revoked from expired, and both from a key still working', () => {
    expect(keyStatus(key({ revokeAt: iso(-DAY) }), NOW)).toEqual({ kind: 'revoked' });
    expect(keyStatus(key({ expiresAt: iso(-DAY) }), NOW)).toEqual({ kind: 'expired' });
    // A revocation a moment ago is not still live because two clocks differ.
    expect(keyStatus(key({ revokeAt: iso(2_000) }), NOW)).toEqual({ kind: 'revoked' });
    expect(keyEnded({ kind: 'revoked' })).toBe(true);
    expect(keyEnded({ kind: 'expired' })).toBe(true);
    expect(keyEnded({ kind: 'ending', at: iso(DAY) })).toBe(false);
  });
});

describe('expiresInLabel', () => {
  it('says it as settings-8 does', () => {
    expect(expiresInLabel(0)).toBe('Expires today');
    expect(expiresInLabel(1)).toBe('Expires tomorrow');
    expect(expiresInLabel(9)).toBe('Expires in 9 days');
  });
});

describe('keyCounts', () => {
  it('counts the live keys and the ones that ended', () => {
    expect(
      keyCounts([key(), key({ revokeAt: iso(DAY) }), key({ revokeAt: iso(-DAY) }), key({ expiresAt: iso(-DAY) })], NOW),
    ).toEqual({ active: 2, ended: 2 });
  });
});
