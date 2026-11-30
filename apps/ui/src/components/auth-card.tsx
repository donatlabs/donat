import type { ReactElement, ReactNode } from 'react';
import { DatabaseIcon, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { FieldError } from '@/components/ui/field';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { ButtonLink } from '@/panel/link';

/**
 * The product mark: the same square the sidebar opens with, and the name. A
 * link to the start, as sign-in-1's logo is: from any screen outside the shell
 * it is the way back to the panel.
 */
export function BrandMark(): ReactElement {
  return (
    <a
      href="/"
      className="flex w-fit items-center gap-2.5 rounded-lg outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
    >
      <span className="flex size-8 items-center justify-center rounded-lg bg-primary text-primary-foreground">
        <DatabaseIcon className="size-4" aria-hidden="true" />
      </span>
      <span className="text-base font-semibold tracking-tight">donat</span>
    </a>
  );
}

/**
 * Waiting for an answer before a screen outside the shell has anything to
 * show: one spinner and one sentence, centred, and announced (the
 * `LoadingState` of the screens inside the shell, at the frame's size).
 */
export function AuthLoading({ label = 'Loading…' }: { label?: string }): ReactElement {
  return (
    <p
      className="flex items-center justify-center gap-2 py-6 text-sm text-muted-foreground"
      role="status"
      aria-live="polite"
      data-testid="auth-loading"
    >
      <Spinner />
      {label}
    </p>
  );
}

/**
 * The frame every screen outside the shell shares: signing in, registering,
 * recovering a password, accepting an invitation, letting an MCP client or a
 * device in, and the account that may not use the panel.
 *
 * It is sign-in-1's form column, without the block's media half: the mark
 * (linking to the start), a `heading-md` title, a muted line, then the form,
 * in one `max-w-sm` column centred on the page. `icon` adds sign-in-11's chip
 * above the title (`size-11 rounded-xl border bg-muted/50`) — an outcome says
 * with it what kind of answer this is. `loading` replaces the body with
 * {@link AuthLoading}, under the title the screen will have, so the heading
 * does not jump from a placeholder to the real one. `footer` is the centred
 * muted lines under the body ("Already have one? Sign in", "Not you? Sign
 * out").
 *
 * One component rather than copies of the same markup, because these are one
 * conversation — somebody moves between them by a link — and a heading that
 * jumps or a column that changes width between two of them reads as leaving
 * the product. It is the only place outside the shell that fills the window
 * (`min-h-svh`; `design-system.test.ts` refuses it anywhere else).
 */
export function AuthCard({
  title,
  description,
  icon: Icon,
  loading,
  footer,
  children,
  testId,
}: {
  title: string;
  description?: ReactNode;
  /** sign-in-11's chip above the title. */
  icon?: LucideIcon;
  /** Still asking: the body is a spinner, with this sentence when it is a string. */
  loading?: boolean | string;
  /** Centred muted lines under the body, each a `<p>`. */
  footer?: ReactNode;
  children?: ReactNode;
  testId?: string;
}): ReactElement {
  return (
    <div className="flex min-h-svh items-center justify-center bg-background px-6 py-16">
      <div className="w-full max-w-sm" data-testid={testId}>
        <div className="mb-6 flex flex-col gap-y-6">
          <BrandMark />
          {Icon ? (
            <span
              className="flex size-11 items-center justify-center rounded-xl border bg-muted/50 text-foreground"
              data-slot="auth-icon"
            >
              <Icon className="size-5" aria-hidden="true" />
            </span>
          ) : null}
          <div className="flex flex-col gap-y-3">
            <h1 className="mb-0 heading-md">{title}</h1>
            {description ? <p className="text-sm text-pretty text-muted-foreground">{description}</p> : null}
          </div>
        </div>
        <div className="flex flex-col gap-4">
          {loading ? <AuthLoading label={typeof loading === 'string' ? loading : undefined} /> : children}
        </div>
        {footer ? (
          <div className="mt-6 flex flex-col gap-1 text-center text-sm text-muted-foreground">{footer}</div>
        ) : null}
      </div>
    </div>
  );
}

/** The one thing to do after an outcome: a link to another screen, or a button. */
export type OutcomeAction = {
  label: string;
  testId?: string;
  variant?: 'default' | 'outline';
} & ({ to: string } | { onClick: () => void });

/**
 * A screen outside the shell that has reached its end: a link was sent, an
 * invitation cannot be used, an application was refused, a device was
 * answered, an account may not use the panel. sign-in-11's composition — the
 * icon chip, the heading, a sentence — and one full-width action, so nobody
 * who lands here is left without a next step. The sentence is announced
 * (`role="status"`): it is what changed.
 *
 * `action` is omitted only where there is nowhere to go — a deployment with no
 * login at all.
 */
export function AuthOutcome({
  icon,
  title,
  description,
  descriptionTestId,
  action,
  footer,
  testId,
}: {
  icon: LucideIcon;
  title: string;
  description: ReactNode;
  descriptionTestId?: string;
  action?: OutcomeAction;
  footer?: ReactNode;
  testId?: string;
}): ReactElement {
  return (
    <AuthCard
      icon={icon}
      title={title}
      description={
        <span role="status" data-testid={descriptionTestId}>
          {description}
        </span>
      }
      footer={footer}
      testId={testId}
    >
      {action ? <OutcomeButton action={action} /> : null}
    </AuthCard>
  );
}

function OutcomeButton({ action }: { action: OutcomeAction }): ReactElement {
  const variant = action.variant ?? 'outline';
  if ('to' in action) {
    return (
      <ButtonLink to={action.to} variant={variant} size="lg" className="w-full" data-testid={action.testId}>
        {action.label}
      </ButtonLink>
    );
  }
  return (
    <Button type="button" variant={variant} size="lg" className="w-full" data-testid={action.testId} onClick={action.onClick}>
      {action.label}
    </Button>
  );
}

/**
 * A refusal of the whole form, said the way the design system says a field's
 * error (`FieldError`: the destructive line, announced) — and in one place on
 * every form: directly above the submit button. A refusal about one field is
 * that field's own `FieldError` instead, beside `aria-invalid`.
 */
export function FormError({
  children,
  testId,
  className,
}: {
  children: ReactNode;
  testId?: string;
  className?: string;
}): ReactElement | null {
  if (!children) return null;
  return (
    <FieldError id={testId} className={cn(className)} data-testid={testId}>
      {children}
    </FieldError>
  );
}
