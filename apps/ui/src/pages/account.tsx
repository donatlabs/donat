import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import {
  Badge,
  Button,
  Card,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
  Input,
  Label,
} from '@refinest/ui-shadcn';
import { useAuth } from '../auth/auth-context';
import {
  changePassword,
  explainFailure,
  loadLoginOptions,
  passwordHint,
  signOutEverywhere,
} from '../auth/login-api';
import type { SessionState } from '../auth/session';

/**
 * The signed-in person's own account.
 *
 * Inside the shell, because it is about a session and there is none to talk
 * about without one. It acts on the caller and on nobody else: the engine
 * takes no user id on `/auth/password` — the account is whichever one the
 * session cookie names — so nothing typed here can reach another person's.
 * Managing *other* people is the Users screen, which is an ordinary table
 * under an ordinary permission.
 *
 * What it offers follows what the engine says about the account. A password
 * can be changed only where there is one; somebody who signs in through a
 * provider is told that instead of being shown a form the engine would
 * refuse. And a session the engine did not issue — a token from another
 * issuer — names a role and no person, so there is no account here to show.
 */

/** On this screen the credential in question is always the current password. */
const HERE: Record<string, string> = {
  invalid_credentials: 'The current password is wrong.',
  not_signed_in: 'You are no longer signed in. Sign in again to change the password.',
};

function PasswordForm({ minLength }: { minLength: number | null }): ReactElement {
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [repeat, setRepeat] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');

  const hint = passwordHint(minLength);
  const mismatch = repeat !== '' && next !== repeat;
  const ready = current !== '' && next !== '' && next === repeat;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setNotice('');
    setBusy(true);
    try {
      await changePassword({ currentPassword: current, newPassword: next });
      setCurrent('');
      setNext('');
      setRepeat('');
      // The engine ended every session issued before the change and gave this
      // browser a new one, which is worth saying: it is why a phone signed in
      // to the same account has just been signed out.
      setNotice('The password is changed. Every other session of this account has ended.');
    } catch (cause: unknown) {
      setError(explainFailure(cause, HERE));
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} noValidate>
      <CardContent className="grid gap-4 sm:grid-cols-2">
        <div className="grid gap-2 sm:col-span-2">
          <Label htmlFor="account-current-password">Current password</Label>
          <Input
            id="account-current-password"
            type="password"
            autoComplete="current-password"
            data-testid="account-current-password"
            value={current}
            onChange={(event) => setCurrent(event.target.value)}
          />
        </div>
        <div className="grid gap-2">
          <Label htmlFor="account-new-password">New password</Label>
          <Input
            id="account-new-password"
            type="password"
            autoComplete="new-password"
            data-testid="account-new-password"
            value={next}
            onChange={(event) => setNext(event.target.value)}
          />
        </div>
        <div className="grid gap-2">
          <Label htmlFor="account-repeat-password">Again</Label>
          <Input
            id="account-repeat-password"
            type="password"
            autoComplete="new-password"
            data-testid="account-repeat-password"
            value={repeat}
            onChange={(event) => setRepeat(event.target.value)}
          />
        </div>
        {hint && <p className="text-muted-foreground text-sm sm:col-span-2">{hint}</p>}
        {/* Typed twice because a mistyped one is not recoverable from here:
            there is no reset link to fall back on. */}
        {mismatch && (
          <p className="text-destructive text-sm sm:col-span-2" data-testid="account-mismatch">
            Those two do not match.
          </p>
        )}
        {error && (
          <p
            role="alert"
            className="font-medium text-destructive text-sm sm:col-span-2"
            data-testid="account-error"
          >
            {error}
          </p>
        )}
        {notice && (
          <p
            role="status"
            className="text-emerald-600 text-sm sm:col-span-2"
            data-testid="account-notice"
          >
            {notice}
          </p>
        )}
      </CardContent>
      <CardFooter>
        <Button type="submit" disabled={busy || !ready} data-testid="account-save-password">
          {busy ? 'Changing…' : 'Change the password'}
        </Button>
      </CardFooter>
    </form>
  );
}

