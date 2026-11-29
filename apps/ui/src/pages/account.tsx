import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import {
  AppWindowIcon,
  BadgeCheckIcon,
  CircleCheckIcon,
  KeyRoundIcon,
  KeySquareIcon,
  LogOutIcon,
  MailIcon,
  MonitorSmartphoneIcon,
  ShieldIcon,
  type LucideIcon,
} from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from '@/components/ui/card';
import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { Page, PageHeader } from '@/panel/page';
import { SummaryTile } from '@/panel/presentation';
import { LoadingState } from '@/panel/states';
import { useAuth } from '../auth/auth-context';
import { AccessKeysCard, ConnectedApplicationsCard } from './account-connections';
import {
  LoginRefusal,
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

/** The field a refusal is about, when it is about one; `null` is the whole form. */
type PasswordField = 'current' | 'next' | 'repeat';

/**
 * Which field the engine's refusal points at. A wrong current password is the
 * current field's error and a too-short new one the new field's; anything else
 * (too many attempts, a session that ended) is about the request as a whole.
 */
function fieldOf(cause: unknown): PasswordField | null {
  if (!(cause instanceof LoginRefusal)) return null;
  if (cause.code === 'invalid_credentials') return 'current';
  if (['weak_password', 'breached_password', 'same_password'].includes(cause.code)) return 'next';
  return null;
}

type Refusal = { message: string; field: PasswordField | null };

function PasswordForm({ minLength }: { minLength: number | null }): ReactElement {
  const [current, setCurrent] = useState('');
  const [next, setNext] = useState('');
  const [repeat, setRepeat] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Refusal | null>(null);
  const [notice, setNotice] = useState('');

  const hint = passwordHint(minLength);
  const mismatch = repeat !== '' && next !== repeat;
  const ready = current !== '' && next !== '' && next === repeat;

  /**
   * A refusal answers the value that was sent. Once the field it was about —
   * or any field, for a refusal of the whole form — says something else, the
   * sentence no longer describes what is on screen, so it goes.
   */
  const edit = (field: PasswordField, set: (value: string) => void) => (value: string) => {
    set(value);
    setError((shown) => (shown && (shown.field === null || shown.field === field) ? null : shown));
  };

  const errorOn = (field: PasswordField): string | null =>
    error?.field === field ? error.message : null;
  const currentError = errorOn('current');
  const nextError = errorOn('next');
  const formError = error?.field === null ? error.message : null;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError(null);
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
      setError({ message: explainFailure(cause, HERE), field: fieldOf(cause) });
    } finally {
      setBusy(false);
    }
  };

  return (
    <form onSubmit={submit} noValidate>
      <Card id="password" className="scroll-mt-6">
        <SectionHeader title="Password" description="Changing it signs this account out everywhere else." />
        <CardContent className="pt-6">
          <FieldGroup className="grid gap-6 sm:grid-cols-2">
            <Field className="sm:col-span-2" data-invalid={currentError ? true : undefined}>
              <FieldLabel htmlFor="account-current-password">Current password</FieldLabel>
              <Input
                id="account-current-password"
                type="password"
                autoComplete="current-password"
                aria-invalid={currentError ? true : undefined}
                data-testid="account-current-password"
                value={current}
                onChange={(event) => edit('current', setCurrent)(event.target.value)}
              />
              {currentError && <FieldError data-testid="account-error">{currentError}</FieldError>}
            </Field>
            <Field data-invalid={nextError ? true : undefined}>
              <FieldLabel htmlFor="account-new-password">New password</FieldLabel>
              <Input
                id="account-new-password"
                type="password"
                autoComplete="new-password"
                aria-invalid={nextError ? true : undefined}
                aria-describedby={hint ? 'account-new-password-hint' : undefined}
                data-testid="account-new-password"
                value={next}
                onChange={(event) => edit('next', setNext)(event.target.value)}
              />
              {hint && (
                <FieldDescription id="account-new-password-hint">{hint}</FieldDescription>
              )}
              {nextError && <FieldError data-testid="account-error">{nextError}</FieldError>}
            </Field>
            <Field data-invalid={mismatch ? true : undefined}>
              <FieldLabel htmlFor="account-repeat-password">Again</FieldLabel>
              <Input
                id="account-repeat-password"
                type="password"
                autoComplete="new-password"
                aria-invalid={mismatch ? true : undefined}
                data-testid="account-repeat-password"
                value={repeat}
                onChange={(event) => edit('repeat', setRepeat)(event.target.value)}
              />
              {/* Typed twice because a mistyped one is not recoverable from here:
                  there is no reset link to fall back on. */}
              {mismatch && (
                <FieldError data-testid="account-mismatch">Those two do not match.</FieldError>
              )}
            </Field>
          </FieldGroup>
        </CardContent>
        <CardFooter className="flex-col items-stretch gap-3 border-t sm:flex-row sm:items-center sm:justify-between">
          <div className="min-w-0 flex-1">
            {formError && (
              <p
                role="alert"
                className="text-sm font-medium text-destructive"
                data-testid="account-error"
              >
                {formError}
              </p>
            )}
            {notice && (
              <p
                role="status"
                className="flex items-center gap-2 text-sm text-success"
                data-testid="account-notice"
              >
                <CircleCheckIcon aria-hidden="true" className="size-4 shrink-0" />
                {notice}
              </p>
            )}
          </div>
          <div className="flex justify-end">
            <Button type="submit" disabled={busy || !ready} data-testid="account-save-password">
              {busy && <Spinner data-icon="inline-start" />}
              {busy ? 'Changing…' : 'Change the password'}
            </Button>
          </div>
        </CardFooter>
      </Card>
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
    <SessionRow
      icon={MonitorSmartphoneIcon}
      title="Sign out everywhere"
      description="Ends every session of this account: other browsers, every application you allowed to act as you, and every access key. Each has to sign in, be allowed or be issued again."
      error={
        error ? (
          <p role="alert" className="text-sm font-medium text-destructive" data-testid="account-everywhere-error">
            {error}
          </p>
        ) : null
      }
      action={
        <Button
          variant="destructive"
          disabled={busy}
          data-testid="account-sign-out-everywhere"
          onClick={end}
          className="max-sm:w-full"
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Signing out…' : 'Sign out everywhere'}
        </Button>
      }
    />
  );
}

