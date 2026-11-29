import { useState, type FormEvent, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button, buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { Field, FieldGroup, FieldLabel, FieldSeparator } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { TextLink } from '@/panel/link';
import { AuthCard, FormError } from '../components/auth-card';
import {
  explain,
  explainFailure,
  passwordLogin,
  safeRedirect,
  ssoLoginUrl,
} from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-in block (sign-in-1), through AuthCard.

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
      const signed = await passwordLogin({ email, password });
      // The whole page, not a route change: the shell and everything it
      // cached belong to whoever was — or was not — signed in before. A
      // password somebody else knows is changed before anything else.
      window.location.assign(
        signed.passwordChangeRequired ? `/password?redirect=${encodeURIComponent(from)}` : from,
      );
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
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
          <FieldGroup className="gap-4">
            <Field>
              <FieldLabel htmlFor="login-email">Email</FieldLabel>
              <Input
                id="login-email"
                type="email"
                autoComplete="email"
                required
                data-testid="login-email"
                value={email}
                onChange={(event) => setEmail(event.target.value)}
              />
            </Field>
            <Field>
              <div className="flex items-center justify-between">
                <FieldLabel htmlFor="login-password">Password</FieldLabel>
                {options.recovery && (
                  <Link
                    className="text-sm text-muted-foreground underline underline-offset-4 hover:text-foreground"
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
            </Field>
          </FieldGroup>
          <Button
            type="submit"
            className="w-full"
            data-testid="login-submit"
            disabled={busy || email === '' || password === ''}
          >
            {busy && <Spinner data-icon="inline-start" />}
            {busy ? 'Signing in…' : 'Sign in'}
          </Button>
        </form>
      )}

      {options.password && options.sso.length > 0 && <FieldSeparator>or</FieldSeparator>}

      {options.sso.map((provider) => (
        // A link, because single sign-on is the browser's journey: the engine
        // answers this address by sending it to the provider. A plain `<a>`
        // styled as the outline button, not Base UI's Button rendered as one,
        // which would announce it as a button.
        <a
          key={provider.id}
          href={ssoLoginUrl(provider.id, from)}
          className={cn(buttonVariants({ variant: 'outline' }), 'w-full')}
          data-testid={`login-sso-${provider.id}`}
        >
          Continue with {provider.name}
        </a>
      ))}

      {!options.password && options.sso.length === 0 && (
        <Alert data-testid="login-nothing">
          <AlertDescription>
            This deployment has switched the password login off and names no single sign-on
            provider, so there is no way to sign in to it yet.
          </AlertDescription>
        </Alert>
      )}

      {signup && (
        <p className="text-center text-sm text-muted-foreground">
          No account yet?{' '}
          <TextLink
            data-testid="login-signup"
            to={from === '/' ? '/signup' : `/signup?redirect=${encodeURIComponent(from)}`}
          >
            Create one
          </TextLink>
        </p>
      )}
    </AuthCard>
  );
}
