import type { AccessKey } from './account-api';

/**
 * What an access key is now, as settings-8 says it about an API key: working,
 * working but soon to expire, working until a rotation's grace runs out,
 * revoked, or expired. The engine lists keys that ended in the last thirty
 * days as well as live ones, so a list has every kind in it.
 */
export type KeyStatus =
  | { kind: 'active' }
  /** Working, and expiring within {@link EXPIRING_SOON_DAYS}. */
  | { kind: 'expiring'; days: number }
  /** Replaced: it stops working at `at`, when the rotation's grace runs out. */
  | { kind: 'ending'; at: string }
  | { kind: 'revoked' }
  | { kind: 'expired' };

/** Under this many days to go, a key's expiry is worth a badge (settings-8). */
export const EXPIRING_SOON_DAYS = 14;

const DAY = 86_400_000;

/**
 * A few seconds of slack: the browser's clock is not the database's, and a
 * key revoked a moment ago must not still look live here.
 */
const SLACK = 5_000;

const at = (value: string | null): number => (value ? new Date(value).getTime() : Number.NaN);

export function keyStatus(key: AccessKey, now: number = Date.now()): KeyStatus {
  const then = now + SLACK;
  if (at(key.revokeAt) <= then) return { kind: 'revoked' };
  if (at(key.expiresAt) <= then) return { kind: 'expired' };
  if (key.revokeAt !== null) return { kind: 'ending', at: key.revokeAt };
  const left = at(key.expiresAt) - now;
  if (left < EXPIRING_SOON_DAYS * DAY) return { kind: 'expiring', days: Math.floor(left / DAY) };
  return { kind: 'active' };
}

/** Whether nothing can be done with the key any more. */
export function keyEnded(status: KeyStatus): boolean {
  return status.kind === 'revoked' || status.kind === 'expired';
}

/** settings-8's wording for a key that is about to expire. */
export function expiresInLabel(days: number): string {
  if (days <= 0) return 'Expires today';
  if (days === 1) return 'Expires tomorrow';
  return `Expires in ${days} days`;
}

/** "2 active, 1 ended in the last 30 days" — the card's description. */
export function keyCounts(keys: readonly AccessKey[], now: number = Date.now()): { active: number; ended: number } {
  const ended = keys.filter((key) => keyEnded(keyStatus(key, now))).length;
  return { active: keys.length - ended, ended };
}