/**
 * The head of a section card, as the "Donat" account block (account-1) draws it: the
 * title and a muted line above a rule, an optional action to the right.
 */
function SectionHeader({
  title,
  description,
  action,
  className,
}: {
  title: string;
  description: string;
  action?: ReactElement;
  className?: string;
}): ReactElement {
  return (
    <CardHeader className={cn('border-b', className)}>
      <CardTitle>
        <h2>{title}</h2>
      </CardTitle>
      <CardDescription>{description}</CardDescription>
      {action ? <CardAction>{action}</CardAction> : null}
    </CardHeader>
  );
}

/** One row of the sessions list: what it ends, and the button that ends it. */
function SessionRow({
  icon: Icon,
  title,
  description,
  action,
  error,
}: {
  icon: LucideIcon;
  title: string;
  description: string;
  action: ReactElement;
  error?: ReactElement | null;
}): ReactElement {
  return (
    <li className="flex flex-wrap items-center gap-4 px-6 py-4 sm:flex-nowrap">
      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground">
        <Icon className="size-4" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <p className="text-sm font-medium text-foreground">{title}</p>
        <p className="text-sm text-pretty text-muted-foreground">{description}</p>
        {error}
      </div>
      {action}
    </li>
  );
}

const SECTIONS = [
  { id: 'profile', label: 'Profile', icon: BadgeCheckIcon },
  { id: 'password', label: 'Password', icon: KeyRoundIcon },
  { id: 'applications', label: 'Applications', icon: AppWindowIcon },
  { id: 'keys', label: 'Access keys', icon: KeySquareIcon },
  { id: 'sessions', label: 'Sessions', icon: MonitorSmartphoneIcon },
] as const;

/** Sections only an account this deployment keeps has. */
const OWN_ACCOUNT_ONLY = new Set(['password', 'applications', 'keys']);

