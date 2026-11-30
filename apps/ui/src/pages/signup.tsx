import { useState, type FormEvent, type ReactElement } from 'react';
import { useLocation } from 'react-router';
import { UserXIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { TextLink } from '@/panel/link';
import { AuthCard, AuthOutcome, FormError } from '../components/auth-card';
import { explainFailure, passwordHint, safeRedirect, signUp } from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';
import { PasswordInput } from '../auth/password-input';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-up block (sign-up-1) — Name, Email, Password — through AuthCard (sign-in-1's form column); sign-in-11's outcome for a closed registration.

/**
 * Registering.
 *
 * Open only where a deployment says so: it names the role a new account gets
 * (`DONAT_AUTH_SIGNUP_ROLE`), and without one the engine has no such route.
 * The screen asks the engine rather than a build flag, so a deployment that
 * closes registration closes this form with it — and somebody who follows an
 * old link is told that, not shown a form that can only fail.
 *
 * The role is not chosen here and cannot be: what a self-registered account
 * may do is the deployment's decision, made once, for all of them.
 *
 * The password is asked for once: it can be shown, which is what a second
 * copy of it was for.
 */

export default function SignupPage(): ReactElement {
  const location = useLocation();
  const from = safeRedirect(new URLSearchParams(location.search).get('redirect'));
  const loginHref = from === '/' ? '/login' : `/login?redirect=${encodeURIComponent(from)}`;

  const { offer, retry } = useLoginOptions();
  const [email, setEmail] = useState('');
  const [name, setName] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  if (offer.kind !== 'ready') return <OfferFallback offer={offer} retry={retry} title="Create an account" />;
  const { options } = offer;

  if (!options.signup || !options.password) {
    return (
      <AuthOutcome
        icon={UserXIcon}
        title="Registration is closed"
        testId="signup-closed"
        description="This deployment does not let people register themselves. Somebody who manages its people can invite you instead."
        action={{ label: 'Back to signing in', to: loginHref }}
      />
    );
  }

  const hint = passwordHint(options.passwordMinLength);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      // The engine signs a new account in with the same answer that creates
      // it, so there is no second step to walk somebody through.
      await signUp({ email, password, ...(name.trim() ? { name: name.trim() } : {}) });
      window.location.assign(from);
    } catch (cause: unknown) {
      setError(explainFailure(cause));
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title="Create an account"
      description="For this deployment's panel."
      testId="signup"
      footer={
        <p>
          Already have one?{' '}
          <TextLink data-testid="signup-login" to={loginHref}>
            Sign in
          </TextLink>
        </p>
      }
    >
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          <Field>
            <FieldLabel htmlFor="signup-name">
              Name <span className="font-normal text-muted-foreground">(optional)</span>
            </FieldLabel>
            <Input
              id="signup-name"
              autoComplete="name"
              autoFocus
              className="h-10"
              data-testid="signup-name"
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="signup-email">Email</FieldLabel>
            <Input
              id="signup-email"
              type="email"
              autoComplete="email"
              required
              className="h-10"
              data-testid="signup-email"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="signup-password">Password</FieldLabel>
            <PasswordInput
              id="signup-password"
              autoComplete="new-password"
              required
              className="h-10"
              aria-describedby={hint ? 'signup-password-hint' : undefined}
              data-testid="signup-password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
            {hint && (
              <FieldDescription id="signup-password-hint" data-testid="signup-password-hint">
                {hint}
              </FieldDescription>
            )}
          </Field>
        </FieldGroup>
        <FormError testId="signup-error">{error}</FormError>
        <Button
          type="submit"
          size="lg"
          className="w-full"
          data-testid="signup-submit"
          disabled={busy || email === '' || password === ''}
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Creating…' : 'Create the account'}
        </Button>
      </form>
    </AuthCard>
  );
}
