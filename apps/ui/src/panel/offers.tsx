import type { ReactElement } from 'react';
import { Link } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp, useList, useVisibilityCtx } from '@refinest/react';
import { CheckIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Card, CardContent } from '@/components/ui/card';
import { Skeleton } from '@/components/ui/skeleton';
import { cn } from '@/lib/utils';
import type { Presentation } from '../stands/types';
import { ActionButton, itemActions } from './actions';
import { formatNumber } from './format';
import { fieldsOf, type FieldMeta } from './resource-meta';

/**
 * A list as cards to choose between — the pricing block (pricing-section-1):
 * each record a card with its name, the line under it, its price large, what
 * it includes as a checked list, and its action as the card's button. The
 * person's own choice is marked instead of offered again.
 *
 * Drawn from the stand's `presentation.offer`; the records, their order and
 * whether an action is offered come from the engine and the role's
 * permissions exactly as they do for the table.
 */
type OffersProps = {
  resource: string;
  rows: Array<Record<string, unknown>>;
  loading: boolean;
  presentation: Presentation;
};

export function OffersBody(props: OffersProps): ReactElement {
  const app = useApp();
  const current = props.presentation.offer?.current;
  // The choice is read only where the stand offers the resource it is read from.
  if (current && app.registry.get(current.resource)) return <WithCurrentChoice {...props} from={current} />;
  return <OfferCards {...props} current={undefined} />;
}

function WithCurrentChoice({ from, ...props }: OffersProps & { from: { resource: string; field: string; otherwise?: string } }): ReactElement {
  const list = useList(from.resource, { pagination: { kind: 'offset', page: 1, pageSize: 1 } } as never);
  const row = (list.data?.data?.[0] ?? undefined) as Record<string, unknown> | undefined;
  return <OfferCards {...props} current={list.isLoading ? undefined : chosen(row, from)} />;
}

/**
 * The person's choice: their row's field, or the stand's `otherwise` when
 * they have no row yet (an account opened by nothing but signing in).
 */
export function chosen(
  row: Record<string, unknown> | undefined,
  from: { field: string; otherwise?: string },
): string | undefined {
  const value = row?.[from.field];
  if (value !== null && value !== undefined && value !== '') return String(value);
  return row === undefined ? from.otherwise : undefined;
}

function OfferCards({
  resource,
  rows,
  loading,
  presentation,
  current,
}: OffersProps & { current: string | undefined }): ReactElement {
  const app = useApp();
  const ctx = useVisibilityCtx();
  const def = app.registry.get(resource);
  const offer = presentation.offer!;
  const fields = fieldsOf(def);
  const idField = (def?.data as { idField?: string } | undefined)?.idField ?? 'id';
  if (loading) {
    return (
      <div className="grid w-full grid-cols-1 gap-4 lg:grid-cols-3" data-testid="offers-loading">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} className="h-80 rounded-xl" />
        ))}
      </div>
    );
  }
  return (
    <div className="grid w-full grid-cols-1 gap-4 lg:grid-cols-3" data-testid="offers">
      {rows.map((record) => {
        const id = String(record[idField] ?? record.id ?? '');
        const mine = current !== undefined && current === id;
        const actions = mine ? [] : itemActions(def, record, 'show', ctx);
        const title = String(record[presentation.title ?? idField] ?? id);
        const subtitle = presentation.subtitle ? record[presentation.subtitle] : undefined;
        const included = offer.features
          .map((name) => featureLine(fields.find((field) => field.name === name), record[name]))
          .filter((line): line is string => line !== null);
        return (
          <Card
            key={id}
            className={cn('rounded-xl p-6 shadow-xs lg:p-8', mine ? 'border-2 border-primary' : '')}
            data-testid={`offer-${id}`}
          >
            <CardContent className="flex flex-col gap-8 p-0">
              <div className="flex flex-col gap-6">
                <div className="relative flex flex-col gap-3">
                  {mine && offer.current ? (
                    <Badge className="absolute top-0 right-0 w-fit" data-testid="offer-current">
                      {offer.current.label}
                    </Badge>
                  ) : null}
                  {/* The block colours the chosen plan's name; lime on white is
                      not legible, so the border and the badge say it alone. */}
                  <h3 className="font-medium">
                    <Link to={hrefFor(app.registry, resource, { action: 'show', id })} className="hover:underline">
                      {title}
                    </Link>
                  </h3>
                  {subtitle ? <p className="text-muted-foreground">{String(subtitle)}</p> : null}
                </div>
                <Price value={record[offer.price]} />
                {actions.length ? (
                  <div className="flex flex-col gap-2">
                    {actions.map((action) => (
                      <ActionButton key={action.name} resource={resource} action={action} record={record} className="w-full" variant="default" />
                    ))}
                  </div>
                ) : !mine && offer.otherwise ? (
                  <p className="text-sm text-muted-foreground" data-testid="offer-otherwise">
                    {offer.otherwise}
                  </p>
                ) : null}
              </div>
              {included.length ? (
                <div className="flex flex-col gap-4">
                  <p className="text-sm font-medium">What&apos;s included:</p>
                  <ul className="flex flex-col gap-3">
                    {included.map((line) => (
                      <li key={line} className="flex items-center gap-3 text-sm">
                        <CheckIcon className="size-4 shrink-0 text-primary" aria-hidden />
                        {line}
                      </li>
                    ))}
                  </ul>
                </div>
              ) : null}
            </CardContent>
          </Card>
        );
      })}
    </div>
  );
}

/** "$49 / month" as the block draws it: the amount large, the period after it. */
function Price({ value }: { value: unknown }): ReactElement {
  const text = value === null || value === undefined || value === '' ? 'Free' : String(value);
  const [amount, period] = splitPrice(text);
  return (
    <div className="flex items-end gap-1" data-testid="offer-price">
      <span className="text-5xl font-medium tracking-tight">{amount}</span>
      {period ? <span className="text-base text-muted-foreground">/ {period}</span> : null}
    </div>
  );
}

export function splitPrice(text: string): [string, string | undefined] {
  const at = text.indexOf('/');
  if (at < 0) return [text.trim(), undefined];
  return [text.slice(0, at).trim(), text.slice(at + 1).trim() || undefined];
}

/**
 * One line of what an offer includes: a number with its label ("10
 * organizations"), a yes/no by its label only when yes, any other value
 * after its label. Nothing for an empty value or a no.
 */
export function featureLine(field: Pick<FieldMeta, 'label' | 'kind'> | undefined, value: unknown): string | null {
  if (!field || value === null || value === undefined || value === '') return null;
  if (field.kind === 'boolean') return value === true || value === 'true' ? field.label : null;
  if (field.kind === 'number') return `${formatNumber(Number(value))} ${field.label.toLowerCase()}`;
  return `${field.label}: ${String(value)}`;
}
