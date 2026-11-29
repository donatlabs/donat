import type { ReactElement } from 'react';
import { CheckIcon, MinusIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { RelationName } from './relation';
import { formatDateTime, isEmpty, type FieldMeta } from './resource-meta';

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
  if (field.kind === 'boolean') {
    return value ? (
      <Badge variant="secondary">
        <CheckIcon data-icon="inline-start" />
        Yes
      </Badge>
    ) : (
      <Badge variant="outline" className="text-muted-foreground">
        <MinusIcon data-icon="inline-start" />
        No
      </Badge>
    );
  }
  if (isEmpty(value)) return <span className="text-muted-foreground">—</span>;
  if (field.kind === 'dateTime') {
    return (
      <time dateTime={String(value)} className="tabular-nums">
        {formatDateTime(value)}
      </time>
    );
  }
  if (field.kind === 'number') return <span className="tabular-nums">{String(value)}</span>;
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
