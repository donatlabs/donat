import type { ReactElement } from 'react';
import { formatNumber } from './format';
import { YesNoBadge } from './presentation';
import { RelationName } from './relation';
import { isEmpty, type FieldMeta } from './resource-meta';
import { When } from './when';

/**
 * One field's value, read-only, the same way on every screen: a list cell, a
 * record's description list, a confirmation dialog.
 */
export function FieldValue({
  field,
  value,
  /** Off inside a list row, which is already a link to the record. */
  link = true,
}: {
  field: FieldMeta;
  value: unknown;
  link?: boolean;
}): ReactElement {
  if (field.kind === 'relation' && field.to) {
    return <RelationName to={field.to} id={value} link={link} />;
  }
  if (field.kind === 'boolean') return <YesNoBadge value={Boolean(value)} />;
  if (isEmpty(value)) return <span className="text-muted-foreground">—</span>;
  if (field.kind === 'dateTime') return <When value={value} />;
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
  return <span className="break-words">{String(value)}</span>;
}
