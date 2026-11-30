import type { ReactElement } from 'react';
import { hrefFor } from '@refinest/core';
import { useApp } from '@refinest/react';
import { formatNumber } from './format';
import { IdValue, SecretValue, Unbroken } from './ids';
import { PersonCell } from './person';
import { YesNoBadge, usePresentation } from './presentation';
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
  if (field.kind === 'dateTime') return <When value={value} />;
  if (field.kind === 'id') return <IdValue value={String(value)} label={field.label.toLowerCase()} />;
  // An address wraps at its "@" and dots, never inside a word.
  if (field.kind === 'email') return <Unbroken value={String(value)} />;
  if (field.kind === 'secret') return <SecretValue value={String(value)} label={field.label.toLowerCase()} />;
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
