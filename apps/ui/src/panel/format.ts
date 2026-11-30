/**
 * How the panel prints a moment and a number: one policy, in one place.
 *
 * - The locale is the browser's, never a fixed one: a person reads dates and
 *   numbers the way their own system writes them.
 * - A moment is in the reader's time zone. Its year is printed only when it
 *   is not this year's; the whole timestamp, with the zone, is what the
 *   tooltip says (`<When>` in `when.tsx`).
 * - An ISO string is never cut down to its first ten characters for a date:
 *   that is the UTC date, which is not the reader's day for half the world.
 */

export type WhenStyle = 'datetime' | 'date' | 'time' | 'relative';

/** A moment as a `Date`, or `undefined` for nothing or something that does not parse. */
export function toDate(value: unknown): Date | undefined {
  if (value === null || value === undefined || value === '') return undefined;
  const at = value instanceof Date ? value : new Date(typeof value === 'number' ? value : String(value));
  return Number.isNaN(at.getTime()) ? undefined : at;
}

function sameYear(at: Date, now: Date): boolean {
  return at.getFullYear() === now.getFullYear();
}

const RELATIVE_STEPS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['second', 60],
  ['minute', 60],
  ['hour', 24],
  ['day', 7],
  ['week', 4.348],
  ['month', 12],
  ['year', Number.POSITIVE_INFINITY],
];

/** "3 hours ago", "in 2 days": the distance from `now`, in the largest unit that fits. */
export function formatRelative(at: Date, now: Date = new Date()): string {
  let amount = (at.getTime() - now.getTime()) / 1000;
  const format = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' });
  for (const [unit, size] of RELATIVE_STEPS) {
    if (Math.abs(amount) < size) return format.format(Math.round(amount), unit);
    amount /= size;
  }
  return format.format(Math.round(amount), 'year');
}

/**
 * A moment as a person reads it, in one of four styles:
 *
 * - `datetime` — "Nov 30, 14:05", with the year when it is not this year's;
 * - `date` — "Nov 30", likewise;
 * - `time` — "14:05" (under a heading that already gives the day);
 * - `relative` — "3 hours ago" / "in 2 days".
 *
 * Nothing prints as `''`; text that is not a moment prints as itself.
 */
export function formatWhen(value: unknown, style: WhenStyle = 'datetime', now: Date = new Date()): string {
  const at = toDate(value);
  if (!at) return value === null || value === undefined ? '' : String(value);
  if (style === 'relative') return formatRelative(at, now);
  if (style === 'time') return new Intl.DateTimeFormat(undefined, { timeStyle: 'short' }).format(at);
  const day: Intl.DateTimeFormatOptions = sameYear(at, now)
    ? { month: 'short', day: 'numeric' }
    : { year: 'numeric', month: 'short', day: 'numeric' };
  if (style === 'date') return new Intl.DateTimeFormat(undefined, day).format(at);
  return new Intl.DateTimeFormat(undefined, { ...day, hour: 'numeric', minute: '2-digit' }).format(at);
}

/** The whole moment with its time zone: what a `<When>`'s tooltip says. */
export function formatFullWhen(value: unknown): string {
  const at = toDate(value);
  if (!at) return value === null || value === undefined ? '' : String(value);
  return new Intl.DateTimeFormat(undefined, { dateStyle: 'full', timeStyle: 'long' }).format(at);
}

/** A count or an amount, grouped the reader's way: "12,480". */
export function formatNumber(value: number | null | undefined, options?: Intl.NumberFormatOptions): string {
  if (value === null || value === undefined || Number.isNaN(value)) return '–';
  return new Intl.NumberFormat(undefined, options).format(value);
}

/**
 * How many rows came back from a read capped at `limit`: at the cap there may
 * be more, said "100+" — never a capped length passed off as the total.
 */
export function formatCount(count: number | null | undefined, limit?: number): string {
  const text = formatNumber(count);
  return limit !== undefined && count !== null && count !== undefined && count >= limit ? `${text}+` : text;
}
