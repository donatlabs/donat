import type { ReactElement, ReactNode } from 'react';
import { DatabaseIcon } from 'lucide-react';

/** The product mark: the same square the sidebar opens with, and the name. */
export function BrandMark(): ReactElement {
  return (
    <div className="flex items-center gap-2.5">
      <div className="flex size-8 items-center justify-center rounded-lg bg-primary text-primary-foreground">
        <DatabaseIcon className="size-4" />
      </div>
      <span className="text-base font-semibold tracking-tight">donat</span>
    </div>
  );
}

/**
 * The frame every screen outside the shell shares: signing in, registering,
 * recovering a password, accepting an invitation, letting an MCP client in.
 * It is the "Donat" sign-in block (sign-in-1) — the mark, a `heading-md` title, a muted
 * line, then the form — in one narrow column.
 *
 * One component rather than copies of the same markup, because these are one
 * conversation — somebody moves between them by a link — and a heading that
 * jumps or a column that changes width between two of them reads as leaving
 * the product.
 */
export function AuthCard({
  title,
  description,
  children,
  testId,
}: {
  title: string;
  description?: ReactNode;
  children: ReactNode;
  testId?: string;
}): ReactElement {
  return (
    <div className="flex min-h-svh items-center justify-center bg-background px-6 py-16">
      <div className="w-full max-w-sm" data-testid={testId}>
        <div className="mb-6 flex flex-col gap-y-6">
          <BrandMark />
          <div className="flex flex-col gap-y-3">
            <h1 className="mb-0 heading-md">{title}</h1>
            {description ? <p className="text-sm text-muted-foreground">{description}</p> : null}
          </div>
        </div>
        <div className="flex flex-col gap-4">{children}</div>
      </div>
    </div>
  );
}

/** A refusal, announced: a screen reader hears it without hunting for it. */
export function FormError({
  children,
  testId,
}: {
  children: ReactNode;
  testId: string;
}): ReactElement | null {
  if (!children) return null;
  return (
    <p role="alert" id={testId} className="text-sm font-medium text-destructive" data-testid={testId}>
      {children}
    </p>
  );
}
