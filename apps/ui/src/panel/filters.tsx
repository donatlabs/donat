import { useCallback, useMemo, useState, type ReactElement, type ReactNode } from 'react';
import { Link, useSearchParams } from 'react-router';
import { ListFilterIcon, XIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button, buttonVariants } from '@/components/ui/button';
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from '@/components/ui/combobox';
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetFooter,
  SheetHeader,
  SheetTitle,
} from '@/components/ui/sheet';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';

/**
 * A list's filters, the one way: the table-header block (table-header-1) —
 * a "Filters" button, with how many are on, that opens a right-hand sheet
 * where they are drafted and applied together — and under the section's
 * header one removable chip per filter that is on ("Tool: query_cube ×"),
 * then "Clear all", as the table block (table-1) shows a relation filter.
 *
 * Every filter is a URL parameter named as the engine's argument is
 * (`?tool=`, `?subject=`), so a link from another screen opens the list
 * already narrowed, a reload keeps it, and Back undoes nothing it should not.
 */

/** One value a filter may take, as the sheet lists it. */
export interface FilterOption {
  value: string;
  label: string;
  /** How the sheet draws it, when its words are not enough (a person). */
  render?: ReactNode;
}

/** One filter a list takes. */
export interface FilterField {
  /** The URL parameter, and the argument the engine takes. */
  key: string;
  label: string;
  /** What may be picked; `undefined` while it is being read. */
  options?: FilterOption[];
  /** A short closed list picked from a Select, or a longer one searched as it is typed (a Combobox). */
  kind?: 'select' | 'search';
  /** How a chip says a value: a person drawn as a person, a day as a day. */
  display?: (value: string) => ReactNode;
  /** Said by a control beside the list already (an Outcome select): no chip of its own. */
  chip?: boolean;
}

/** What `Any` is, in a Select that has to hold a value. */
const ANY = '__any__';

export interface UrlFilters {
  /** The filters that are on, by key. */
  values: Record<string, string>;
  /** Set (a string) or remove (`null`) some filters, in one change of the URL. */
  set: (changes: Record<string, string | null>) => void;
  /** Remove every filter, and `also` (a window, say) with them. */
  clear: (also?: string[]) => void;
  /** How many are on. */
  count: number;
}

/**
 * The filters `keys` names, read from and written to the URL. Written in one
 * change, replacing the entry: a filter is a view of the list, not a step
 * Back should walk through.
 */
export function useUrlFilters(keys: readonly string[]): UrlFilters {
  const [search, setSearch] = useSearchParams();
  const joined = keys.join('\n');
  const values = useMemo(() => {
    const found: Record<string, string> = {};
    for (const key of joined.split('\n')) {
      const value = search.get(key);
      if (value) found[key] = value;
    }
    return found;
  }, [search, joined]);
  const set = useCallback(
    (changes: Record<string, string | null>) =>
      setSearch(
        (current) => {
          const next = new URLSearchParams(current);
          for (const [key, value] of Object.entries(changes)) {
            if (value === null || value === '') next.delete(key);
            else next.set(key, value);
          }
          return next;
        },
        { replace: true },
      ),
    [setSearch],
  );
  const clear = useCallback(
    (also: string[] = []) => set(Object.fromEntries([...joined.split('\n'), ...also].map((key) => [key, null]))),
    [set, joined],
  );
  return { values, set, clear, count: Object.keys(values).length };
}

/** The search a link to this screen with `changes` applied carries: `?…`. */
export function searchWith(current: URLSearchParams, changes: Record<string, string | null>): string {
  const next = new URLSearchParams(current);
  for (const [key, value] of Object.entries(changes)) {
    if (value === null || value === '') next.delete(key);
    else next.set(key, value);
  }
  const text = next.toString();
  return text ? `?${text}` : '';
}

/**
 * A deep link to another screen narrowed by `filters`: `/agent/calls?tool=…`.
 * Keys with no value are left out.
 */
