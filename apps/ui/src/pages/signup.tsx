import { useState, type FormEvent, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { Button, buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { TextLink } from '@/panel/link';
import { AuthCard, FormError } from '../components/auth-card';
import { explainFailure, passwordHint, safeRedirect, signUp } from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-up block (sign-up-1), through AuthCard.

/**
 * A link that looks like the outline button. A real `<a>` rather than Base
 * UI's Button rendered as one, which would announce it as a button.
 */
const OUTLINE_LINK = cn(buttonVariants({ variant: 'outline' }), 'w-full');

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

  if (offer.kind !== 'ready') return <OfferFallback offer={offer} retry={retry} />;
  const { options } = offer;

  if (!options.signup || !options.password) {
    return (
      <AuthCard title="Registration is closed" testId="signup-closed">
        <p className="text-sm text-muted-foreground">
          This deployment does not let people register themselves. Somebody who manages its
          people can invite you instead.
        </p>
        <Link to={loginHref} className={OUTLINE_LINK}>
          Back to signing in
        </Link>
      </AuthCard>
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
    <AuthCard title="Create an account" description="For this deployment's panel." testId="signup">
      <FormError testId="signup-error">{error}</FormError>
      <form onSubmit={submit} noValidate className="flex flex-col gap-4">
        <FieldGroup className="gap-4">
          <Field>
            <FieldLabel htmlFor="signup-email">Email</FieldLabel>
            <Input
              id="signup-email"
              type="email"
              autoComplete="email"
              required
              data-testid="signup-email"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="signup-name">Name</FieldLabel>
            <Input
              id="signup-name"
              autoComplete="name"
              data-testid="signup-name"
              value={name}
              onChange={(event) => setName(event.target.value)}
            />
          </Field>
          <Field>
            <FieldLabel htmlFor="signup-password">Password</FieldLabel>
            <Input
              id="signup-password"
              type="password"
              autoComplete="new-password"
              required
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
        <Button
          type="submit"
          className="w-full"
          data-testid="signup-submit"
          disabled={busy || email === '' || password === ''}
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Creating…' : 'Create the account'}
        </Button>
      </form>
      <p className="text-center text-sm text-muted-foreground">
        Already have one?{' '}
        <TextLink data-testid="signup-login" to={loginHref}>
          Sign in
        </TextLink>
      </p>
    </AuthCard>
  );
}
