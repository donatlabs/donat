import { useState, type FormEvent, type ReactElement } from 'react';
import { Link } from 'react-router';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button, buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { TextLink } from '@/panel/link';
import { AuthCard, FormError } from '../components/auth-card';
import { explainFailure, requestRecovery } from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-in block (sign-in-1), through AuthCard.

/**
 * A link that looks like the outline button. A real `<a>` rather than Base
 * UI's Button rendered as one, which would announce it as a button.
 */
const OUTLINE_LINK = cn(buttonVariants({ variant: 'outline' }), 'w-full');

/**
 * A forgotten password: `/recover`.
 *
 * The person gives an address, and where an account signs in with a password
 * at it, the deployment sends a link to choose a new one — the same kind of
 * link an invitation is, good for an hour. The engine records the link; the
 * deployment delivers it.
 *
 * The screen cannot say whether there was such an account, because the engine
 * does not: an answer that differed would tell anybody who has an account
 * here. So it says "if", and says the same thing every time.
 *
 * Asking changes nothing about the account. The old password keeps working,
 * and whoever is signed in stays signed in, until somebody opens the link and
 * chooses a new one — a stranger typing an address into this form must not be
 * able to sign anybody out.
 */

export default function RecoverPage(): ReactElement {
  const { offer, retry } = useLoginOptions();
  const [email, setEmail] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [sentTo, setSentTo] = useState<string | null>(null);

  if (offer.kind !== 'ready') return <OfferFallback offer={offer} retry={retry} />;

  if (!offer.options.recovery) {
    return (
      <AuthCard title="Forgot your password?" testId="recover-closed">
        <p className="text-sm text-muted-foreground" data-testid="recover-closed-reason">
          This deployment does not send password recovery links. Ask whoever manages its people
          for a new invitation — it lets you choose a password again.
        </p>
        <Link to="/login" className={OUTLINE_LINK}>
          Back to signing in
        </Link>
      </AuthCard>
    );
  }

  if (sentTo !== null) {
    return (
      <AuthCard title="Check your mail" testId="recover-sent">
        <Alert role="status">
          <AlertDescription data-testid="recover-sent-message">
            If an account signs in with a password at{' '}
            <strong className="font-medium text-foreground">{sentTo}</strong>, a link to choose a
            new one is on its way. It works once, for an hour. Your current password keeps working
            until you use it.
          </AlertDescription>
        </Alert>
        <Link to="/login" className={OUTLINE_LINK}>
          Back to signing in
        </Link>
      </AuthCard>
    );
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      await requestRecovery(email.trim());
      setSentTo(email.trim());
    } catch (cause: unknown) {
      setError(explainFailure(cause));
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title="Forgot your password?"
      description="Say which account, and a link to choose a new password is sent to its address."
      testId="recover"
    >
      <FormError testId="recover-error">{error}</FormError>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          <Field>
            <FieldLabel htmlFor="recover-email">Email</FieldLabel>
            <Input
              id="recover-email"
              type="email"
              autoComplete="email"
              required
              data-testid="recover-email"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </Field>
        </FieldGroup>
        <Button
          type="submit"
          className="w-full"
          data-testid="recover-submit"
          disabled={busy || email.trim() === ''}
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Sending…' : 'Send the link'}
        </Button>
      </form>
      <p className="text-center text-sm text-muted-foreground">
        <TextLink to="/login">Back to signing in</TextLink>
      </p>
    </AuthCard>
  );
}