export function filteredHref(path: string, filters: Record<string, string | null | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(filters)) {
    if (value !== null && value !== undefined && value !== '') search.set(key, value);
  }
  const text = search.toString();
  return text ? `${path}?${text}` : path;
}

/**
 * "Only this one": a small ghost link beside a value — a person, a tool, a
 * role — that narrows the list on this screen to it, keeping every other
 * filter. A link, so it opens in a new tab too; inside a clickable row it is
 * its own click, not the row's.
 */
export function FilterLink({
  param,
  value,
  label,
  changes = {},
  testId,
}: {
  param: string;
  value: string;
  /** What it does, for assistive technology and the tooltip: "Only this person’s calls". */
  label: string;
  /** Other parameters to change with it (an open item to close). */
  changes?: Record<string, string | null>;
  testId?: string;
}): ReactElement | null {
  const [search] = useSearchParams();
  if (search.get(param) === value) return null;
  return (
    <Link
      to={{ search: searchWith(search, { ...changes, [param]: value }) }}
      replace
      aria-label={label}
      title={label}
      className={cn(buttonVariants({ variant: 'ghost', size: 'icon-xs' }), 'shrink-0 text-muted-foreground hover:text-foreground')}
      data-testid={testId}
    >
      <ListFilterIcon />
    </Link>
  );
}

/**
 * The filters that are on, as removable chips, then "Clear all": nothing
 * when none is. A chip says its filter's label and value; its × removes it.
 */
export function FilterChips({
  fields,
  values,
  onRemove,
  onClear,
  extra,
  testId,
}: {
  fields: FilterField[];
  values: Record<string, string>;
  onRemove: (key: string) => void;
  onClear: () => void;
  /** Chips that are not fields of the sheet (a window a link named), drawn first. */
  extra?: { key: string; label: string; value: ReactNode; onRemove: () => void }[];
  testId?: string;
}): ReactElement | null {
  const chips = [
    ...(extra ?? []),
    ...fields
      .filter((field) => field.chip !== false && values[field.key])
      .map((field) => {
        const value = values[field.key]!;
        const option = field.options?.find((entry) => entry.value === value);
        return {
          key: field.key,
          label: field.label,
          value: field.display ? field.display(value) : (option?.label ?? value),
          onRemove: () => onRemove(field.key),
        };
      }),
  ];
  if (!chips.length) return null;
  return (
    <div className="flex flex-wrap items-center gap-2" role="group" aria-label="Filters on" data-testid={testId}>
      {chips.map((chip) => (
        <Button
          key={chip.key}
          variant="secondary"
          size="sm"
          className="h-auto min-h-7 max-w-full py-1"
          aria-label={`Remove the filter ${chip.label}`}
          onClick={chip.onRemove}
          data-testid="filter-chip"
        >
          <span className="text-muted-foreground">{chip.label}:</span>
          <span className="min-w-0 truncate font-normal">{chip.value}</span>
          <XIcon data-icon="inline-end" />
        </Button>
      ))}
      <Button variant="ghost" size="sm" onClick={onClear}>
        Clear all
      </Button>
    </div>
  );
}

/**
 * The "Filters" button and its sheet: table-header-1's Filters, opening a
 * right-hand sheet that drafts every field and applies them together — Reset
 * empties the draft, Apply writes it. The button says how many are on.
 * `onOpen` is told when the sheet opens, so options are read only when
 * someone is about to choose from them.
 */
