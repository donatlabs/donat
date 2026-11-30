import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useParams } from 'react-router';
import { MailXIcon, ShieldAlertIcon, UserRoundXIcon } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { AuthCard, AuthOutcome, FormError } from '../components/auth-card';
import {
  LoginRefusal,
  acceptInvitation,
  endThisSession,
  explainFailure,
  loadInvitation,
  passwordHint,
  type Invitation,
} from '../auth/login-api';
import { PasswordInput, UsernameField } from '../auth/password-input';
import { createTransport } from '../auth/session';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-up block (sign-up-1), through AuthCard (sign-in-1's form column); sign-in-11's outcome for a link that can no longer be used, and its "Not you?" line, said here before the form as an alert when this browser is signed in as somebody else.

/**
 * Accepting an invitation: `/invitation/<id>`.
 *
 * An invitation is the right to choose the password of one account, once, for
 * a while. The link is the whole of it — whoever holds it may use it — so the
 * screen says whose account it is before asking for anything (the address, as
 * the form's first field: read-only, and the username a password manager
 * saves the new password under), and somebody who was sent the wrong link sees
 * that instead of setting a stranger's password.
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
  | { kind: 'closed'; passwordSet: boolean; message: string }
  /** The engine could not answer. Nothing is known about the link yet. */
  | { kind: 'failed'; message: string };

const closed = (cause: unknown): Stage => ({
  kind: 'closed',
  passwordSet: cause instanceof LoginRefusal && cause.code === 'no_role',
  message: explainFailure(cause, HERE),
});

/**
 * Refusals that end the invitation, as opposed to ones that trying again or
 * typing something else can fix.
 */
const ENDS_IT = new Set(['invitation_not_found', 'no_role', 'not_configured', 'password_disabled']);

const ends = (cause: unknown): boolean => cause instanceof LoginRefusal && ENDS_IT.has(cause.code);

const TITLE = 'Accept your invitation';

/**
 * The address this browser is signed in as, when it is not the one the link
 * is for — an operator who opened a link they made, to test it. `null` when
 * nobody is signed in here, or the same person is.
 */
export function signedInAsSomebodyElse(signedIn: string | null | undefined, invited: string | null | undefined): string | null {
  if (!signedIn || !invited) return null;
  return signedIn.trim().toLowerCase() === invited.trim().toLowerCase() ? null : signedIn;
}

export default function InvitationPage(): ReactElement {
  const { id = '' } = useParams();
  const [stage, setStage] = useState<Stage>({ kind: 'loading' });
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [attempt, setAttempt] = useState(0);
  // Who this browser is signed in as already, if anybody: the shell's own question.
  const [current, setCurrent] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    createTransport()
      .session()
      .then((session) => {
        if (!cancelled) setCurrent(session.authenticated ? (session.user?.email ?? null) : null);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, []);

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
    return <AuthCard title={TITLE} loading />;
  }

  if (stage.kind === 'failed') {
    return (
      <AuthCard title={TITLE}>
        <FormError testId="invitation-unavailable">{stage.message}</FormError>
        <Button
          type="button"
          variant="outline"
          size="lg"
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
      <AuthOutcome
        icon={stage.passwordSet ? ShieldAlertIcon : MailXIcon}
        title={stage.passwordSet ? 'Your password is set' : 'This invitation cannot be used'}
        testId="invitation-closed"
        descriptionTestId="invitation-closed-reason"
        description={stage.message}
        action={{ label: 'Back to signing in', to: '/login' }}
      />
    );
  }

  const { invitation } = stage;
  const hint = passwordHint(invitation.passwordMinLength);
  const other = signedInAsSomebodyElse(current, invitation.email);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      // Signed in as somebody else: their session here ends first, so
      // nothing they had open goes on as them after the link is used.
      if (other) {
        await endThisSession().catch(() => undefined);
        // Signed out here now, whatever the engine says to the password.
        setCurrent(null);
      }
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
      title={invitation.recovery ? 'Choose a new password' : TITLE}
      description={
        invitation.recovery
          ? 'A new password for this account. Setting it signs this account out everywhere else.'
          : 'Choose the password this account will sign in with.'
      }
      testId="invitation"
    >
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        {other ? (
          <Alert data-testid="invitation-other-session">
            <UserRoundXIcon />
            <AlertTitle>You are signed in as {other}</AlertTitle>
            <AlertDescription>
              This link is for {invitation.email}. Continuing signs you out here.
            </AlertDescription>
          </Alert>
        ) : null}
        <FieldGroup className="gap-4">
          {invitation.email ? <UsernameField id="invitation-email" value={invitation.email} className="h-10" /> : null}
          {/* Somebody replacing a password already has a name here. */}
          {!invitation.recovery && (
            <Field>
              <FieldLabel htmlFor="invitation-name">
                Name <span className="font-normal text-muted-foreground">(optional)</span>
              </FieldLabel>
              <Input
                id="invitation-name"
                autoComplete="name"
                className="h-10"
                data-testid="invitation-name"
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </Field>
          )}
          <Field>
            <FieldLabel htmlFor="invitation-password">Password</FieldLabel>
            <PasswordInput
              id="invitation-password"
              autoComplete="new-password"
              autoFocus
              required
              className="h-10"
              aria-describedby={hint ? 'invitation-password-hint' : undefined}
              data-testid="invitation-password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
            {hint && <FieldDescription id="invitation-password-hint">{hint}</FieldDescription>}
          </Field>
        </FieldGroup>
        <FormError testId="invitation-error">{error}</FormError>
        <Button
          type="submit"
          size="lg"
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