/**
 * Ending every session of the account, wherever it is held.
 *
 * Signing out forgets this browser's cookie. This is for the other case —
 * a laptop left somewhere, an application connected and regretted — and for
 * somebody with no password to change, who has no other way to do it. The
 * engine moves forward the moment the account's sessions are valid from, so
 * every browser and every connected application has to sign in again; this
 * browser goes with them, which is why it ends on the sign-in screen.
 */
function SignOutEverywhere(): ReactElement {
  const auth = useAuth();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  const end = async () => {
    setError('');
    setBusy(true);
    try {
      await signOutEverywhere();
      // The engine has already ended this session; leave the way signing out
      // always leaves, so whatever the shell cached goes with it.
      auth.signOut();
    } catch (cause: unknown) {
      setError(explainFailure(cause, HERE));
      setBusy(false);
    }
  };

  return (
    <Card>
      <CardHeader>
        <CardTitle>Sign out everywhere</CardTitle>
        <CardDescription>
          Ends every session of this account: other browsers, and every application you allowed
          to act as you. Each has to sign in, or be allowed, again.
        </CardDescription>
      </CardHeader>
      {error && (
        <CardContent>
          <p
            role="alert"
            className="font-medium text-destructive text-sm"
            data-testid="account-everywhere-error"
          >
            {error}
          </p>
        </CardContent>
      )}
      <CardFooter>
        <Button
          variant="destructive"
          disabled={busy}
          data-testid="account-sign-out-everywhere"
          onClick={end}
        >
          {busy ? 'Signing out…' : 'Sign out everywhere'}
        </Button>
      </CardFooter>
    </Card>
  );
}

export function AccountScreen(): ReactElement {
  const auth = useAuth();
  const [session, setSession] = useState<SessionState | undefined>();
  const [minLength, setMinLength] = useState<number | null>(null);

  useEffect(() => {
    let cancelled = false;
    void auth.session().then((answer) => {
      if (!cancelled) setSession(answer);
    });
    // Only for the sentence under the field. A deployment that cannot say is
    // not an error on this screen; the engine still enforces its minimum.
    loadLoginOptions()
      .then((options) => {
        if (!cancelled) setMinLength(options?.passwordMinLength ?? null);
      })
      .catch(() => undefined);
    return () => {
      cancelled = true;
    };
  }, [auth]);

  if (!session) {
    return <div className="p-6 text-muted-foreground">Loading…</div>;
  }

  const { user } = session;

  return (
    <div className="mx-auto w-full max-w-3xl space-y-6 p-6" data-testid="account">
      <div>
        <h1 className="font-semibold text-2xl">Your account</h1>
        {user ? (
          <>
            {user.name && <p data-testid="account-name">{user.name}</p>}
            <p className="text-muted-foreground text-sm" data-testid="account-email">
              {user.email ?? 'No email address on this account.'}
            </p>
          </>
        ) : (
          <p className="text-muted-foreground text-sm" data-testid="account-external">
            This session was not signed in by this deployment's own login: it carries a token
            issued somewhere else, so there is no account here to show or change.
          </p>
        )}
        {session.role && (
          <div className="mt-2">
            <Badge variant="secondary" data-testid="account-role">
              {session.role}
            </Badge>
          </div>
        )}
      </div>

      {user && (
        <Card>
          <CardHeader>
            <CardTitle>Password</CardTitle>
            <CardDescription>
              {user.password
                ? 'Changing it signs this account out everywhere else.'
                : 'This account signs in through a provider and has no password here.'}
            </CardDescription>
          </CardHeader>
          {user.password ? (
            <PasswordForm minLength={minLength} />
          ) : (
            <CardContent>
              <p className="text-muted-foreground text-sm" data-testid="account-no-password">
                To change how you sign in, change it at the provider you sign in with.
              </p>
            </CardContent>
          )}
        </Card>
      )}

      <Card>
        <CardHeader>
          <CardTitle>Sign out</CardTitle>
          <CardDescription>Ends this browser's session and nothing else.</CardDescription>
        </CardHeader>
        <CardFooter>
          <Button variant="outline" data-testid="account-sign-out" onClick={() => auth.signOut()}>
            Sign out
          </Button>
        </CardFooter>
      </Card>

      {/* Only an account this deployment keeps has sessions it can end. */}
      {user && <SignOutEverywhere />}
    </div>
  );
}