export function FiltersSheet({
  title,
  description,
  fields,
  values,
  onApply,
  onOpenChange,
  testId,
}: {
  title: string;
  description?: string;
  fields: FilterField[];
  values: Record<string, string>;
  onApply: (next: Record<string, string | null>) => void;
  onOpenChange?: (open: boolean) => void;
  testId?: string;
}): ReactElement {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<Record<string, string>>({});
  const on = fields.filter((field) => values[field.key]).length;
  const change = (next: boolean) => {
    if (next) setDraft(Object.fromEntries(fields.flatMap((field) => (values[field.key] ? [[field.key, values[field.key]!]] : []))));
    setOpen(next);
    onOpenChange?.(next);
  };
  const apply = () => {
    onApply(Object.fromEntries(fields.map((field) => [field.key, draft[field.key] || null])));
    change(false);
  };
  return (
    <>
      <Button variant="outline" onClick={() => change(true)} data-testid={testId} aria-haspopup="dialog">
        <ListFilterIcon data-icon="inline-start" />
        Filters
        {on ? (
          <Badge variant="secondary" className="rounded-sm px-1 font-normal tabular-nums" aria-label={`${on} on`}>
            {on}
          </Badge>
        ) : null}
      </Button>
      <Sheet open={open} onOpenChange={change}>
        <SheetContent side="right" className="w-full gap-0 sm:max-w-sm" data-testid={testId ? `${testId}-sheet` : undefined}>
          <SheetHeader className="border-b">
            <SheetTitle>{title}</SheetTitle>
            {description ? <SheetDescription>{description}</SheetDescription> : null}
          </SheetHeader>
          <form
            className="flex min-h-0 flex-1 flex-col"
            onSubmit={(event) => {
              event.preventDefault();
              apply();
            }}
          >
            <FieldGroup className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4">
              {fields.map((field) => (
                <FilterInput
                  key={field.key}
                  field={field}
                  value={draft[field.key] ?? ''}
                  onChange={(value) => setDraft((current) => ({ ...current, [field.key]: value }))}
                />
              ))}
            </FieldGroup>
            <SheetFooter className="flex-row justify-end border-t">
              <Button type="button" variant="outline" onClick={() => setDraft({})}>
                Reset
              </Button>
              <Button type="submit">Apply</Button>
            </SheetFooter>
          </form>
        </SheetContent>
      </Sheet>
    </>
  );
}

function FilterInput({
  field,
  value,
  onChange,
}: {
  field: FilterField;
  value: string;
  onChange: (value: string) => void;
}): ReactElement {
  const id = `filter-${field.key}`;
  const options = field.options;
  return (
    <Field>
      <FieldLabel htmlFor={id}>{field.label}</FieldLabel>
      {options === undefined ? (
        <Skeleton className="h-8 w-full" aria-busy="true" />
      ) : field.kind === 'search' ? (
        <SearchInput id={id} field={field} options={options} value={value} onChange={onChange} />
      ) : (
        <Select
          value={value || ANY}
          onValueChange={(next) => onChange(next === ANY || !next ? '' : String(next))}
          items={[{ value: ANY, label: 'Any' }, ...options.map((option) => ({ value: option.value, label: option.label }))]}
        >
          <SelectTrigger id={id} className="w-full" aria-label={field.label} data-testid={`${id}-select`}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            <SelectItem value={ANY}>Any</SelectItem>
            {options.map((option) => (
              <SelectItem key={option.value} value={option.value}>
                {option.render ?? option.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      )}
    </Field>
  );
}

/** A longer list, searched as it is typed: the design system's Combobox. */
function SearchInput({
  id,
  field,
  options,
  value,
  onChange,
}: {
  id: string;
  field: FilterField;
  options: FilterOption[];
  value: string;
  onChange: (value: string) => void;
}): ReactElement {
  // A value a link set that the window's list does not hold is still the value.
  const current = value ? (options.find((option) => option.value === value) ?? { value, label: value }) : null;
  return (
    <Combobox<FilterOption>
      items={options}
      value={current}
      onValueChange={(next) => onChange(next ? next.value : '')}
      itemToStringLabel={(option) => option.label}
      isItemEqualToValue={(a, b) => a.value === b.value}
    >
      <ComboboxInput id={id} placeholder="Any" aria-label={field.label} showClear={Boolean(current)} data-testid={`${id}-search`} />
      <ComboboxContent>
        <ComboboxEmpty>Nothing in this window matches.</ComboboxEmpty>
        <ComboboxList>
          {(option: FilterOption) => (
            <ComboboxItem key={option.value} value={option}>
              {option.render ?? option.label}
            </ComboboxItem>
          )}
        </ComboboxList>
      </ComboboxContent>
    </Combobox>
  );
}
