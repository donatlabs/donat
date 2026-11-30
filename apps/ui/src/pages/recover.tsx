import { useState, type FormEvent, type ReactElement } from 'react';
import { MailCheckIcon, MailXIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Field, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { TextLink } from '@/panel/link';
import { AuthCard, AuthOutcome, FormError } from '../components/auth-card';
import { explainFailure, requestRecovery } from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): sign-in-1's form column, through AuthCard; sign-in-11's outcome (icon chip, heading, one action) once the link is sent.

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

const TITLE = 'Forgot your password?';
const BACK = { label: 'Back to signing in', to: '/login' } as const;

export default function RecoverPage(): ReactElement {
  const { offer, retry } = useLoginOptions();
  const [email, setEmail] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [sentTo, setSentTo] = useState<string | null>(null);

  if (offer.kind !== 'ready') return <OfferFallback offer={offer} retry={retry} title={TITLE} />;

  if (!offer.options.recovery) {
    return (
      <AuthOutcome
        icon={MailXIcon}
        title={TITLE}
        testId="recover-closed"
        descriptionTestId="recover-closed-reason"
        description="This deployment does not send password recovery links. Ask whoever manages its people for a new invitation — it lets you choose a password again."
        action={BACK}
      />
    );
  }

  if (sentTo !== null) {
    return (
      <AuthOutcome
        icon={MailCheckIcon}
        title="Check your mail"
        testId="recover-sent"
        descriptionTestId="recover-sent-message"
        description={
          <>
            If an account signs in with a password at{' '}
            <strong className="font-medium text-foreground">{sentTo}</strong>, a link to choose a new
            one is on its way. It works once, for an hour. Your current password keeps working until
            you use it.
          </>
        }
        action={BACK}
      />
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
      title={TITLE}
      description="Say which account, and a link to choose a new password is sent to its address."
      testId="recover"
      footer={
        <p>
          <TextLink to="/login">Back to signing in</TextLink>
        </p>
      }
    >
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          <Field>
            <FieldLabel htmlFor="recover-email">Email</FieldLabel>
            <Input
              id="recover-email"
              type="email"
              autoComplete="email"
              autoFocus
              required
              className="h-10"
              data-testid="recover-email"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </Field>
        </FieldGroup>
        <FormError testId="recover-error">{error}</FormError>
        <Button
          type="submit"
          size="lg"
          className="w-full"
          data-testid="recover-submit"
          disabled={busy || email.trim() === ''}
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Sending…' : 'Send the link'}
        </Button>
      </form>
    </AuthCard>
  );
}
