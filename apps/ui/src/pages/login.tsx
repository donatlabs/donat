import { useState, type FormEvent, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { Button, Input, Label } from '@refinest/ui-shadcn';
import { AuthCard, FormError } from '../components/auth-card';
import {
  explain,
  explainFailure,
  passwordLogin,
  safeRedirect,
  ssoLoginUrl,
} from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';

/**
 * Sign-in.
 *
 * The engine keeps its own users and decides how they get in; this screen asks
 * it (`/auth/providers`) and offers exactly that — a password form, a button
 * per single sign-on provider, or both — rather than assuming any of it at
 * build time. One build therefore serves a deployment that signs people in
 * with Google and one that only takes passwords.
 *
 * Nothing here holds a credential. A password lives in this component's state
 * until it is posted and the engine answers with an `HttpOnly` cookie; single
 * sign-on never passes through this code at all — the button is a link, and
 * the browser comes back already signed in, or with `?error=` saying why not.
 */

export default function LoginPage(): ReactElement {
  const location = useLocation();
  const query = new URLSearchParams(location.search);
  // Where to go afterwards. It arrives in a URL anybody can write, so only a
  // path on this origin survives; see `safeRedirect`.
  const from = safeRedirect(
    (location.state as { from?: string } | null)?.from ?? query.get('redirect'),
  );
  // A refused single sign-on comes back here as `?error=<code>`.
  const refused = query.get('error');

  const { offer, retry } = useLoginOptions();
  const [email, setEmail] = useState('');
  const [password, setPassword] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(refused ? explain(refused) : '');

  if (offer.kind !== 'ready') return <OfferFallback offer={offer} retry={retry} />;
  const { options } = offer;
  // Registering needs a password to register with; an engine that takes none
  // has no route for it, whatever else it says.
  const signup = options.signup && options.password;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      await passwordLogin({ email, password });
      // The whole page, not a route change: the shell and everything it
      // cached belong to whoever was — or was not — signed in before.
      window.location.assign(from);
    } catch (cause: unknown) {
      setPassword('');
      setError(explainFailure(cause));
      setBusy(false);
    }
  };

  return (
    <AuthCard title="Sign in" description="Continue to this deployment's panel." testId="login">
      <FormError testId="login-error">{error}</FormError>

      {options.password && (
        <form onSubmit={submit} noValidate className="space-y-4">
          <div className="space-y-2">
            <Label htmlFor="login-email" required>
              Email
            </Label>
            <Input
              id="login-email"
              type="email"
              autoComplete="email"
              required
              data-testid="login-email"
              value={email}
              onChange={(event) => setEmail(event.target.value)}
            />
          </div>
          <div className="space-y-2">
            <div className="flex items-baseline justify-between">
              <Label htmlFor="login-password" required>
                Password
              </Label>
              {options.recovery && (
                <Link
                  className="text-muted-foreground text-xs underline"
                  data-testid="login-recover"
                  to="/recover"
                >
                  Forgot your password?
                </Link>
              )}
            </div>
            <Input
              id="login-password"
              type="password"
              autoComplete="current-password"
              required
              data-testid="login-password"
              value={password}
              onChange={(event) => setPassword(event.target.value)}
            />
          </div>
          <Button
            type="submit"
            className="w-full"
            data-testid="login-submit"
            disabled={busy || email === '' || password === ''}
          >
            {busy ? 'Signing in…' : 'Sign in'}
          </Button>
        </form>
      )}

      {options.password && options.sso.length > 0 && (
        <p className="text-center text-muted-foreground text-xs">or</p>
      )}

      {options.sso.map((provider) => (
        // A link, because single sign-on is the browser's journey: the engine
        // answers this address by sending it to the provider.
        <Button
          key={provider.id}
          asChild
          variant="outline"
          className="w-full"
          data-testid={`login-sso-${provider.id}`}
        >
          <a href={ssoLoginUrl(provider.id, from)}>Continue with {provider.name}</a>
        </Button>
      ))}

      {!options.password && options.sso.length === 0 && (
        <p className="text-muted-foreground text-sm" data-testid="login-nothing">
          This deployment has switched the password login off and names no single sign-on
          provider, so there is no way to sign in to it yet.
        </p>
      )}

      {signup && (
        <p className="text-center text-muted-foreground text-sm">
          No account yet?{' '}
          <Link
            className="underline"
            data-testid="login-signup"
            to={from === '/' ? '/signup' : `/signup?redirect=${encodeURIComponent(from)}`}
          >
            Create one
          </Link>
        </p>
      )}
    </AuthCard>
  );
}
