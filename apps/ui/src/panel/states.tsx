import type { ReactElement, ReactNode } from 'react';
import { AlertCircleIcon, ArrowRightIcon, InboxIcon, SearchXIcon, XIcon, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '@/components/ui/empty';
import {
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemGroup,
  ItemMedia,
  ItemTitle,
} from '@/components/ui/item';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { ButtonLink } from './link';

/**
 * The three states a screen is in before it has rows to show: waiting,
 * refused, and answered-with-nothing. One component each, so every screen
 * says them the same way (the empty blocks, empty-section-2).
 */

export function LoadingState({ label = 'Loading…' }: { label?: string }): ReactElement {
  return (
    <div
      className="flex items-center justify-center gap-2 py-16 text-sm text-muted-foreground"
      role="status"
      aria-live="polite"
    >
      <Spinner />
      {label}
    </div>
  );
}

export function ErrorState({
  title = 'Something went wrong',
  description,
  action,
}: {
  title?: string;
  description?: ReactNode;
  action?: ReactNode;
}): ReactElement {
  return (
    <Empty className="border border-dashed" role="alert">
      <EmptyHeader>
        <EmptyMedia variant="icon" className="bg-destructive/10 text-destructive">
          <AlertCircleIcon />
        </EmptyMedia>
        <EmptyTitle>{title}</EmptyTitle>
        {description ? <EmptyDescription>{description}</EmptyDescription> : null}
      </EmptyHeader>
      {action ? <EmptyContent>{action}</EmptyContent> : null}
    </Empty>
  );
}

/** Something that will appear here, said as one of empty-section-2's outlined items. */
export interface EmptyItem {
  icon: LucideIcon;
  title: string;
  description: string;
  /** A screen of this panel that says more; omitted when there is none. */
  to?: string;
}

/**
 * Nothing to show, said one of three ways:
 *
 * - **nothing yet, and what will come** — `items`: empty-section-2, a heading,
 *   a line, and an outlined item for each thing that will appear, each with a
 *   way to the screen that says more;
 * - **nothing yet** — no `items`: the empty block, dashed, with an inbox;
 * - **nothing matches** — `filtered`: the same block with a `SearchXIcon`,
 *   and a Clear button when `onClear` is given.
 *
 * A tool the role is not published is none of these: its card is not drawn,
 * and a tool's name is never said to the person reading.
 */
export function EmptyState({
  title,
  description,
  action,
  items,
  filtered = false,
  onClear,
  clearLabel = 'Clear filters',
  testId,
}: {
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  /** What will appear here: empty-section-2's items. */
  items?: EmptyItem[];
  /** Nothing matched a search or filter, rather than nothing exists. */
  filtered?: boolean;
  /** With `filtered`: clears the search and filters. */
  onClear?: () => void;
  clearLabel?: string;
  testId?: string;
}): ReactElement {
  if (items && items.length > 0 && !filtered) {
    return (
      <section className="flex flex-col gap-4" data-testid={testId}>
        <div className="space-y-1">
          <h2 className="mb-0 text-card-foreground heading-sm">{title}</h2>
          {description ? <p className="text-sm text-pretty text-muted-foreground">{description}</p> : null}
        </div>
        <ItemGroup className={cn('grid', items.length > 1 && 'md:grid-cols-2')}>
          {items.map((item) => {
            const Icon = item.icon;
            return (
              <Item key={item.title} variant="outline" className="items-start">
                <ItemMedia variant="icon">
                  <Icon className="text-primary" />
                </ItemMedia>
                <ItemContent>
                  <ItemTitle>{item.title}</ItemTitle>
                  <ItemDescription>{item.description}</ItemDescription>
                </ItemContent>
                {item.to ? (
                  <ItemActions>
                    <ButtonLink to={item.to} variant="ghost" size="icon" aria-label={`Open ${item.title}`}>
                      <ArrowRightIcon />
                    </ButtonLink>
                  </ItemActions>
                ) : null}
              </Item>
            );
          })}
        </ItemGroup>
        {action ? <div>{action}</div> : null}
      </section>
    );
  }
  const clear =
    filtered && onClear ? (
      <Button variant="outline" onClick={onClear}>
        <XIcon data-icon="inline-start" />
        {clearLabel}
      </Button>
    ) : null;
  return (
    <Empty className="border border-dashed" data-testid={testId}>
      <EmptyHeader>
        <EmptyMedia variant="icon">{filtered ? <SearchXIcon /> : <InboxIcon />}</EmptyMedia>
        <EmptyTitle>{title}</EmptyTitle>
        {description ? <EmptyDescription>{description}</EmptyDescription> : null}
      </EmptyHeader>
      {action || clear ? (
        <EmptyContent>
          <div className="flex flex-wrap justify-center gap-2">
            {clear}
            {action}
          </div>
        </EmptyContent>
      ) : null}
    </Empty>
  );
}

/** "Try again" — the one recovery action every failed load offers. */
export function RetryButton({ onRetry }: { onRetry: () => void }): ReactElement {
  return (
    <Button variant="outline" onClick={onRetry}>
      Try again
    </Button>
  );
}
