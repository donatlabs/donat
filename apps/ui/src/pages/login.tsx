import { useState, type FormEvent, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { DoorClosedIcon } from 'lucide-react';
import { Button, buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { Field, FieldError, FieldGroup, FieldLabel, FieldSeparator } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { TextLink } from '@/panel/link';
import { AuthCard, AuthOutcome, FormError } from '../components/auth-card';
import {
  LoginRefusal,
  explain,
  explainFailure,
  passwordLogin,
  safeRedirect,
  ssoLoginUrl,
} from '../auth/login-api';
import { OfferFallback, useLoginOptions } from '../auth/login-options';
import { PasswordInput } from '../auth/password-input';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): sign-in-1's form column, through AuthCard; sign-in-11's field-level refusal and touch targets (Input h-10, Button lg).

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
  // A wrong address or password is said under the password, beside
  // `aria-invalid`: it is the field somebody retypes.
  const [passwordError, setPasswordError] = useState('');

  if (offer.kind !== 'ready') return <OfferFallback offer={offer} retry={retry} title="Sign in" />;
  const { options } = offer;
  // Registering needs a password to register with; an engine that takes none
  // has no route for it, whatever else it says.
  const signup = options.signup && options.password;

  if (!options.password && options.sso.length === 0) {
    // Nowhere to send anybody: the deployment has to name a way in first.
    return (
      <AuthOutcome
        icon={DoorClosedIcon}
        title="No way to sign in yet"
        testId="login-nothing"
        description="This deployment has switched the password login off and names no single sign-on provider, so there is no way to sign in to it yet."
      />
    );
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setPasswordError('');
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
      if (cause instanceof LoginRefusal && cause.code === 'invalid_credentials') {
        setPasswordError(explainFailure(cause));
      } else {
        setError(explainFailure(cause));
      }
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title="Sign in"
      description="Continue to this deployment's panel."
      testId="login"
      footer={
        signup ? (
          <p>
            No account yet?{' '}
            <TextLink
              data-testid="login-signup"
              to={from === '/' ? '/signup' : `/signup?redirect=${encodeURIComponent(from)}`}
            >
              Create one
            </TextLink>
          </p>
        ) : null
      }
    >
      {options.password ? (
        <form onSubmit={submit} noValidate className="flex flex-col gap-4">
          <FieldGroup className="gap-4">
            <Field>
              <FieldLabel htmlFor="login-email">Email</FieldLabel>
              <Input
                id="login-email"
                type="email"
                autoComplete="email"
                autoFocus
                required
                className="h-10"
                data-testid="login-email"
                value={email}
                onChange={(event) => setEmail(event.target.value)}
              />
            </Field>
            <Field data-invalid={passwordError ? true : undefined}>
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
              <PasswordInput
                id="login-password"
                autoComplete="current-password"
                required
                className="h-10"
                aria-invalid={passwordError ? true : undefined}
                aria-describedby={passwordError ? 'login-password-error' : undefined}
                data-testid="login-password"
                value={password}
                onChange={(event) => {
                  setPassword(event.target.value);
                  setPasswordError('');
                }}
              />
              {passwordError ? (
                <FieldError id="login-password-error" data-testid="login-password-error">
                  {passwordError}
                </FieldError>
              ) : null}
            </Field>
          </FieldGroup>
          <FormError testId="login-error">{error}</FormError>
          <Button
            type="submit"
            size="lg"
            className="w-full"
            data-testid="login-submit"
            disabled={busy || email === '' || password === ''}
          >
            {busy && <Spinner data-icon="inline-start" />}
            {busy ? 'Signing in…' : 'Sign in'}
          </Button>
        </form>
      ) : (
        // No form to put it above: a refused single sign-on is said above its buttons.
        <FormError testId="login-error">{error}</FormError>
      )}

      {options.password && options.sso.length > 0 && <FieldSeparator>or</FieldSeparator>}

      {options.sso.map((provider) => (
        // A link, because single sign-on is the browser's journey: the engine
        // answers this address by sending it to the provider. A plain `<a>` —
        // not the router's link, not Base UI's Button rendered as one — so it
        // is announced as a link and followed as a whole navigation.
        <a
          key={provider.id}
          href={ssoLoginUrl(provider.id, from)}
          className={cn(buttonVariants({ variant: 'outline', size: 'lg' }), 'w-full')}
          data-testid={`login-sso-${provider.id}`}
        >
          Continue with {provider.name}
        </a>
      ))}
    </AuthCard>
  );
}
