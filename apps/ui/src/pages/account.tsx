import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import {
  AppWindowIcon,
  BadgeCheckIcon,
  ChevronRightIcon,
  CircleCheckIcon,
  KeyRoundIcon,
  KeySquareIcon,
  LogOutIcon,
  MailIcon,
  MonitorIcon,
  MonitorSmartphoneIcon,
  ShieldIcon,
} from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { CardContent, CardFooter } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { ConfirmDialog } from '@/panel/confirm';
import { Page, PageHeader, SectionCard } from '@/panel/page';
import { SummaryTile } from '@/panel/presentation';
import { LoadingState } from '@/panel/states';
import { FormError } from '../components/auth-card';
import { useAuth } from '../auth/auth-context';
import { keyCounts } from '../auth/key-status';
import { PasswordInput, UsernameField } from '../auth/password-input';
import { AccessKeysCard, ConnectedApplicationsCard, ListRow } from './account-connections';
import { ConnectedAccountsCard } from './account-connected-accounts';
import {
  LoginRefusal,
  changePassword,
  explainFailure,
  loadLoginOptions,
  passwordHint,
  signOutEverywhere,
} from '../auth/login-api';
import type { SessionState } from '../auth/session';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): account-1 — the page header, the section nav (aria-current on the section in view), the summary tiles, section cards of list rows, and on a phone the bordered section list ending with Sign out; settings-9 — the Password card, collapsed with "Change password" in CardAction and opened to one column with a ghost Cancel and a primary action, and the Sessions card; settings-8 — the access keys (account-connections.tsx); dialog-1 — the destructive confirmation before signing out everywhere.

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

const PASSWORD_FORM = 'account-password-form';

/**
 * settings-9's Password card: closed, it is a head with "Change password" as
 * its action; open, one column of fields with a ghost Cancel and the primary
 * action in the footer. The new password is typed twice here — there is no
 * reset link to fall back on from inside a session — and once changed, the
 * card closes and says what happened to every other session.
 */