/** The account block's section navigation, on a wide screen. */
function AccountNav({ hasPassword }: { hasPassword: boolean }): ReactElement {
  return (
    <nav aria-label="Account sections" className="max-lg:hidden">
      <ul className="flex flex-col gap-0.5">
        {SECTIONS.filter((s) => !OWN_ACCOUNT_ONLY.has(s.id) || hasPassword).map(({ id, label, icon: Icon }, index) => (
          <li key={id}>
            <a
              href={`#${id}`}
              className={cn(
                'flex h-9 items-center gap-2.5 rounded-lg px-2.5 text-sm transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
                index === 0
                  ? 'bg-muted font-medium text-foreground'
                  : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
              )}
            >
              <Icon className="size-4 shrink-0" />
              {label}
            </a>
          </li>
        ))}
      </ul>
    </nav>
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
    return <LoadingState />;
  }

  const { user } = session;

  const method = !user ? 'Another issuer' : user.password ? 'Password' : 'Single sign-on';

  return (
    <Page className="max-w-6xl gap-8 md:gap-10" testId="account">
      <PageHeader
        title="Your account"
        description="Who you are signed in as, your password, and where you are signed in."
        actions={
          <Button variant="outline" data-testid="account-sign-out" onClick={() => auth.signOut()}>
            <LogOutIcon data-icon="inline-start" />
            Sign out
          </Button>
        }
      />

      <div className="grid gap-8 lg:grid-cols-[13rem_minmax(0,1fr)] lg:gap-10">
        <AccountNav hasPassword={Boolean(user)} />

        <div className="flex min-w-0 flex-col gap-6">
          <div id="profile" className="grid scroll-mt-6 gap-4 md:grid-cols-3">
            <SummaryTile
              icon={MailIcon}
              title="Signed in as"
              detail={user?.name ? 'The address this account signs in with.' : 'This account has no name set.'}
            >
              {user ? (
                <span className="flex min-w-0 flex-col">
                  {user.name ? (
                    <span className="truncate" data-testid="account-name">
                      {user.name}
                    </span>
                  ) : null}
                  <span
                    className={user.name ? 'truncate text-sm font-normal text-muted-foreground' : 'truncate'}
                    data-testid="account-email"
                  >
                    {user.email ?? 'No email address on this account.'}
                  </span>
                </span>
              ) : (
                'Engine session'
              )}
            </SummaryTile>
            <SummaryTile icon={ShieldIcon} title="Role" detail="Everything this panel can do is what this role was granted.">
              {session.role ? (
                <Badge variant="secondary" data-testid="account-role">
                  {session.role}
                </Badge>
              ) : (
                '—'
              )}
            </SummaryTile>
            <SummaryTile
              icon={KeyRoundIcon}
              title="Signs in with"
              detail={
                !user
                  ? 'A token from another issuer; nothing to change here.'
                  : user.password
                    ? 'A password kept by this deployment.'
                    : 'A provider; change it there.'
              }
            >
              {method}
            </SummaryTile>
          </div>

          {user ? null : (
            <Alert>
              <AlertDescription data-testid="account-external">
                This session was not signed in by this deployment's own login: it carries a token
                issued somewhere else, so there is no account here to show or change.
              </AlertDescription>
            </Alert>
          )}

          {user ? (
            user.password ? (
              <PasswordForm minLength={minLength} />
            ) : (
              <Card id="password" className="scroll-mt-6">
                <SectionHeader
                  title="Password"
                  description="This account signs in through a provider and has no password here."
                />
                <CardContent className="pt-6">
                  <p className="text-sm text-muted-foreground" data-testid="account-no-password">
                    To change how you sign in, change it at the provider you sign in with.
                  </p>
                </CardContent>
              </Card>
            )
          ) : null}

          {/* Only an account this deployment keeps connects applications and issues keys. */}
          {user ? <ConnectedApplicationsCard /> : null}
          {user ? <AccessKeysCard /> : null}

          <Card id="sessions" className="scroll-mt-6 gap-0 py-0">
            <SectionHeader
              className="py-4 [.border-b]:pb-4"
              title="Sessions"
              description="Where this account is signed in, and how to end it."
            />
            <ul className="divide-y">
              <SessionRow
                icon={LogOutIcon}
                title="This browser"
                description="Signed in now. Signing out ends this session and nothing else."
                action={
                  <Button variant="outline" onClick={() => auth.signOut()} className="max-sm:w-full">
                    Sign out
                  </Button>
                }
              />
              {/* Only an account this deployment keeps has sessions it can end. */}
              {user ? <SignOutEverywhere /> : null}
            </ul>
          </Card>
        </div>
      </div>
    </Page>
  );
}
