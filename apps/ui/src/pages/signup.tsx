import { useState, type FormEvent, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { Button, Input, Label } from '@refinest/ui-shadcn';
import { AuthCard, FormError } from '../components/auth-card';
import { explainFailure, passwordHint, safeRedirect, signUp } from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';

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
        <p className="text-muted-foreground text-sm">
          This deployment does not let people register themselves. Somebody who manages its
          people can invite you instead.
        </p>
        <Button asChild variant="outline" className="w-full">
          <Link to={loginHref}>Back to signing in</Link>
        </Button>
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
      <form onSubmit={submit} noValidate className="space-y-4">
        <div className="space-y-2">
          <Label htmlFor="signup-email" required>
            Email
          </Label>
          <Input
            id="signup-email"
            type="email"
            autoComplete="email"
            required
            data-testid="signup-email"
            value={email}
            onChange={(event) => setEmail(event.target.value)}
          />
        </div>
        <div className="space-y-2">
          <Label htmlFor="signup-name">Name</Label>
          <Input
            id="signup-name"
            autoComplete="name"
            data-testid="signup-name"
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </div>
        <div className="space-y-2">
          <Label htmlFor="signup-password" required>
            Password
          </Label>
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
            <p
              id="signup-password-hint"
              className="text-muted-foreground text-xs"
              data-testid="signup-password-hint"
            >
              {hint}
            </p>
          )}
        </div>
        <Button
          type="submit"
          className="w-full"
          data-testid="signup-submit"
          disabled={busy || email === '' || password === ''}
        >
          {busy ? 'Creating…' : 'Create the account'}
        </Button>
      </form>
      <p className="text-center text-muted-foreground text-sm">
        Already have one?{' '}
        <Link className="underline" data-testid="signup-login" to={loginHref}>
          Sign in
        </Link>
      </p>
    </AuthCard>
  );
}
