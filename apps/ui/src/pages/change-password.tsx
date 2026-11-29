import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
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

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-in block (sign-in-1), through AuthCard.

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
 * browser's history between two pages.
 */
export function ChangePasswordPage(): ReactElement {
  const auth = useAuth();
  const [query] = useSearchParams();
  const to = safeRedirect(query.get('redirect'));
  const [checked, setChecked] = useState(false);
  const [minLength, setMinLength] = useState<number | null>(null);
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [repeat, setRepeat] = useState('');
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
      setChecked(true);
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

  if (!checked) {
    return (
      <AuthCard title="Choose your own password">
        <div className="flex items-center gap-2 text-sm text-muted-foreground" role="status">
          <Spinner />
          Checking your session…
        </div>
      </AuthCard>
    );
  }

  const mismatch = repeat !== '' && next !== repeat;
  const hint = passwordHint(minLength);
  const currentError = error?.field === 'current' ? error.message : '';
  const nextError = error?.field === 'next' ? error.message : '';
  const formError = error && error.field === null ? error.message : '';

  const edit = (field: 'current' | 'next' | 'repeat', set: (value: string) => void) => (value: string) => {
    set(value);
    // A refusal is about the value that was refused; once it changes, the
    // sentence no longer describes anything on the screen.
    if (error && (error.field === null || error.field === field || (field === 'repeat' && error.field === 'next'))) {
      setError(null);
    }
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (mismatch || !current || !next) return;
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
      title="Choose your own password"
      description="The password you signed in with has to be replaced: somebody else set it, or it turned up in a list of leaked passwords. Choose one only you know before you go on."
      testId="password-change"
    >
      <form onSubmit={(event) => void submit(event)} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          <Field data-invalid={currentError ? true : undefined}>
            <FieldLabel htmlFor="password-current">The password you signed in with</FieldLabel>
            <Input
              id="password-current"
              type="password"
              autoComplete="current-password"
              autoFocus
              aria-invalid={currentError ? true : undefined}
              data-testid="password-current"
              value={current}
              onChange={(event) => edit('current', setCurrent)(event.target.value)}
            />
            {currentError ? <FieldError data-testid="password-current-error">{currentError}</FieldError> : null}
          </Field>
          <Field data-invalid={nextError ? true : undefined}>
            <FieldLabel htmlFor="password-new">New password</FieldLabel>
            <Input
              id="password-new"
              type="password"
              autoComplete="new-password"
              aria-invalid={nextError ? true : undefined}
              aria-describedby={hint ? 'password-new-hint' : undefined}
              data-testid="password-new"
              value={next}
              onChange={(event) => edit('next', setNext)(event.target.value)}
            />
            {hint ? <FieldDescription id="password-new-hint">{hint}</FieldDescription> : null}
            {nextError ? <FieldError data-testid="password-new-error">{nextError}</FieldError> : null}
          </Field>
          <Field data-invalid={mismatch ? true : undefined}>
            <FieldLabel htmlFor="password-repeat">Again</FieldLabel>
            <Input
              id="password-repeat"
              type="password"
              autoComplete="new-password"
              aria-invalid={mismatch ? true : undefined}
              data-testid="password-repeat"
              value={repeat}
              onChange={(event) => edit('repeat', setRepeat)(event.target.value)}
            />
            {mismatch ? <FieldError data-testid="password-mismatch">Those two do not match.</FieldError> : null}
          </Field>
        </FieldGroup>
        <FormError testId="password-error">{formError}</FormError>
        <Button
          type="submit"
          className="w-full"
          disabled={busy || !current || !next || mismatch}
          data-testid="password-submit"
        >
          {busy ? <Spinner data-icon="inline-start" /> : null}
          {busy ? 'Saving…' : 'Save and continue'}
        </Button>
        <p className="text-center text-sm text-muted-foreground">
          Not you?{' '}
          <button
            type="button"
            className="text-foreground underline underline-offset-4"
            data-testid="password-sign-out"
            onClick={() => void auth.signOut()}
          >
            Sign out
          </button>
        </p>
      </form>
    </AuthCard>
  );
}
