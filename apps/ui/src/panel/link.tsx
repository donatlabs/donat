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

/**
 * An address outside the panel — where a person pays, say — drawn as a prose
 * link that opens in a new tab and tells the page it came from nothing. Only
 * an `https:` address is a link; anything else is shown as text, so a value
 * a row holds can never become a `javascript:` link.
 */
export function ExternalLink({ href, className }: { href: string; className?: string }): ReactElement {
  if (!isHttps(href)) return <span className={cn('break-all', className)}>{href}</span>;
  return (
    <a href={href} target="_blank" rel="noopener noreferrer" className={cn(textLinkClass, 'break-all', className)}>
      {href}
    </a>
  );
}

function isHttps(value: string): boolean {
  try {
    return new URL(value).protocol === 'https:';
  } catch {
    return false;
  }
}

/** An inline text link, the one way prose links look in this panel. */
export function TextLink({ to, className, ...props }: ComponentProps<typeof Link>): ReactElement {
  return <Link to={to} className={cn(textLinkClass, className)} {...props} />;
}
