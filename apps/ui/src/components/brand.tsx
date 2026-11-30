import type { ReactElement } from 'react';
import { cn } from '@/lib/utils';

/**
 * Donat's mark, as the landing page draws it (lp-navbar-8's logo): a disc in
 * the primary colour with a dot of the foreground at its centre. Drawn from
 * the system's tokens, so it follows the theme. Decorative: the name beside
 * it is what is read.
 */
export function DonatMark({ className }: { className?: string }): ReactElement {
  return (
    <span aria-hidden="true" className={cn('relative inline-flex size-5 shrink-0 rounded-full bg-primary', className)}>
      <span className="m-auto size-2 rounded-full bg-foreground" />
    </span>
  );
}

/** The product's name, set as the landing page sets it beside the mark. */
export const PRODUCT_NAME = 'Donat';
