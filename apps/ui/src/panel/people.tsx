import { useCallback, useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { CheckIcon, CopyIcon, LinkIcon, ShieldCheckIcon, UserPlusIcon } from 'lucide-react';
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
import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { useAuth } from '@/auth/auth-context';
import { invitationLink, looksLikeAnAddress } from '@/lib/people-links';
import { useStand } from '../stands/stand-context';
import {
  registerCreateDialog,
  registerModal,
  useRefetchData,
  type ActionModalProps,
  type CreateDialogProps,
} from './actions';
import { failureMessage, notify } from './notify';

/**
 * The people screens' own dialogs: inviting somebody in one step, the link
 * they choose a password at, and blocking. Everything here is GraphQL under
 * the stand's role against the two tables the deployment tracks — what the
 * role may not do, the engine refuses, and the dialog says so.
 */

/* ------------------------------------------------------------------ graphql */

/** One GraphQL request as the stand's role; the engine's first error is thrown as it said it. */
function useGraphql(): <T>(query: string, variables?: Record<string, unknown>) => Promise<T> {
  const auth = useAuth();
  const { stand } = useStand();
  return useCallback(
    async <T,>(query: string, variables: Record<string, unknown> = {}): Promise<T> => {
      const request = auth.authorize(stand.role);
      const response = await fetch(stand.graphqlUrl, {
        method: 'POST',
        credentials: request.credentials,
        headers: { 'content-type': 'application/json', ...request.headers },
        body: JSON.stringify({ query, variables }),
      });
      const body = (await response.json().catch(() => ({}))) as {
        data?: T;
        errors?: Array<{ message?: string }>;
      };
      if (body.errors?.length || !body.data) {
        throw new Error(body.errors?.[0]?.message ?? `The engine answered ${response.status}.`);
      }
      return body.data;
    },
    [auth, stand],
  );
}

/**
 * What a refused invitation means, in words: the role may not invite, or the
 * engine's own sentence.
 */
export function inviteFailure(message: string): string {
  if (/'insert_donat_auth_\w+' not found in type: 'mutation_root'/.test(message)) {
    return 'Your role may not invite people here.';
  }
  return message;
}

/* --------------------------------------------------------------------- link */

function formatUntil(value: string | undefined): string | null {
  if (!value) return null;
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return null;
  return date.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

/**
 * A sign-in link with its copy button and how long it works — the dialog
 * block's (dialog-1) copy-link row, shown as the link itself so it can also be
 * selected by hand where the page has no clipboard.
 */
export function SignInLink({ id, expiresAt }: { id: string; expiresAt?: string }): ReactElement {
  const link = invitationLink(id);
  const [copied, setCopied] = useState(false);
  const until = formatUntil(expiresAt);
  return (
    <Field>
      <FieldLabel htmlFor="sign-in-link">Link</FieldLabel>
      <InputGroup>
        <InputGroupAddon>
          <LinkIcon />
        </InputGroupAddon>
        <InputGroupInput
          id="sign-in-link"
          readOnly
          value={link}
          className="font-mono text-xs"
          data-testid="sign-in-link"
          onFocus={(event) => event.currentTarget.select()}
        />
        <InputGroupAddon align="inline-end">
          <InputGroupButton
            aria-label="Copy the link"
            data-testid="sign-in-link-copy"
            onClick={async () => {
              try {
                await navigator.clipboard.writeText(link);
                setCopied(true);
              } catch {
                notify.info('Select the link and copy it');
              }
            }}
          >
            {copied ? <CheckIcon /> : <CopyIcon />}
            {copied ? 'Copied' : 'Copy'}
          </InputGroupButton>
        </InputGroupAddon>
      </InputGroup>
      <FieldDescription>
        {until ? <>Works until {until}. </> : null}
        Whoever opens it chooses this account’s password, so send it to them and nobody else.
      </FieldDescription>
    </Field>
  );
}

/** An open invitation's link, from a person's row or page. */
export function SignInLinkDialog({
  email,
  invitationId,
  expiresAt,
  onClose,
}: ActionModalProps<{ email: string; invitationId: string; expiresAt?: string }>): ReactElement {
  return (
    <Dialog open onOpenChange={(next) => !next && onClose()}>
      <DialogContent className="sm:max-w-md" data-testid="sign-in-link-dialog">
        <DialogHeader className="gap-2">
          <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
            <LinkIcon className="size-5" aria-hidden />
          </span>
          <DialogTitle className="mb-0 pr-8 leading-none heading-xs">Invitation link</DialogTitle>
          <DialogDescription className="text-pretty break-words">
            Send it to {email}. They choose a password at it and are signed in.
          </DialogDescription>
        </DialogHeader>
        <SignInLink id={invitationId} expiresAt={expiresAt} />
        <DialogFooter>
          <Button onClick={onClose}>Done</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

const INSERT_INVITATION = `mutation NewSignInLink($user: String!) {
  invitation: insert_donat_auth_invitation_one(object: { user_id: $user }) { id expires_at }
}`;

/**
 * The dialog block (dialog-1): its icon, title and line, the copy-link row.
 *
 * A new link for somebody already here — they forgot their password, or the
 * first link ran out. It is an invitation like the first: the operator makes
 * invitations, and a person asks for recovery themselves (ADR api-surfaces/014).
 */
export function NewSignInLinkDialog({
  userId,
  email,
  onClose,
}: ActionModalProps<{ userId: string; email: string }>): ReactElement {
  const graphql = useGraphql();
  const refetch = useRefetchData();
  const [busy, setBusy] = useState(false);
  const [made, setMade] = useState<{ id: string; expires_at?: string } | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function make(): Promise<void> {
    setBusy(true);
    setError(null);
    try {
      const data = await graphql<{ invitation: { id: string; expires_at?: string } }>(INSERT_INVITATION, {
        user: userId,
      });
      setMade(data.invitation);
      void refetch();
    } catch (failure) {
      setError(failureMessage(failure, 'The link was not made.'));
    } finally {
      setBusy(false);
    }
  }

  return (
    <Dialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className="sm:max-w-md" data-testid="new-sign-in-link-dialog">
        <DialogHeader className="gap-2">
          <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
            <LinkIcon className="size-5" aria-hidden />
          </span>
          <DialogTitle className="mb-0 pr-8 leading-none heading-xs">
            {made ? 'Sign-in link ready' : 'New sign-in link'}
          </DialogTitle>
          <DialogDescription className="text-pretty break-words">
            {made
              ? `Send it to ${email}. They choose a new password at it and are signed in.`
              : `For ${email}: a link to choose a new password. Their current password keeps working until the link is used.`}
          </DialogDescription>
        </DialogHeader>
        {made ? <SignInLink id={made.id} expiresAt={made.expires_at} /> : null}
        {error ? <FieldError>{error}</FieldError> : null}
        <DialogFooter>
          {made ? (
            <Button onClick={onClose}>Done</Button>
          ) : (
            <>
              <Button variant="outline" disabled={busy} onClick={onClose}>
                Cancel
              </Button>
              <Button disabled={busy} onClick={() => void make()} data-testid="new-sign-in-link-make">
                {busy ? 'Making…' : 'Make the link'}
              </Button>
            </>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

/* -------------------------------------------------------------------- block */

const SET_BLOCKED = `mutation SetBlocked($user: String!, $blocked: Boolean!) {
  person: update_donat_auth_user_by_pk(pk_columns: { user_id: $user }, _set: { blocked: $blocked }) { blocked }
}`;

/**
 * Blocking or unblocking somebody, said before it is done: the dialog block's
 * (dialog-1) confirmation, with the destructive action for a block.
 */
export function BlockDialog({
  userId,
  email,
  block,
  onClose,
}: ActionModalProps<{ userId: string; email: string; block: boolean }>): ReactElement {
  const graphql = useGraphql();
  const refetch = useRefetchData();
  const [busy, setBusy] = useState(false);

  async function apply(): Promise<void> {
    setBusy(true);
    try {
      await graphql(SET_BLOCKED, { user: userId, blocked: block });
      notify.success(block ? `${email} is blocked` : `${email} can sign in again`);
      await refetch();
      onClose();
    } catch (failure) {
      notify.error(failureMessage(failure, block ? 'They were not blocked.' : 'They were not unblocked.'));
      setBusy(false);
    }
  }

  return (
    <AlertDialog open onOpenChange={(next) => !next && !busy && onClose()}>
      <AlertDialogContent data-testid="block-dialog">
        <AlertDialogHeader>
          <AlertDialogTitle>{block ? 'Block this person?' : 'Let them sign in again?'}</AlertDialogTitle>
          <AlertDialogDescription>
            <span className="block font-medium break-words text-foreground">{email}</span>
            {block
              ? 'They cannot sign in, and every session they hold is refused from their next request. Their account and its history stay; you can unblock them.'
              : 'They sign in with their password or single sign-on as before. Sessions ended by the block stay ended.'}
          </AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={busy}>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant={block ? 'destructive' : 'default'}
            disabled={busy}
            onClick={() => void apply()}
            data-testid="block-confirm"
          >
            {block ? (busy ? 'Blocking…' : 'Block') : busy ? 'Unblocking…' : 'Unblock'}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}

/* ------------------------------------------------------------------- invite */

const KNOWN_ROLES = `query KnownRoles { people: donat_auth_user(limit: 1000) { user_role } }`;

// The table holds an address once only among people with a password, so a
// second invitation for one is not refused by the engine: it would make a
// second person. The dialog asks first.
const SAME_ADDRESS = `query SameAddress($email: String!) {
  people: donat_auth_user(where: { user_email: { _ilike: $email } }, limit: 1) { user_id }
}`;

/** An address as an `_ilike` pattern that matches only itself, in any case. */
export function exactly(address: string): string {
  return address.trim().replace(/[\\%_]/g, (character) => `\\${character}`);
}

// Two inserts in one document, which the engine runs as one transaction: a
// refused invitation leaves nobody half-made. The engine has no nested
// inserts, so the person's key is chosen here — the operator's insert
// permission names `user_id` for exactly this — as a fresh UUID, the same
// shape the table's default gives one.
const INVITE = `mutation Invite($person: donat_auth_user_insert_input!, $user: String!) {
  person: insert_donat_auth_user_one(object: $person) { user_id }
  invitation: insert_donat_auth_invitation_one(object: { user_id: $user }) { id expires_at user_id }
}`;

/** The roles people here already have, most common first, with how many have each. */
export function rolesOf(people: Array<{ user_role?: string | null }>): Array<{ role: string; count: number }> {
  const counts = new Map<string, number>();
  for (const person of people) {
    const role = person.user_role?.trim();
    if (role) counts.set(role, (counts.get(role) ?? 0) + 1);
  }
  return [...counts]
    .map(([role, count]) => ({ role, count }))
    .sort((a, b) => b.count - a.count || a.role.localeCompare(b.role));
}

const ANOTHER = '__another_role__';

/**
 * Inviting somebody: their address, their name and the role they will act
 * as, then the link to send them — one step where it used to be three (make
 * the person, make an invitation, open it, copy the link). The dialog block's
 * "Invite people" dialog (dialog-1): the fields, a role Select with the line
 * under it saying what the choice means, and the copy-link row once it is
 * made.
 *
 * The person and their invitation are two inserts in one document, which the
 * engine runs as one transaction, so a refused invitation leaves nobody
 * half-made.
 * The roles offered are the ones people here already have: the panel cannot
 * read which roles the deployment declares, so another one is typed, and the
 * engine issues a session only for a role it declares.
 */
export function InviteDialog({ open, onClose, onDone }: CreateDialogProps): ReactElement {
  const graphql = useGraphql();
  const refetch = useRefetchData();
  const [roles, setRoles] = useState<Array<{ role: string; count: number }>>([]);
  const [email, setEmail] = useState('');
  const [name, setName] = useState('');
  const [role, setRole] = useState('');
  const [typedRole, setTypedRole] = useState('');
  const [touched, setTouched] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [made, setMade] = useState<{ id: string; expires_at?: string; user_id: string } | null>(null);
  const [existing, setExisting] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    graphql<{ people: Array<{ user_role?: string | null }> }>(KNOWN_ROLES)
      .then((data) => {
        if (!live) return;
        const known = rolesOf(data.people);
        setRoles(known);
        if (known.length === 0) setRole(ANOTHER);
      })
      .catch(() => live && setRole(ANOTHER));
    return () => {
      live = false;
    };
  }, [graphql]);

  const chosenRole = role === ANOTHER ? typedRole.trim() : role;
  const emailError = touched && !looksLikeAnAddress(email) ? 'That is not an email address.' : null;
  const roleError = touched && !chosenRole ? 'Choose the role they will act as.' : null;
  const chosen = roles.find((entry) => entry.role === role);

  async function submit(event: FormEvent): Promise<void> {
    event.preventDefault();
    setTouched(true);
    if (!looksLikeAnAddress(email) || !chosenRole) return;
    setBusy(true);
    setError(null);
    setExisting(null);
    try {
      const same = await graphql<{ people: Array<{ user_id: string }> }>(SAME_ADDRESS, { email: exactly(email) });
      if (same.people.length) {
        setExisting(same.people[0].user_id);
        return;
      }
      const userId = crypto.randomUUID();
      const person: Record<string, unknown> = { user_id: userId, user_email: email.trim(), user_role: chosenRole };
      if (name.trim()) person.user_alias = name.trim();
      const data = await graphql<{ invitation: { id: string; expires_at?: string; user_id: string } }>(INVITE, {
        person,
        user: userId,
      });
      setMade(data.invitation);
      void refetch();
    } catch (failure) {
      setError(inviteFailure(failureMessage(failure, 'The invitation was not made.')));
    } finally {
      setBusy(false);
    }
  }

  function again(): void {
    setMade(null);
    setEmail('');
    setName('');
    setTouched(false);
    setError(null);
  }

  return (
    <Dialog open={open} onOpenChange={(next) => !next && !busy && onClose()}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-md" data-testid="invite-dialog">
        <DialogHeader className="gap-2">
          <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
            {made ? (
              <ShieldCheckIcon className="size-5" aria-hidden />
            ) : (
              <UserPlusIcon className="size-5" aria-hidden />
            )}
          </span>
          <DialogTitle className="mb-0 pr-8 leading-none heading-xs">
            {made ? 'Invitation ready' : 'Invite a person'}
          </DialogTitle>
          <DialogDescription className="text-pretty break-words">
            {made
              ? `Send this link to ${email.trim()}. They choose a password at it and sign in as ${chosenRole}.`
              : 'They get a link to choose a password. Nothing is sent from here: you copy the link and send it.'}
          </DialogDescription>
        </DialogHeader>
        {made ? (
          <>
            <SignInLink id={made.id} expiresAt={made.expires_at} />
            <DialogFooter>
              <Button variant="outline" onClick={again} data-testid="invite-another">
                Invite another
              </Button>
              <Button variant="outline" onClick={() => onDone({ id: made.user_id })} data-testid="invite-open">
                Open their page
              </Button>
              <Button onClick={onClose} data-testid="invite-done">
                Done
              </Button>
            </DialogFooter>
          </>
        ) : (
          <form onSubmit={(event) => void submit(event)} noValidate className="flex flex-col gap-6">
            <FieldGroup className="gap-4">
              <Field data-invalid={emailError ? true : undefined}>
                <FieldLabel htmlFor="invite-email">Email</FieldLabel>
                <Input
                  id="invite-email"
                  type="email"
                  autoComplete="off"
                  autoFocus
                  value={email}
                  aria-invalid={emailError ? true : undefined}
                  onChange={(event) => setEmail(event.target.value)}
                  data-testid="invite-email"
                />
                {emailError ? <FieldError>{emailError}</FieldError> : null}
              </Field>
              <Field>
                <FieldLabel htmlFor="invite-name">Name</FieldLabel>
                <Input
                  id="invite-name"
                  autoComplete="off"
                  value={name}
                  onChange={(event) => setName(event.target.value)}
                  data-testid="invite-name"
                />
                <FieldDescription>Optional. They can change it when they accept.</FieldDescription>
              </Field>
              <Field data-invalid={roleError ? true : undefined}>
                <FieldLabel htmlFor="invite-role">Role</FieldLabel>
                <Select
                  items={[
                    ...roles.map((entry) => ({ value: entry.role, label: entry.role })),
                    { value: ANOTHER, label: 'Another role…' },
                  ]}
                  value={role || null}
                  onValueChange={(next) => setRole(next ? String(next) : '')}
                >
                  <SelectTrigger
                    id="invite-role"
                    className="w-full"
                    aria-invalid={roleError ? true : undefined}
                    aria-describedby={roleError ? 'invite-role-error' : undefined}
                    data-testid="invite-role"
                  >
                    <SelectValue placeholder="Choose a role" />
                  </SelectTrigger>
                  <SelectContent>
                    {roles.map((entry) => (
                      <SelectItem key={entry.role} value={entry.role}>
                        {entry.role}
                      </SelectItem>
                    ))}
                    <SelectItem value={ANOTHER}>Another role…</SelectItem>
                  </SelectContent>
                </Select>
                {role === ANOTHER ? (
                  <Input
                    aria-label="Role name"
                    placeholder="A role this deployment declares"
                    value={typedRole}
                    onChange={(event) => setTypedRole(event.target.value)}
                    data-testid="invite-role-typed"
                  />
                ) : null}
                <FieldDescription>
                  {chosen
                    ? `${chosen.count} ${chosen.count === 1 ? 'person has' : 'people have'} this role. They see and do exactly what it is granted.`
                    : 'The role they act as. The engine signs them in only for a role this deployment declares.'}
                </FieldDescription>
                {roleError ? <FieldError id="invite-role-error">{roleError}</FieldError> : null}
              </Field>
            </FieldGroup>
            {existing ? (
              <>
                <Separator />
                <p className="text-sm text-destructive" data-testid="invite-existing">
                  Somebody with this address is already here.{' '}
                  <Button variant="link" className="h-auto p-0 align-baseline" onClick={() => onDone({ id: existing })}>
                    Open their page
                  </Button>{' '}
                  to send them a new sign-in link.
                </p>
              </>
            ) : null}
            {error ? (
              <>
                <Separator />
                <FieldError data-testid="invite-error">{error}</FieldError>
              </>
            ) : null}
            <DialogFooter>
              <Button type="button" variant="outline" disabled={busy} onClick={onClose}>
                Cancel
              </Button>
              <Button type="submit" disabled={busy} data-testid="invite-submit">
                {busy ? 'Inviting…' : 'Invite'}
              </Button>
            </DialogFooter>
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}

/* ---------------------------------------------------------------- registry */

// The dialogs a person's actions open (`people.ts`), by the names they ask for.
registerModal('sign-in-link', SignInLinkDialog);
registerModal('new-sign-in-link', NewSignInLinkDialog);
registerModal('block-person', BlockDialog);
registerCreateDialog('invite-person', InviteDialog);
