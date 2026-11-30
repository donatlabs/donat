import type { ComponentProps, ReactElement } from 'react';
import type { VariantProps } from 'class-variance-authority';
import { Link } from 'react-router';
import { buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';

/**
 * A link that looks like the design system's Button.
 *
 * It is a real `<a>`, styled with `buttonVariants`, rather than Base UI's
 * Button rendering an anchor: that route puts `role="button"` on the `<a>`,
 * and a screen reader (and every test that asks for a link) then no longer
 * sees a link.
 */
export function ButtonLink({
  to,
  variant,
  size,
  className,
  ...props
}: ComponentProps<typeof Link> & VariantProps<typeof buttonVariants>): ReactElement {
  return <Link to={to} className={cn(buttonVariants({ variant, size }), className)} {...props} />;
}

/**
 * How prose links look in this panel. Exported for the one control that reads
 * as a link and is a button — "Not you? Sign out" — so it looks the same.
 */
export const textLinkClass = 'font-medium text-foreground underline underline-offset-4 hover:text-foreground/80';

/** An inline text link, the one way prose links look in this panel. */
export function TextLink({ to, className, ...props }: ComponentProps<typeof Link>): ReactElement {
  return <Link to={to} className={cn(textLinkClass, className)} {...props} />;
}