function PasswordCard({ minLength, email }: { minLength: number | null; email: string | null }): ReactElement {
  const [open, setOpen] = useState(false);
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

  const errorOn = (field: PasswordField): string | null => (error?.field === field ? error.message : null);
  const currentError = errorOn('current');
  const nextError = errorOn('next');
  const formError = error?.field === null ? error.message : null;

  const close = () => {
    setOpen(false);
    // Neither password outlives the form it was typed into.
    setCurrent('');
    setNext('');
    setRepeat('');
    setError(null);
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!ready) return;
    setError(null);
    setBusy(true);
    try {
      await changePassword({ currentPassword: current, newPassword: next });
      close();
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
    <SectionCard
      id="password"
      title="Password"
      flush={open}
      description={
        notice ? (
          <span role="status" className="flex items-center gap-2 text-success" data-testid="account-notice">
            <CircleCheckIcon aria-hidden="true" className="size-4 shrink-0" />
            {notice}
          </span>
        ) : (
          'Changing it signs this account out everywhere else.'
        )
      }
      action={
        open ? undefined : (
          <Button
            variant="outline"
            data-testid="account-change-password"
            onClick={() => {
              setNotice('');
              setOpen(true);
            }}
          >
            Change password
          </Button>
        )
      }
    >
      {open ? (
        <>
          <CardContent className="pt-4">
            <form id={PASSWORD_FORM} onSubmit={(event) => void submit(event)} noValidate>
              {email ? <UsernameField id="account-username" value={email} visible={false} /> : null}
              <FieldGroup className="max-w-md">
                <Field data-invalid={currentError ? true : undefined}>
                  <FieldLabel htmlFor="account-current-password">Current password</FieldLabel>
                  <PasswordInput
                    id="account-current-password"
                    autoComplete="current-password"
                    autoFocus
                    aria-invalid={currentError ? true : undefined}
                    aria-describedby={currentError ? 'account-current-password-error' : undefined}
                    data-testid="account-current-password"
                    value={current}
                    onChange={(event) => edit('current', setCurrent)(event.target.value)}
                  />
                  {currentError ? (
                    <FieldError id="account-current-password-error" data-testid="account-current-password-error">
                      {currentError}
                    </FieldError>
                  ) : null}
                </Field>
                <Field data-invalid={nextError ? true : undefined}>
                  <FieldLabel htmlFor="account-new-password">New password</FieldLabel>
                  <PasswordInput
                    id="account-new-password"
                    autoComplete="new-password"
                    aria-invalid={nextError ? true : undefined}
                    aria-describedby={
                      [hint ? 'account-new-password-hint' : '', nextError ? 'account-new-password-error' : '']
                        .filter(Boolean)
                        .join(' ') || undefined
                    }
                    data-testid="account-new-password"
                    value={next}
                    onChange={(event) => edit('next', setNext)(event.target.value)}
                  />
                  {hint ? <FieldDescription id="account-new-password-hint">{hint}</FieldDescription> : null}
                  {nextError ? (
                    <FieldError id="account-new-password-error" data-testid="account-new-password-error">
                      {nextError}
                    </FieldError>
                  ) : null}
                </Field>
                <Field data-invalid={mismatch ? true : undefined}>
                  <FieldLabel htmlFor="account-repeat-password">Confirm new password</FieldLabel>
                  <PasswordInput
                    id="account-repeat-password"
                    autoComplete="new-password"
                    aria-invalid={mismatch ? true : undefined}
                    aria-describedby={mismatch ? 'account-mismatch' : undefined}
                    data-testid="account-repeat-password"
                    value={repeat}
                    onChange={(event) => edit('repeat', setRepeat)(event.target.value)}
                  />
                  {mismatch ? (
                    <FieldError id="account-mismatch" data-testid="account-mismatch">
                      The passwords do not match.
                    </FieldError>
                  ) : null}
                </Field>
                <FormError testId="account-password-error">{formError}</FormError>
              </FieldGroup>
            </form>
          </CardContent>
          <CardFooter className="mt-4 justify-end gap-2">
            <Button type="button" variant="ghost" onClick={close} disabled={busy} data-testid="account-cancel-password">
              Cancel
            </Button>
            <Button type="submit" form={PASSWORD_FORM} disabled={busy || !ready} data-testid="account-save-password">
              {busy && <Spinner data-icon="inline-start" />}
              {busy ? 'Changing…' : 'Change password'}
            </Button>
          </CardFooter>
        </>
      ) : undefined}
    </SectionCard>
  );
}

/** "2 connected applications"; `null` (not known) is said without a number. */
function counted(count: number | null, one: string, many: string, unknown: string): string | null {
  if (count === null) return unknown;
  if (count === 0) return null;
  return count === 1 ? `1 ${one}` : `${count} ${many}`;
}

/** "a, b and c". */
function listed(parts: string[]): string {
  return parts.length <= 1 ? (parts[0] ?? '') : `${parts.slice(0, -1).join(', ')} and ${parts.at(-1)}`;
}

/**
 * settings-9's Sessions card: this browser, and ending every session of the
 * account wherever it is held.
 *
 * Signing out forgets this browser's cookie. Signing out everywhere is for the
 * other case — a laptop left somewhere, an application connected and
 * regretted — and for somebody with no password to change, who has no other
 * way to do it. The engine moves forward the moment the account's sessions are
 * valid from, so every browser, every connected application and every access
 * key has to sign in, be allowed or be issued again; this browser goes with
 * them, which is why it ends on the sign-in screen. It cannot be taken back,
 * so it is asked first, naming what ends with the counts the cards above have
 * already read.
 */
