import { useCallback, useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { AppWindowIcon, CopyIcon, KeyRoundIcon, PlusIcon, RefreshCwIcon } from 'lucide-react';
import { Alert, AlertDescription, AlertTitle } from '@/components/ui/alert';
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Field, FieldDescription, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Skeleton } from '@/components/ui/skeleton';
import { Spinner } from '@/components/ui/spinner';
import {
  DEFAULT_KEY_DAYS,
  KEY_LIFETIMES,
  ROTATION_GRACE,
  createKey,
  endApplication,
  listApplications,
  listKeys,
  revokeKey,
  rotateKey,
  type AccessKey,
  type ConnectedApplication,
  type IssuedKey,
} from '../auth/account-api';
import { LoginRefusal, explainFailure } from '../auth/login-api';
import { notify } from '../panel/notify';
import { SectionCard } from '../panel/page';
import { StatusBadge } from '../panel/presentation';
import { formatDateTime } from '../panel/resource-meta';

/**
 * The account's connections beyond this browser, as two section cards of the
 * account block (account-1): the applications the person let act as them, and
 * the access keys they issued for programs. Each row says what it is and when
 * it was last used, with the one button that ends it.
 */

/** A row of a section card's list: the account block's list row. */
function Row({
  icon: Icon,
  title,
  meta,
  badge,
  actions,
  testId,
}: {
  icon: typeof KeyRoundIcon;
  title: string;
  meta: string;
  badge?: ReactElement | null;
  actions: ReactElement;
  testId?: string;
}): ReactElement {
  return (
    <li className="flex flex-wrap items-center gap-4 px-6 py-4 sm:flex-nowrap" data-testid={testId}>
      <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground">
        <Icon className="size-4" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <p className="flex flex-wrap items-center gap-2 text-sm font-medium text-foreground">
          <span className="break-all">{title}</span>
          {badge}
        </p>
        <p className="text-sm text-pretty text-muted-foreground">{meta}</p>
      </div>
      <div className="flex gap-2 max-sm:w-full">{actions}</div>
    </li>
  );
}

function Empty({ children }: { children: string }): ReactElement {
  return <p className="px-6 py-5 text-sm text-muted-foreground">{children}</p>;
}

function Loading(): ReactElement {
  return (
    <div className="px-6 py-5">
      <Skeleton className="h-10 w-full" />
    </div>
  );
}

/** Whether `used` is meaningfully later than `since` (more than a minute). */
function usedSince(since: string | null, used: string | null): boolean {
  if (!used) return false;
  if (!since) return true;
  return new Date(used).getTime() - new Date(since).getTime() > 60_000;
}

/** A refusal that says the row is already gone (ended or revoked elsewhere). */
function alreadyGone(cause: unknown, code: string): boolean {
  return cause instanceof LoginRefusal && cause.code === code;
}

function lastUsed(at: string | null): string {
  return at ? `last used ${formatDateTime(at)}` : 'never used yet';
}

/* -------------------------------------------------------------- applications */

