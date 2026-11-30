import { describe, expect, it } from 'vitest';
import { formatFullWhen, formatNumber, formatRelative, formatWhen, toDate } from './format';

/**
 * One policy for moments and numbers: the reader's locale and zone, the year
 * only when it is not this year's, the whole timestamp with its zone for the
 * tooltip.
 */

const NOW = new Date('2026-11-30T12:00:00Z');
const local = (options: Intl.DateTimeFormatOptions, at: string) => new Intl.DateTimeFormat(undefined, options).format(new Date(at));

describe('formatWhen', () => {
  it('leaves the year out for a moment this year, in the reader’s locale', () => {
    const at = '2026-03-04T09:05:00Z';
    expect(formatWhen(at, 'datetime', NOW)).toBe(
      local({ month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' }, at),
    );
    expect(formatWhen(at, 'datetime', NOW)).not.toContain('2026');
    expect(formatWhen(at, 'date', NOW)).toBe(local({ month: 'short', day: 'numeric' }, at));
  });

  it('prints the year for a moment in another year', () => {
    expect(formatWhen('2025-06-01T10:00:00Z', 'datetime', NOW)).toContain('2025');
    expect(formatWhen('2025-06-01T10:00:00Z', 'date', NOW)).toContain('2025');
  });

  it('prints the time alone under a heading that gives the day', () => {
    const at = '2026-11-30T08:15:00Z';
    expect(formatWhen(at, 'time', NOW)).toBe(local({ timeStyle: 'short' }, at));
  });

  it('prints a distance for the relative style', () => {
    expect(formatWhen('2026-11-30T09:00:00Z', 'relative', NOW)).toBe(
      new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' }).format(-3, 'hour'),
    );
    expect(formatRelative(new Date('2026-12-02T12:00:00Z'), NOW)).toBe(
      new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' }).format(2, 'day'),
    );
  });

  it('prints nothing as empty and text that is not a moment as itself', () => {
    expect(formatWhen(null)).toBe('');
    expect(formatWhen(undefined)).toBe('');
    expect(formatWhen('not a date')).toBe('not a date');
  });

  it('accepts a Date and epoch milliseconds', () => {
    expect(toDate(NOW)?.toISOString()).toBe(NOW.toISOString());
    expect(toDate(NOW.getTime())?.toISOString()).toBe(NOW.toISOString());
    expect(toDate('')).toBeUndefined();
  });
});

describe('formatFullWhen', () => {
  it('is the whole timestamp with its time zone', () => {
    const at = '2026-11-30T08:15:00Z';
    expect(formatFullWhen(at)).toBe(local({ dateStyle: 'full', timeStyle: 'long' }, at));
    expect(formatFullWhen(at)).toContain('2026');
  });
});

describe('formatNumber', () => {
  it('groups the reader’s way and says a missing number as a dash', () => {
    expect(formatNumber(12480)).toBe(new Intl.NumberFormat().format(12480));
    expect(formatNumber(null)).toBe('–');
    expect(formatNumber(Number.NaN)).toBe('–');
    expect(formatNumber(0.256, { style: 'percent' })).toBe(new Intl.NumberFormat(undefined, { style: 'percent' }).format(0.256));
  });
});
