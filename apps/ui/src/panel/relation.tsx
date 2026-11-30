import { useEffect, useMemo, useState, type ReactElement } from 'react';
import { Link } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp, useList, useRelatedRecord } from '@refinest/react';
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from '@/components/ui/combobox';
import { Skeleton } from '@/components/ui/skeleton';
import { usePresentation, recordTitles } from './presentation';
import { recordName } from './resource-meta';

/**
 * A related record, named rather than shown as an id.
 *
 * `link` is off inside a list row, which is itself a link: an `<a>` inside an
 * `<a>` is invalid HTML and the inner one steals the row's click.
 */
export function RelationName({
  to,
  id,
  link = false,
}: {
  to: string;
  id: unknown;
  link?: boolean;
}): ReactElement {
  const app = useApp();
  const def = app.registry.get(to);
  const key = id === undefined || id === null || id === '' ? null : (id as string | number);
  const presentation = usePresentation(to);
  const { record, isLoading, error } = useRelatedRecord(to, key);
  if (key === null) return <span className="text-muted-foreground">—</span>;
  if (!def) return <span className="text-muted-foreground">{String(key)}</span>;
  if (isLoading) return <Skeleton className="inline-block h-4 w-24 align-middle" aria-busy="true" />;
  // Named the way its own page titles it — the presentation's title first
  // (a person by their name), then its display field (`recordName`).
  const name =
    !error && record
      ? recordTitles(record as Record<string, unknown>, def, presentation).title || String(key)
      : String(key);
  if (!link || error || !record) return <span>{name}</span>;
  return (
    <Link
      to={hrefFor(app.registry, to, { action: 'show', id: String(key) })}
      className="font-medium underline underline-offset-4 hover:text-foreground/80"
    >
      {name}
    </Link>
  );
}

interface Option {
  id: string;
  label: string;
}

/**
 * Choosing a related record: a "Donat" Combobox that searches the target
 * resource on the server (by its list view's search field, else its display
 * field) as the person types, a page at a time.
 */
export function RelationPicker({
  id,
  to,
  value,
  onChange,
  disabled,
  invalid,
  describedBy,
  testId,
}: {
  id: string;
  to: string;
  value: unknown;
  onChange: (value: string | null) => void;
  disabled?: boolean;
  invalid?: boolean;
  describedBy?: string;
  testId?: string;
}): ReactElement {
  const app = useApp();
  const def = app.registry.get(to);
  const searchField = (def?.views?.list?.searchField as string | undefined) ?? def?.displayField ?? 'id';
  const [query, setQuery] = useState('');
  const [debounced, setDebounced] = useState('');
  useEffect(() => {
    const handle = setTimeout(() => setDebounced(query.trim()), 250);
    return () => clearTimeout(handle);
  }, [query]);

  const selectedKey = value === undefined || value === null || value === '' ? null : (value as string);
  const { record: selected } = useRelatedRecord(to, selectedKey);
  const list = useList(to, {
    ...(debounced ? { filter: { field: searchField, op: 'contains', value: debounced } } : {}),
    pagination: { kind: 'offset', page: 1, pageSize: 20 },
    enabled: def != null && !disabled,
  });

  const options = useMemo<Option[]>(() => {
    const rows = (list.data?.data ?? []) as Array<Record<string, unknown>>;
    return rows.map((row) => ({ id: String(row.id), label: recordName(row, def) }));
  }, [list.data, def]);

  const current: Option | null = selectedKey
    ? {
        id: selectedKey,
        label: selected ? recordName(selected as Record<string, unknown>, def) : selectedKey,
      }
    : null;

  return (
    <Combobox<Option>
      items={options}
      value={current}
      onValueChange={(next) => {
        onChange(next ? next.id : null);
        setQuery('');
      }}
      // Only what the person types is a search. Base UI also reports the
      // chosen record's label here (on selection, on close, when it syncs the
      // field on mount); searching for that would list nothing but itself.
      onInputValueChange={(text, details) => {
        if (details.reason === 'input-change') setQuery(text);
      }}
      onOpenChange={(open) => {
        if (!open) setQuery('');
      }}
      itemToStringLabel={(option) => option.label}
      isItemEqualToValue={(a, b) => a.id === b.id}
      filter={null}
      disabled={disabled}
    >
      <ComboboxInput
        id={id}
        placeholder="Search…"
        aria-invalid={invalid || undefined}
        aria-describedby={describedBy}
        data-testid={testId}
        showClear={Boolean(current) && !disabled}
      />
      <ComboboxContent>
        <ComboboxEmpty>{list.isLoading ? 'Searching…' : 'Nothing matches.'}</ComboboxEmpty>
        <ComboboxList>
          {(option: Option) => (
            <ComboboxItem key={option.id} value={option}>
              {option.label}
            </ComboboxItem>
          )}
        </ComboboxList>
      </ComboboxContent>
    </Combobox>
  );
}
