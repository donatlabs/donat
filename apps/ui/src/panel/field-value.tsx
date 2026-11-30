import type { ReactElement } from 'react';
import { hrefFor } from '@refinest/core';
import { useApp } from '@refinest/react';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { expiresInLabel } from '../auth/key-status';
import { formatFullWhen, formatNumber, toDate } from './format';
import { IdValue, SecretValue, Unbroken } from './ids';
import { ExternalLink } from './link';
import { firstLine } from './long-text';
import { PersonCell } from './person';
import { StatusBadge, YesNoBadge, usePresentation } from './presentation';
import { RelationName } from './relation';
import { isEmpty, optionLabel, type FieldMeta } from './resource-meta';
import { When } from './when';

/**
 * One field's value, read-only, the same way on every screen: a list cell, a
 * record's description list, a confirmation dialog.
 *
 * Every kind goes through its primitive: a moment through `<When>`, a number
 * through `formatNumber`, yes/no through `YesNoBadge`, an identifier through
 * `IdValue` (cut with the whole in a tooltip), an address through
 * `Unbroken` (wrapped only at "@" and "."), a secret through `SecretValue`;
 * a value of a field with declared options is said in its words.
 */
export function FieldValue({
  field,
  value,
  /** Off inside a list row, which is already a link to the record. */
  link = true,
  /**
   * A relation to the people sessions name (`presentation.subjects`) is a
   * person: `PersonCell`'s avatar, name and address. Off where the value is
   * a record's name — a heading, a name cell — and is said as text.
   */
  person = true,
}: {
  field: FieldMeta;
  value: unknown;
  link?: boolean;
  person?: boolean;
}): ReactElement {
  const app = useApp();
  const target = usePresentation(field.to ?? '');
  if (field.kind === 'relation' && field.to) {
    if (person && target.subjects && !isEmpty(value)) {
      const href = link ? hrefFor(app.registry, field.to, { action: 'show', id: String(value) }) : undefined;
      return <PersonCell subject={String(value)} href={href} />;
    }
    return <RelationName to={field.to} id={value} link={link} />;
  }
  if (field.kind === 'boolean') return <YesNoBadge value={Boolean(value)} />;
  if (isEmpty(value)) return <span className="text-muted-foreground">—</span>;
  if (field.kind === 'dateTime') return field.expiry ? <ExpiryValue value={value} /> : <When value={value} />;
  if (field.kind === 'id') return <IdValue value={String(value)} label={field.label.toLowerCase()} />;
  // An address wraps at its "@" and dots, never inside a word.
  if (field.kind === 'email') return <Unbroken value={String(value)} />;
  if (field.kind === 'link') return <ExternalLink href={String(value)} />;
  if (field.kind === 'secret') return <SecretValue value={String(value)} label={field.label.toLowerCase()} />;
  // A long text in a cell or a row: its first line. The record's page draws it whole (`LongText`).
  if (field.kind === 'text') return <span className="break-words">{firstLine(String(value))}</span>;
  if (field.kind === 'number') {
    return <span className="tabular-nums">{typeof value === 'number' ? formatNumber(value) : String(value)}</span>;
  }
  // A JSON column (an event's details): its keys and values, not "[object Object]".
  if (typeof value === 'object') {
    const entries = Object.entries(value as Record<string, unknown>);
    if (!entries.length) return <span className="text-muted-foreground">—</span>;
    return (
      <span className="break-words">
        {entries.map(([key, item]) => `${key}: ${typeof item === 'object' ? JSON.stringify(item) : String(item)}`).join(' · ')}
      </span>
    );
  }
  return <span className="break-words">{field.options ? optionLabel(field, value) : String(value)}</span>;
}

const DAY = 86_400_000;

/**
 * When something stops working, in words: "Expires in 3 days", "Expires
 * today", "Expired yesterday", "Expired 4 days ago" — the access keys'
 * wording (`expiresInLabel`) for what is still to come.
 */
export function expiryLabel(at: Date, now: Date = new Date()): string {
  const left = at.getTime() - now.getTime();
  if (left > 0) return expiresInLabel(Math.floor(left / DAY));
  const ago = Math.floor(-left / DAY);
  if (ago === 0) return 'Expired today';
  if (ago === 1) return 'Expired yesterday';
  return `Expired ${ago} days ago`;
}

/** Whether a moment still to come is less than a day away: worth the waiting tone. */
export function expiresWithinADay(at: Date, now: Date = new Date()): boolean {
  const left = at.getTime() - now.getTime();
  return left > 0 && left < DAY;
}

/**
 * An expiry as table-1 says a state: in words, the exact moment in the
 * tooltip; less than a day to go, a waiting badge (a clock); gone, muted.
 */
export function ExpiryValue({ value }: { value: unknown }): ReactElement {
  const at = toDate(value);
  if (!at) return <When value={value} />;
  const now = new Date();
  const label = expiryLabel(at, now);
  const soon = expiresWithinADay(at, now);
  const past = at.getTime() <= now.getTime();
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <time
            dateTime={at.toISOString()}
            tabIndex={0}
            className="rounded-sm focus-visible:ring-2 focus-visible:ring-ring/50 focus-visible:outline-none"
            data-testid="expiry"
          />
        }
      >
        {soon ? (
          <StatusBadge label={label} tone="waiting" />
        ) : (
          <span className={past ? 'text-muted-foreground' : undefined}>{label}</span>
        )}
      </TooltipTrigger>
      <TooltipContent>{formatFullWhen(at)}</TooltipContent>
    </Tooltip>
  );
}
