import type { ReactElement, ReactNode } from 'react';
import { cn } from '@/lib/utils';

/**
 * The header every screen inside the shell opens with: the "Donat" page-header
 * pattern (a `heading-md` title, a muted line under it, actions to the right
 * that wrap under it on a narrow screen).
 *
 * The title is the page's one `<h1>`; screen readers and the tests find the
 * page by it.
 */
export function PageHeader({
  title,
  description,
  actions,
  className,
}: {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  className?: string;
}): ReactElement {
  return (
    <header
      className={cn(
        'flex flex-col gap-4 md:flex-row md:items-end md:justify-between',
        className,
      )}
    >
      <div className="min-w-0 space-y-1.5">
        <h1 className="mb-0 heading-md break-words">{title}</h1>
        {description ? <p className="text-sm text-muted-foreground">{description}</p> : null}
      </div>
      {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
    </header>
  );
}

/** The padded column a screen's content sits in. */
export function Page({
  children,
  className,
  testId,
}: {
  children: ReactNode;
  className?: string;
  testId?: string;
}): ReactElement {
  return (
    <div className={cn('flex flex-col gap-6 p-4 md:p-6', className)} data-testid={testId}>
      {children}
    </div>
  );
}

/** A titled block within a page: the "Donat" section-header pattern. */
export function Section({
  title,
  description,
  actions,
  children,
  className,
}: {
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}): ReactElement {
  return (
    <section className={cn('flex flex-col gap-4', className)}>
      <div className="flex flex-col gap-3 md:flex-row md:items-start md:justify-between">
        <div className="space-y-1">
          <h2 className="mb-0 heading-xs">{title}</h2>
          {description ? <p className="paragraph-sm">{description}</p> : null}
        </div>
        {actions ? <div className="flex items-center gap-2">{actions}</div> : null}
      </div>
      {children}
    </section>
  );
}