function SessionsCard({
  email,
  applications,
  keys,
}: {
  email: string | null;
  applications: number | null;
  keys: number | null;
}): ReactElement {
  const auth = useAuth();
  const [confirming, setConfirming] = useState(false);

  const ends = listed(
    [
      'this browser',
      'every other browser',
      counted(applications, 'connected application', 'connected applications', 'every application you allowed to act as you'),
      counted(keys, 'access key', 'access keys', 'every access key'),
    ].filter((part): part is string => part !== null),
  );

  const end = async () => {
    try {
      await signOutEverywhere();
    } catch (cause: unknown) {
      throw new Error(explainFailure(cause, HERE));
    }
    // The engine has already ended this session; leave the way signing out
    // always leaves, so whatever the shell cached goes with it.
    auth.signOut();
  };

  const open = () => setConfirming(true);

  return (
    <SectionCard
      id="sessions"
      flush
      title="Sessions"
      description="Where this account is signed in, and how to end it everywhere at once."
      action={
        <Button variant="outline" size="sm" className="max-sm:hidden" onClick={open} data-testid="account-sign-out-everywhere">
          Sign out everywhere
        </Button>
      }
    >
      <ul className="divide-y">
        <ListRow
          icon={MonitorIcon}
          title="This browser"
          badge={<Badge variant="secondary">Signed in now</Badge>}
          meta={email ? `As ${email}. Signing out ends this session and nothing else.` : 'Signing out ends this session and nothing else.'}
        />
        <li className="px-4 py-3 sm:hidden">
          <Button variant="outline" className="w-full" onClick={open} data-testid="account-sign-out-everywhere-phone">
            Sign out everywhere
          </Button>
        </li>
      </ul>
      <ConfirmDialog
        open={confirming}
        onOpenChange={setConfirming}
        icon={LogOutIcon}
        title="Sign out everywhere?"
        description={`This ends every session of this account: ${ends}. Each has to sign in, be allowed or be issued again.`}
        actionLabel="Sign out everywhere"
        pendingLabel="Signing out…"
        onConfirm={end}
        testId="account-everywhere"
      />
    </SectionCard>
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
const OWN_ACCOUNT_ONLY = new Set<string>(['password', 'applications', 'keys', 'sessions']);

/**
 * The section in view: the one the address names (`#keys`), then — where the
 * browser can say — the first one on screen as the page scrolls.
 */
function useSectionInView(ids: readonly string[]): [string, (id: string) => void] {
  const key = ids.join(' ');
  const fromHash = (): string => {
    const named = window.location.hash.slice(1);
    return ids.includes(named) ? named : (ids[0] ?? '');
  };
  const [picked, setActive] = useState<string>(fromHash);
  // The sections arrive with the session; until one is picked, the address or the first one is.
  const active = ids.includes(picked) ? picked : fromHash();

  useEffect(() => {
    const list = key.split(' ');
    const onHash = () => {
      const named = window.location.hash.slice(1);
      if (list.includes(named)) setActive(named);
    };
    window.addEventListener('hashchange', onHash);
    // An address that changed between the render and this listener — the
    // sections arrive with the session — is read now, not missed.
    onHash();
    let observer: IntersectionObserver | undefined;
    if (typeof IntersectionObserver !== 'undefined') {
      const visible = new Map<string, boolean>();
      observer = new IntersectionObserver(
        (entries) => {
          for (const entry of entries) visible.set(entry.target.id, entry.isIntersecting);
          const first = list.find((id) => visible.get(id));
          if (first) setActive(first);
        },
        // The top of the window is where a section is read; the rest is still to come.
        { rootMargin: '0px 0px -60% 0px' },
      );
      for (const id of list) {
        const element = document.getElementById(id);
        if (element) observer.observe(element);
      }
    }
    return () => {
      window.removeEventListener('hashchange', onHash);
      observer?.disconnect();
    };
  }, [key]);

  return [active, setActive];
}

/** account-1's section navigation, on a wide screen. */
function AccountNav({
  sections,
  active,
  onPick,
}: {
  sections: (typeof SECTIONS)[number][];
  active: string;
  onPick: (id: string) => void;
}): ReactElement {
  return (
    <nav aria-label="Account sections" className="max-lg:hidden">
      <ul className="sticky top-6 flex flex-col gap-0.5">
        {sections.map(({ id, label, icon: Icon }) => (
          <li key={id}>
            <a
              href={`#${id}`}
              aria-current={id === active ? 'location' : undefined}
              onClick={() => onPick(id)}
              className={cn(
                'flex h-9 items-center gap-2.5 rounded-lg px-2.5 text-sm transition-colors outline-none focus-visible:ring-3 focus-visible:ring-ring/50',
                id === active
                  ? 'bg-muted font-medium text-foreground'
                  : 'text-muted-foreground hover:bg-muted/60 hover:text-foreground',
              )}
            >
              <Icon className="size-4 shrink-0" aria-hidden="true" />
              {label}
            </a>
          </li>
        ))}
      </ul>
    </nav>
  );
}

/**
 * account-1's list of the sections below `lg`, where the side navigation is
 * hidden: a bordered list ending with Sign out — the page's one Sign out on a
 * screen that narrow.
 */
function AccountPhoneNav({
  sections,
  active,
  onPick,
  onSignOut,
}: {
  sections: (typeof SECTIONS)[number][];
  active: string;
  onPick: (id: string) => void;
  onSignOut: () => void;
}): ReactElement {
  return (
    <nav aria-labelledby="account-phone-nav" className="flex flex-col gap-3 lg:hidden">
      <h2 id="account-phone-nav" className="mb-0 heading-xs">
        Account
      </h2>
      <ul className="divide-y overflow-hidden rounded-xl border bg-card">
        {sections.map(({ id, label, icon: Icon }) => (
          <li key={id}>
            <a
              href={`#${id}`}
              aria-current={id === active ? 'location' : undefined}
              onClick={() => onPick(id)}
              className="flex h-12 items-center gap-3 px-4 text-sm text-foreground outline-none focus-visible:bg-muted aria-[current=location]:font-medium"
            >
              <Icon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
              <span className="flex-1">{label}</span>
              <ChevronRightIcon className="size-4 text-muted-foreground" aria-hidden="true" />
            </a>
          </li>
        ))}
        <li>
          <button
            type="button"
            onClick={onSignOut}
            data-testid="account-sign-out-phone"
            className="flex h-12 w-full items-center gap-3 px-4 text-sm text-foreground outline-none focus-visible:bg-muted"
          >
            <LogOutIcon className="size-4 shrink-0 text-muted-foreground" aria-hidden="true" />
            Sign out
          </button>
        </li>
      </ul>
    </nav>
  );
}

export function AccountScreen(): ReactElement {
  const auth = useAuth();
  const [session, setSession] = useState<SessionState | undefined>();
  const [minLength, setMinLength] = useState<number | null>(null);
  // What the cards below have read, for the sentence before signing out everywhere.
  const [applications, setApplications] = useState<number | null>(null);
  const [keys, setKeys] = useState<number | null>(null);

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

  const user = session?.user;
  // Only an account this deployment keeps has a password, connections, keys and sessions to end.
  const ownAccount = Boolean(user);
  const sections = SECTIONS.filter((s) => !OWN_ACCOUNT_ONLY.has(s.id) || ownAccount);
  const [active, setActive] = useSectionInView(session ? sections.map((s) => s.id) : []);

  if (!session) {
    return <LoadingState />;
  }

  const method = !user ? 'Another issuer' : user.password ? 'Password' : 'Single sign-on';
  const signOut = () => auth.signOut();

  return (
    <Page className="gap-8 md:gap-10" testId="account">
      <PageHeader
        title="Your account"
        description="Who you are signed in as, your password, and where you are signed in."
        actions={
          <Button variant="outline" className="max-lg:hidden" data-testid="account-sign-out" onClick={signOut}>
            <LogOutIcon data-icon="inline-start" />
            Sign out
          </Button>
        }
      />

      <div className="grid gap-8 lg:grid-cols-[13rem_minmax(0,1fr)] lg:gap-10">
        <AccountNav sections={sections} active={active} onPick={setActive} />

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
              <PasswordCard minLength={minLength} email={user.email} />
            ) : (
              <SectionCard
                id="password"
                title="Password"
                description={
                  <span data-testid="account-no-password">
                    This account signs in through a provider and has no password here. To change how
                    you sign in, change it at the provider.
                  </span>
                }
              />
            )
          ) : null}

          {user ? <ConnectedApplicationsCard onLoaded={(rows) => setApplications(rows ? rows.length : null)} /> : null}
          {user ? <ConnectedAccountsCard /> : null}
          {user ? <AccessKeysCard onLoaded={(rows) => setKeys(rows ? keyCounts(rows).active : null)} /> : null}
          {user ? <SessionsCard email={user.email} applications={applications} keys={keys} /> : null}
        </div>
      </div>

      <AccountPhoneNav sections={sections} active={active} onPick={setActive} onSignOut={signOut} />
    </Page>
  );
}
