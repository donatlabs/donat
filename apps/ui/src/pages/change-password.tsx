import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import { KeyRoundIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Spinner } from '@/components/ui/spinner';
import { AuthCard, FormError } from '../components/auth-card';
import { useAuth } from '../auth/auth-context';
import {
  LoginRefusal,
  changePassword,
  explainFailure,
  loadLoginOptions,
  passwordHint,
  safeRedirect,
} from '../auth/login-api';
import { NotYou } from '../auth/not-you';
import { PasswordInput, UsernameField } from '../auth/password-input';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): sign-in-1's form column, through AuthCard, with sign-in-11's icon chip and its "Not you? Sign out" line; settings-9's password labels.

/** Which field a refusal is about; `null` is the whole form. */
function fieldOf(cause: unknown): 'current' | 'next' | null {
  if (!(cause instanceof LoginRefusal)) return null;
  if (cause.code === 'invalid_credentials') return 'current';
  if (['weak_password', 'breached_password', 'same_password'].includes(cause.code)) return 'next';
  return null;
}

const HERE: Record<string, string> = {
  invalid_credentials: 'That is not the password you signed in with.',
};

const TITLE = 'Choose your own password';

/**
 * Choosing your own password before anything else: `/password`.
 *
 * Where the engine sends a session whose password somebody else knows — an
 * operator typed it, or it turned up in a breach list (ADR api-surfaces/021).
 * That session is answered for this, for who-am-I and for signing out, and
 * for nothing else, so the panel brings the person here first: from the
 * sign-in screen when the login says so, and from the shell when a session it
 * finds says so.
 *
 * It asks for the password they signed in with again rather than carrying it
 * over from the sign-in form: a password is not something to keep in a
 * browser's history between two pages. The new one is asked for once, and can
 * be shown — what typing it twice was for.
 */
export function ChangePasswordPage(): ReactElement {
  const auth = useAuth();
  const [query] = useSearchParams();
  const to = safeRedirect(query.get('redirect'));
  const [email, setEmail] = useState<string | null | undefined>(undefined);
  const [minLength, setMinLength] = useState<number | null>(null);
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [error, setError] = useState<{ message: string; field: 'current' | 'next' | null } | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void auth.session().then((session) => {
      if (cancelled) return;
      if (!session.authenticated) {
        auth.signIn(`/password?redirect=${encodeURIComponent(to)}`);
        return;
      }
      // Nothing to choose: a session that may go anywhere goes where it was going.
      if (!session.passwordChangeRequired) {
        window.location.assign(to);
        return;
      }
      setEmail(session.user?.email ?? null);
    });
    loadLoginOptions()
      .then((options) => {
        if (!cancelled) setMinLength(options?.passwordMinLength ?? null);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [auth, to]);

  if (email === undefined) {
    return <AuthCard title={TITLE} icon={KeyRoundIcon} loading="Checking your session…" />;
  }

  const hint = passwordHint(minLength);
  const currentError = error?.field === 'current' ? error.message : '';
  const nextError = error?.field === 'next' ? error.message : '';
  const formError = error && error.field === null ? error.message : '';

  const edit = (field: 'current' | 'next', set: (value: string) => void) => (value: string) => {
    set(value);
    // A refusal is about the value that was refused; once it changes, the
    // sentence no longer describes anything on the screen.
    if (error && (error.field === null || error.field === field)) setError(null);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!current || !next) return;
    setError(null);
    setBusy(true);
    try {
      await changePassword({ currentPassword: current, newPassword: next });
      // The whole page: the session the engine just issued is a different
      // one, good for everything this account may do.
      window.location.assign(to);
    } catch (cause: unknown) {
      setError({ message: explainFailure(cause, HERE), field: fieldOf(cause) });
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title={TITLE}
      icon={KeyRoundIcon}
      description="Somebody else set the password you signed in with, or it turned up in a list of leaked passwords. Choose one only you know before you go on."
      testId="password-change"
      footer={<NotYou returnTo={`/password?redirect=${encodeURIComponent(to)}`} testId="password-sign-out" />}
    >
      <form onSubmit={(event) => void submit(event)} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          {email ? <UsernameField id="password-username" value={email} className="h-10" /> : null}
          <Field data-invalid={currentError ? true : undefined}>
            <FieldLabel htmlFor="password-current">Current password</FieldLabel>
            <PasswordInput
              id="password-current"
              autoComplete="current-password"
              autoFocus
              className="h-10"
              aria-invalid={currentError ? true : undefined}
              aria-describedby={currentError ? 'password-current-error' : undefined}
              data-testid="password-current"
              value={current}
              onChange={(event) => edit('current', setCurrent)(event.target.value)}
            />
            {currentError ? (
              <FieldError id="password-current-error" data-testid="password-current-error">
                {currentError}
              </FieldError>
            ) : null}
          </Field>
          <Field data-invalid={nextError ? true : undefined}>
            <FieldLabel htmlFor="password-new">New password</FieldLabel>
            <PasswordInput
              id="password-new"
              autoComplete="new-password"
              className="h-10"
              aria-invalid={nextError ? true : undefined}
              aria-describedby={
                [hint ? 'password-new-hint' : '', nextError ? 'password-new-error' : ''].filter(Boolean).join(' ') ||
                undefined
              }
              data-testid="password-new"
              value={next}
              onChange={(event) => edit('next', setNext)(event.target.value)}
            />
            {hint ? <FieldDescription id="password-new-hint">{hint}</FieldDescription> : null}
            {nextError ? (
              <FieldError id="password-new-error" data-testid="password-new-error">
                {nextError}
              </FieldError>
            ) : null}
          </Field>
        </FieldGroup>
        <FormError testId="password-error">{formError}</FormError>
        <Button type="submit" size="lg" className="w-full" disabled={busy || !current || !next} data-testid="password-submit">
          {busy ? <Spinner data-icon="inline-start" /> : null}
          {busy ? 'Saving…' : 'Save and continue'}
        </Button>
      </form>
    </AuthCard>
  );
}
