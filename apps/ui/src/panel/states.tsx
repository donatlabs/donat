import type { ReactElement, ReactNode } from 'react';
import { AlertCircleIcon, InboxIcon, SearchXIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyMedia,
  EmptyTitle,
} from '@/components/ui/empty';
import { Spinner } from '@/components/ui/spinner';

/**
 * The three states a screen is in before it has rows to show: waiting,
 * refused, and answered-with-nothing. One component each, so every screen
 * says them the same way (the "Donat" empty-section pattern).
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

export function EmptyState({
  title,
  description,
  action,
  filtered = false,
}: {
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  /** Nothing matched a search or filter, rather than nothing exists. */
  filtered?: boolean;
}): ReactElement {
  return (
    <Empty className="border border-dashed">
      <EmptyHeader>
        <EmptyMedia variant="icon">{filtered ? <SearchXIcon /> : <InboxIcon />}</EmptyMedia>
        <EmptyTitle>{title}</EmptyTitle>
        {description ? <EmptyDescription>{description}</EmptyDescription> : null}
      </EmptyHeader>
      {action ? <EmptyContent>{action}</EmptyContent> : null}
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