export function ConnectedApplicationsCard(): ReactElement {
  const [rows, setRows] = useState<ConnectedApplication[] | null>(null);
  const [error, setError] = useState('');
  const [ending, setEnding] = useState<ConnectedApplication | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setRows(await listApplications());
      setError('');
    } catch (cause: unknown) {
      setError(explainFailure(cause));
      setRows([]);
    }
  }, []);
  useEffect(() => {
    void load();
  }, [load]);

  const end = async () => {
    if (!ending) return;
    setBusy(true);
    try {
      await endApplication(ending.id);
      notify.success(`${ending.clientName} is no longer connected`);
      setEnding(null);
      await load();
    } catch (cause: unknown) {
      notify.error(explainFailure(cause));
      // Ended elsewhere already: the row on screen is what is out of date.
      if (alreadyGone(cause, 'application_not_found')) {
        setEnding(null);
        await load();
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <SectionCard
      id="applications"
      flush
      title="Connected applications"
      description="Applications you let act as you, such as an AI assistant. Ending one signs it out on its next request."
    >
      {error ? (
        <div className="px-6 py-4">
          <Alert variant="destructive">
            <AlertDescription data-testid="applications-error">{error}</AlertDescription>
          </Alert>
        </div>
      ) : rows === null ? (
        <Loading />
      ) : rows.length === 0 ? (
        <Empty>No application is connected. When you allow one, it is listed here.</Empty>
      ) : (
        <ul className="divide-y" data-testid="applications">
          {rows.map((app) => (
            <Row
              key={app.id}
              testId="application"
              icon={AppWindowIcon}
              title={app.clientName}
              meta={[
                app.redirectAddress ? `answers go to ${app.redirectAddress}` : null,
                app.connectedAt ? `connected ${formatDateTime(app.connectedAt)}` : null,
                // The engine starts `last_used_at` at the connection's own time.
                usedSince(app.connectedAt, app.lastUsedAt) ? lastUsed(app.lastUsedAt) : 'not used since',
              ]
                .filter(Boolean)
                .join(' · ')}
              actions={
                <Button variant="outline" className="max-sm:w-full" onClick={() => setEnding(app)}>
                  End
                </Button>
              }
            />
          ))}
        </ul>
      )}
      <AlertDialog open={ending !== null} onOpenChange={(open) => !open && !busy && setEnding(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>End the connection?</AlertDialogTitle>
            <AlertDialogDescription>
              <span className="block font-medium text-foreground break-words">{ending?.clientName}</span>
              It stops acting as you on its next request. To use it again you allow it again.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" disabled={busy} onClick={() => void end()} data-testid="application-end-confirm">
              {busy ? 'Ending…' : 'End it'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </SectionCard>
  );
}

/* ------------------------------------------------------------------ keys */

/** The value of a key just issued, said once, with the way to keep it. */
function IssuedValue({ issued, onDone }: { issued: IssuedKey; onDone: () => void }): ReactElement {
  const [copied, setCopied] = useState(false);
  return (
    <>
      <Alert>
        <KeyRoundIcon />
        <AlertTitle>Copy it now</AlertTitle>
        <AlertDescription>
          This is the only time the key is shown. Store it where the program reads its secrets; if it
          is lost, issue a new one.
        </AlertDescription>
      </Alert>
      <div className="flex items-stretch gap-2">
        <code
          className="min-w-0 flex-1 rounded-lg border bg-muted/50 px-3 py-2 font-mono text-xs break-all select-all"
          data-testid="key-value"
        >
          {issued.key}
        </code>
        <Button
          type="button"
          variant="outline"
          size="icon"
          aria-label="Copy the key"
          data-testid="key-copy"
          onClick={async () => {
            try {
              await navigator.clipboard.writeText(issued.key);
              setCopied(true);
            } catch {
              notify.info('Select the key and copy it');
            }
          }}
        >
          <CopyIcon />
        </Button>
      </div>
      {copied ? <p className="text-sm text-muted-foreground">Copied.</p> : null}
      <DialogFooter>
        <Button type="button" onClick={onDone} data-testid="key-done">
          Done
        </Button>
      </DialogFooter>
    </>
  );
}

function NewKeyDialog({
  open,
  onClose,
  onIssued,
}: {
  open: boolean;
  onClose: () => void;
  onIssued: () => void;
}): ReactElement {
  const [name, setName] = useState('');
  const [days, setDays] = useState(String(DEFAULT_KEY_DAYS));
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState<IssuedKey | null>(null);

  const close = () => {
    setName('');
    setDays(String(DEFAULT_KEY_DAYS));
    setError('');
    setIssued(null);
    onClose();
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    setError('');
    setBusy(true);
    try {
      setIssued(await createKey({ name: name.trim(), expiresInDays: Number(days) }));
      onIssued();
    } catch (cause: unknown) {
      setError(explainFailure(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={open}
      // While the value is on screen only Done closes it: a stray click must
      // not throw away the one time it is shown.
      disablePointerDismissal={issued !== null}
      onOpenChange={(next) => !next && !busy && close()}
    >
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-md" data-testid="key-dialog">
        <DialogHeader className="gap-2">
          <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
            <KeyRoundIcon className="size-5" aria-hidden />
          </span>
          <DialogTitle className="mb-0 pr-8 leading-none heading-xs">{issued ? 'Your new key' : 'New access key'}</DialogTitle>
          <DialogDescription className="text-pretty">
            {issued
              ? `“${issued.name}” works until ${formatDateTime(issued.expiresAt)}.`
              : 'A key lets a program with no browser act as you: a script, a scheduled job, a server. It can do what you can do here.'}
          </DialogDescription>
        </DialogHeader>
        {issued ? (
          <IssuedValue issued={issued} onDone={close} />
        ) : (
          <form onSubmit={(event) => void submit(event)} noValidate className="grid gap-4">
            <FieldGroup className="gap-4">
              <Field>
                <FieldLabel htmlFor="key-name">Name</FieldLabel>
                <Input
                  id="key-name"
                  data-testid="key-name"
                  placeholder="Nightly report"
                  value={name}
                  onChange={(event) => {
                    setName(event.target.value);
                    setError('');
                  }}
                />
                <FieldDescription>What uses it, so you know which one to end.</FieldDescription>
              </Field>
              <Field>
                <FieldLabel htmlFor="key-lifetime">Works for</FieldLabel>
                <Select
                  value={days}
                  onValueChange={(value) => setDays(String(value))}
                  items={KEY_LIFETIMES.map((d) => ({ value: String(d), label: `${d} days` }))}
                >
                  <SelectTrigger id="key-lifetime" className="w-full" data-testid="key-lifetime">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {KEY_LIFETIMES.map((d) => (
                      <SelectItem key={d} value={String(d)}>
                        {d} days
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </Field>
            </FieldGroup>
            {error ? (
              <p role="alert" className="text-sm font-medium text-destructive" data-testid="key-error">
                {error}
              </p>
            ) : null}
            <DialogFooter>
              <Button type="button" variant="outline" onClick={close} disabled={busy}>
                Cancel
              </Button>
              <Button type="submit" disabled={busy || !name.trim()} data-testid="key-create">
                {busy ? <Spinner data-icon="inline-start" /> : null}
                Create
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

function RotateKeyDialog({
  target,
  onClose,
  onRotated,
}: {
  target: AccessKey | null;
  onClose: () => void;
  onRotated: () => void;
}): ReactElement {
  const [grace, setGrace] = useState(String(ROTATION_GRACE[2].seconds));
  const [error, setError] = useState('');
  const [busy, setBusy] = useState(false);
  const [issued, setIssued] = useState<IssuedKey | null>(null);

  const close = () => {
    setGrace(String(ROTATION_GRACE[2].seconds));
    setError('');
    setIssued(null);
    onClose();
  };

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (!target) return;
    setError('');
    setBusy(true);
    try {
      setIssued(await rotateKey(target.id, Number(grace)));
      onRotated();
    } catch (cause: unknown) {
      setError(explainFailure(cause));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Dialog
      open={target !== null}
      disablePointerDismissal={issued !== null}
      onOpenChange={(next) => !next && !busy && close()}
    >
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-md" data-testid="key-rotate-dialog">
        <DialogHeader className="gap-2">
          <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
            <RefreshCwIcon className="size-5" aria-hidden />
          </span>
          <DialogTitle className="mb-0 pr-8 leading-none heading-xs">
            {issued ? 'The replacement key' : 'Replace this key'}
          </DialogTitle>
          <DialogDescription className="text-pretty">
            {issued
              ? 'Give this one to the program; the old one stops when you said.'
              : `A new key for “${target?.name ?? ''}”. The old one can go on working for a while, so the program can switch without a gap.`}
          </DialogDescription>
        </DialogHeader>
        {issued ? (
          <IssuedValue issued={issued} onDone={close} />
        ) : (
          <form onSubmit={(event) => void submit(event)} noValidate className="grid gap-4">
            <Field>
              <FieldLabel htmlFor="key-grace">The old key keeps working</FieldLabel>
              <Select
                value={grace}
                onValueChange={(value) => setGrace(String(value))}
                items={ROTATION_GRACE.map((g) => ({ value: String(g.seconds), label: g.label }))}
              >
                <SelectTrigger id="key-grace" className="w-full" data-testid="key-grace">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  {ROTATION_GRACE.map((g) => (
                    <SelectItem key={g.seconds} value={String(g.seconds)}>
                      {g.label}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
            {error ? (
              <p role="alert" className="text-sm font-medium text-destructive">
                {error}
              </p>
            ) : null}
            <DialogFooter>
              <Button type="button" variant="outline" onClick={close} disabled={busy}>
                Cancel
              </Button>
              <Button type="submit" disabled={busy} data-testid="key-rotate-confirm">
                {busy ? <Spinner data-icon="inline-start" /> : null}
                Replace
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function AccessKeysCard(): ReactElement {
  const [rows, setRows] = useState<AccessKey[] | null>(null);
  const [error, setError] = useState('');
  const [creating, setCreating] = useState(false);
  const [rotating, setRotating] = useState<AccessKey | null>(null);
  const [revoking, setRevoking] = useState<AccessKey | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      setRows(await listKeys());
      setError('');
    } catch (cause: unknown) {
      setError(explainFailure(cause));
      setRows([]);
    }
  }, []);
  useEffect(() => {
    void load();
  }, [load]);

  const revoke = async () => {
    if (!revoking) return;
    setBusy(true);
    try {
      await revokeKey(revoking.id);
      notify.success(`“${revoking.name}” no longer works`);
      setRevoking(null);
      await load();
    } catch (cause: unknown) {
      notify.error(explainFailure(cause));
      if (alreadyGone(cause, 'key_not_found')) {
        setRevoking(null);
        await load();
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <SectionCard
      id="keys"
      flush
      title="Access keys"
      description="Keys you issued for programs that act as you. A key is shown once, when it is made."
      action={
        <Button variant="outline" size="sm" onClick={() => setCreating(true)} data-testid="key-new">
          <PlusIcon data-icon="inline-start" />
          New key
        </Button>
      }
    >
      {error ? (
        <div className="px-6 py-4">
          <Alert variant="destructive">
            <AlertDescription data-testid="keys-error">{error}</AlertDescription>
          </Alert>
        </div>
      ) : rows === null ? (
        <Loading />
      ) : rows.length === 0 ? (
        <Empty>No keys yet. Issue one for a script or a scheduled job that has to act as you.</Empty>
      ) : (
        <ul className="divide-y" data-testid="keys">
          {rows.map((key) => {
            // A few seconds of slack: the browser's clock is not the database's,
            // and a key revoked a moment ago must not still look live here.
            const now = Date.now() + 5_000;
            const at = (value: string | null) => (value ? new Date(value).getTime() : NaN);
            // The engine lists keys that ended in the last thirty days too, so
            // a key is one of: working, working until its rotation's grace
            // runs out, revoked, or expired.
            const revoked = at(key.revokeAt) <= now;
            const expired = !revoked && at(key.expiresAt) <= now;
            const ended = revoked || expired;
            const ending = !ended && key.revokeAt !== null;
            return (
              <Row
                key={key.id}
                testId="key"
                icon={KeyRoundIcon}
                title={key.name}
                badge={
                  revoked ? (
                    <StatusBadge label="Revoked" tone="neutral" />
                  ) : expired ? (
                    <StatusBadge label="Expired" tone="neutral" />
                  ) : ending ? (
                    <StatusBadge label={`Stops ${formatDateTime(key.revokeAt)}`} tone="waiting" />
                  ) : (
                    <StatusBadge label="Active" tone="positive" />
                  )
                }
                meta={[
                  ended ? null : key.expiresAt ? `works until ${formatDateTime(key.expiresAt)}` : null,
                  lastUsed(key.lastUsedAt),
                ]
                  .filter(Boolean)
                  .join(' · ')}
                actions={
                  ended ? (
                    <></>
                  ) : (
                  <>
                    {!ending ? (
                      <Button variant="outline" className="max-sm:flex-1" onClick={() => setRotating(key)}>
                        Replace
                      </Button>
                    ) : null}
                    <Button variant="destructive" className="max-sm:flex-1" onClick={() => setRevoking(key)}>
                      Revoke
                    </Button>
                  </>
                  )
                }
              />
            );
          })}
        </ul>
      )}
      <NewKeyDialog open={creating} onClose={() => setCreating(false)} onIssued={() => void load()} />
      <RotateKeyDialog target={rotating} onClose={() => setRotating(null)} onRotated={() => void load()} />
      <AlertDialog open={revoking !== null} onOpenChange={(open) => !open && !busy && setRevoking(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Revoke this key?</AlertDialogTitle>
            <AlertDialogDescription>
              <span className="block font-medium text-foreground break-words">{revoking?.name}</span>
              Whatever uses it is refused from its next request. This cannot be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel disabled={busy}>Cancel</AlertDialogCancel>
            <AlertDialogAction variant="destructive" disabled={busy} onClick={() => void revoke()} data-testid="key-revoke-confirm">
              {busy ? 'Revoking…' : 'Revoke'}
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </SectionCard>
  );
}
