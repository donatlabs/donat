import { createContext, useContext, type ReactElement, type ReactNode } from 'react';
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { cn } from '@/lib/utils';

/**
 * The frame of every screen inside the shell, on the blocks every page there
 * follows (table-1, workspace-1…4, settings-8…11): one centred `max-w-6xl`
 * column with the blocks' padding, a header, and titled sections under it.
 */

/**
 * A notice every screen under a provider says directly under its header —
 * the agent screens' "calls wait for your approval" — so a group of screens
 * says it once, where the screens are mounted, rather than each screen
 * drawing its own. Nothing outside a provider.
 */
export const PageNotice = createContext<ReactNode>(null);

/**
 * The header a screen opens with: section-header-3 at page level — a
 * `heading-md` title with an optional badge beside it (whose rows these are,
 * whether a thing is on), a muted line capped at `max-w-2xl`, and actions that
 * sit to the right from `sm` up and under the text below it.
 *
 * The title is the page's one `<h1>`; screen readers and the tests find the
 * page by it. It is the same word the sidebar uses for the screen.
 */
export function PageHeader({
  title,
  description,
  badge,
  actions,
  className,
}: {
  title: ReactNode;
  description?: ReactNode;
  /** Beside the title: a `Badge` or `StatusBadge`, never a button. */
  badge?: ReactNode;
  actions?: ReactNode;
  className?: string;
}): ReactElement {
  const notice = useContext(PageNotice);
  return (
    <>
      <header className={cn('flex flex-col gap-4 sm:flex-row sm:items-end sm:justify-between', className)}>
        <div className="flex min-w-0 flex-col gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <h1 className="mb-0 heading-md break-words">{title}</h1>
            {badge ? <span className="flex shrink-0 items-center gap-1.5">{badge}</span> : null}
          </div>
          {description ? <p className="max-w-2xl text-sm text-pretty text-muted-foreground">{description}</p> : null}
        </div>
        {actions ? <div className="flex shrink-0 flex-wrap items-center gap-2">{actions}</div> : null}
      </header>
      {notice}
    </>
  );
}

/**
 * The column a screen's content sits in: centred, `max-w-6xl`, with the
 * blocks' padding (`px-4 py-6 sm:px-6 lg:px-8`).
 *
 * `width="full"` is for the record page alone, which follows view-4: a header
 * and a details column that run the width of the shell.
 */
export function Page({
  children,
  className,
  testId,
  width = 'default',
}: {
  children: ReactNode;
  className?: string;
  testId?: string;
  width?: 'default' | 'full';
}): ReactElement {
  return (
    <div
      className={cn(
        'flex w-full flex-col gap-6 px-4 py-6 sm:px-6 lg:px-8',
        width === 'default' && 'mx-auto max-w-6xl',
        className,
      )}
      data-testid={testId}
    >
      {children}
    </div>
  );
}

/**
 * A titled block within a page: table-header-2 — a `heading-sm` title and a
 * muted line on the left, the section's own controls (filters, a range) on
 * the right from `lg` up and under the text below it. A list of records,
 * calls or questions opens with one.
 */
export function Section({
  id,
  title,
  description,
  actions,
  children,
  className,
  testId,
}: {
  /** Also names the section for assistive technology (`aria-labelledby`). */
  id?: string;
  title: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  testId?: string;
}): ReactElement {
  const headingId = id ? `${id}-title` : undefined;
  return (
    <section
      id={id}
      className={cn('flex flex-col gap-4', className)}
      aria-labelledby={headingId}
      data-testid={testId}
    >
      <div className="flex flex-col justify-between gap-4 lg:flex-row lg:items-end">
        <div className="flex min-w-0 flex-col gap-1">
          <h2 id={headingId} className="mb-0 heading-sm">
            {title}
          </h2>
          {description ? <p className="max-w-2xl text-sm text-pretty text-muted-foreground">{description}</p> : null}
        </div>
        {actions ? <div className="flex flex-col gap-3 sm:flex-row sm:items-center">{actions}</div> : null}
      </div>
      {children}
    </section>
  );
}

/**
 * A titled card: settings-11's right-hand card, and the one card head in this
 * panel. A ruled `CardHeader` with the title as an `<h2 heading-xs>` (and an
 * optional badge beside it), a muted line, and an action to the right that
 * drops under the text on a phone (account-1's `max-sm:grid-cols-1!`).
 *
 * `flush` is for a body that runs to the card's edges — a list, a table.
 * A card with no `children` is a head alone, and is drawn without the rule.
 */
export function SectionCard({
  id,
  title,
  description,
  badge,
  action,
  children,
  flush = false,
  className,
  testId,
}: {
  id?: string;
  title: ReactNode;
  description?: ReactNode;
  badge?: ReactNode;
  action?: ReactNode;
  children?: ReactNode;
  flush?: boolean;
  className?: string;
  testId?: string;
}): ReactElement {
  return (
    <Card id={id} className={cn('scroll-mt-6 gap-0', flush && 'pb-0', className)} data-testid={testId}>
      {/* The rule separates a head from a body: a card that is only a head (a
          collapsed form, settings-9's Password card) is not ruled. */}
      <CardHeader className={cn('max-sm:grid-cols-1!', children !== undefined && 'border-b')}>
        <CardTitle className="flex flex-wrap items-center gap-2">
          <h2 className="mb-0 heading-xs">{title}</h2>
          {badge}
        </CardTitle>
        {description ? <CardDescription className="text-pretty">{description}</CardDescription> : null}
        {action ? <CardAction className="flex items-center gap-2 max-sm:col-start-1 max-sm:row-start-auto max-sm:row-span-1 max-sm:justify-self-start">{action}</CardAction> : null}
      </CardHeader>
      {children === undefined ? null : flush ? children : <CardContent className="pt-4">{children}</CardContent>}
    </Card>
  );
}
