import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { Link, useParams } from 'react-router';
import { Button, buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { AuthCard, FormError } from '../components/auth-card';
import {
  LoginRefusal,
  acceptInvitation,
  explainFailure,
  loadInvitation,
  passwordHint,
  type Invitation,
} from '../auth/login-api';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-up block (sign-up-1), through AuthCard.

/**
 * A link that looks like the outline button. A real `<a>` rather than Base
 * UI's Button rendered as one, which would announce it as a button.
 */
const OUTLINE_LINK = cn(buttonVariants({ variant: 'outline' }), 'w-full');

/**
 * Accepting an invitation: `/invitation/<id>`.
 *
 * An invitation is the right to choose the password of one account, once, for
 * a while. The link is the whole of it — whoever holds it may use it — so the
 * screen says whose account it is before asking for anything, and somebody
 * who was sent the wrong link sees that instead of setting a stranger's
 * password.
 *
 * Accepting signs the person in with the same answer. The one case where it
 * does not is an account nobody has given a role yet: the password is set, the
 * invitation is spent, and there is nothing the account may do until somebody
 * grants it one. That is an end state with its own sentence, not an error to
 * retry.
 */

/**
 * What a refusal means on this screen in particular.
 *
 * A route that is not there reads as `not_configured`, and here the only way
 * the invitation route is not there is a deployment that takes no passwords.
 */
const HERE: Record<string, string> = {
  not_configured:
    'This deployment does not sign anybody in with a password, so there is no invitation to accept here.',
  password_disabled:
    'This deployment does not sign anybody in with a password, so there is no invitation to accept here.',
  no_role:
    'Your password is set, but this account has no role on this deployment yet. Somebody who manages its people has to give it one before you can sign in.',
};

type Stage =
  | { kind: 'loading' }
  | { kind: 'ready'; invitation: Invitation }
  /** Nothing more can be done with this link; `message` says why. */
  | { kind: 'closed'; title: string; message: string }
  /** The engine could not answer. Nothing is known about the link yet. */
  | { kind: 'failed'; message: string };

const closed = (cause: unknown): Stage => ({
  kind: 'closed',
  title:
    cause instanceof LoginRefusal && cause.code === 'no_role'
      ? 'Your password is set'
      : 'This invitation cannot be used',
  message: explainFailure(cause, HERE),
});

/**
 * Refusals that end the invitation, as opposed to ones that trying again or
 * typing something else can fix.
 */
const ENDS_IT = new Set(['invitation_not_found', 'no_role', 'not_configured', 'password_disabled']);

const ends = (cause: unknown): boolean => cause instanceof LoginRefusal && ENDS_IT.has(cause.code);

export default function InvitationPage(): ReactElement {
  const { id = '' } = useParams();
  const [stage, setStage] = useState<Stage>({ kind: 'loading' });
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setStage({ kind: 'loading' });
    loadInvitation(id)
      .then((invitation) => {
        if (cancelled) return;
        setName(invitation.name ?? '');
        setStage({ kind: 'ready', invitation });
      })
      .catch((cause: unknown) => {
        if (cancelled) return;
        // An engine that could not answer has said nothing about the link,
        // and calling the invitation unusable on the strength of that would
        // send somebody away from one that still works.
        setStage(ends(cause) ? closed(cause) : { kind: 'failed', message: explainFailure(cause) });
      });
    return () => {
      cancelled = true;
    };
  }, [id, attempt]);

  if (stage.kind === 'loading') {
    return (
      <AuthCard title="Invitation">
        <p
          className="flex items-center justify-center gap-2 text-sm text-muted-foreground"
          role="status"
          aria-live="polite"
        >
          <Spinner />
          Loading…
        </p>
      </AuthCard>
    );
  }

  if (stage.kind === 'failed') {
    return (
      <AuthCard title="Invitation">
        <FormError testId="invitation-unavailable">{stage.message}</FormError>
        <Button
          type="button"
          variant="outline"
          className="w-full"
          onClick={() => setAttempt((n) => n + 1)}
        >
          Try again
        </Button>
      </AuthCard>
    );
  }

  if (stage.kind === 'closed') {
    return (
      <AuthCard title={stage.title} testId="invitation-closed">
        <p className="text-sm text-muted-foreground" data-testid="invitation-closed-reason">
          {stage.message}
        </p>
        <Link to="/login" className={OUTLINE_LINK}>
          Go to signing in
        </Link>
      </AuthCard>
    );
  }

  const { invitation } = stage;
  const hint = passwordHint(invitation.passwordMinLength);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      await acceptInvitation(id, {
        password,
        ...(!invitation.recovery && name.trim() ? { name: name.trim() } : {}),
      });
      // Signed in. Load the panel from the start, as whoever this now is.
      window.location.assign('/');
    } catch (cause: unknown) {
      if (ends(cause)) {
        setStage(closed(cause));
      } else {
        setError(explainFailure(cause, HERE));
      }
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title={invitation.recovery ? 'Choose a new password' : 'Accept your invitation'}
      description={
        <>
          {invitation.recovery ? 'A new password for' : 'Choose a password for'}{' '}
          <strong className="font-medium text-foreground" data-testid="invitation-email">{invitation.email ?? 'this account'}</strong>.
          {invitation.recovery && ' Setting it signs this account out everywhere else.'}
        </>
      }
      testId="invitation"
    >
      <FormError testId="invitation-error">{error}</FormError>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          {/* Somebody replacing a password already has a name here. */}
          {!invitation.recovery && (
            <Field>
              <FieldLabel htmlFor="invitation-name">Name</FieldLabel>
              <Input
                id="invitation-name"
                autoComplete="name"
                data-testid="invitation-name"
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </Field>
          )}
          <Field>
            <FieldLabel htmlFor="invitation-password">Password</FieldLabel>
            <Input
              id="invitation-password"
              type="password"
              autoComplete="new-password"
              required
              aria-describedby={hint ? 'invitation-password-hint' : undefined}
              data-testid="invitation-password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
            {hint && <FieldDescription id="invitation-password-hint">{hint}</FieldDescription>}
          </Field>
        </FieldGroup>
        <Button
          type="submit"
          className="w-full"
          data-testid="invitation-submit"
          disabled={busy || password === ''}
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Setting it…' : 'Set the password and sign in'}
        </Button>
      </form>
    </AuthCard>
  );
}
