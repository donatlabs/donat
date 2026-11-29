import type { ReactElement, ReactNode } from 'react';
import {
  AuthPage,
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from '@refinest/ui-shadcn';

/**
 * The frame every screen outside the shell shares: signing in, registering,
 * accepting an invitation.
 *
 * One component rather than three copies of the same markup, because these
 * are one conversation — somebody moves between them by a link — and a
 * heading that jumps or a card that changes width between two of them reads
 * as leaving the product.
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
    <AuthPage footer="donat">
      <Card className="mx-auto w-full max-w-sm" data-testid={testId}>
        <CardHeader className="space-y-1.5 text-center">
          <CardTitle className="text-2xl">{title}</CardTitle>
          {description && (
            <CardDescription className="text-balance">{description}</CardDescription>
          )}
        </CardHeader>
        <CardContent className="space-y-4">{children}</CardContent>
      </Card>
    </AuthPage>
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
    <p role="alert" className="font-medium text-destructive text-sm" data-testid={testId}>
      {children}
    </p>
  );
}
