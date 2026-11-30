import { defineResource } from '@refinest/field-types';
import { expiresInLabel, keyEnded, keyStatus } from '../auth/key-status';
import { formatWhen } from '../panel/format';
import type { ListFilter, StandResource, StatusOption, StatusTone } from './types';

/**
 * The people of a deployment whose engine signs them in itself.
 *
 * The engine keeps its users in a table of its own, `donat.auth_user`, and the
 * invitations it has issued in `donat.auth_invitation`. It has no management
 * API over either: a deployment that wants to see who can get in, let somebody
 * new in or block somebody **tracks those two tables in its metadata and
 * grants a role permissions on them**, exactly as it would for a table of its
 * own. These two screens are that role, rendered.
 *
 * So nothing here is privileged. A deployment that tracks neither table, or
 * grants the panel's role nothing on them, gets a screen whose query the
 * engine refuses — the same bargain every resource in this panel makes — and a
 * column the role may not write fails at the engine, never around it.
 *
 * `password_hash` is not declared, not selected and not written, and is not to
 * be added: a permission that exposes it hands out everybody's password
 * verifier. Passwords are set by the people themselves — through an
 * invitation, or on their account screen — and never from here.
 */

/** GraphQL roots of the two tables, as the engine's default naming gives them. */
export const USERS_TABLE = 'donat_auth_user';
const INVITATIONS_TABLE = 'donat_auth_invitation';

export { invitationLink, looksLikeAnAddress } from '@/lib/people-links';
import { invitationLink, looksLikeAnAddress } from '@/lib/people-links';

/**
 * The journal kinds that count as somebody getting in: a sign-in, and
 * accepting an invitation, which signs them in without a second trip.
 */
const SIGN_INS = ['sign_in', 'sign_in_sso', 'invitation_accepted'];

/**
 * What the people list knows about a person beyond their row, read in the
 * same request through the two relationships `donat_auth_user.yaml` declares:
 * their newest invitation that is still open, and their newest sign-in.
 */
export function personFacts(row: Record<string, unknown>): Record<string, unknown> {
  type Link = { id?: string; expires_at?: string; purpose?: string };
  const links = (Array.isArray(row.invitations) ? row.invitations : []) as Link[];
  const works = (link: Link) => (link.expires_at ? new Date(link.expires_at).getTime() > Date.now() : false);
  // The newest link that still works; failing that, the newest that ran out.
  const invitation = links.find(works) ?? links[0];
  const signIn = (Array.isArray(row.events) ? row.events[0] : undefined) as { at?: string } | undefined;
  return {
    last_sign_in: signIn?.at ?? null,
    open_invitation: invitation?.id ?? null,
    open_invitation_expires: invitation?.expires_at ?? null,
    open_invitation_expired: invitation ? !works(invitation) : false,
  };
}

/**
 * A person's state, as the list and their page say it. Invited means a link
 * is out and they have not got in yet; somebody who has signed in is Active
 * even with a fresh link out, because the link is then a password reset.
 */
export function personStatus(record: Record<string, unknown>): { label: string; tone: StatusTone } {
  if (record.blocked) return { label: 'Blocked', tone: 'negative' };
  if (record.open_invitation && !record.last_sign_in) {
    return record.open_invitation_expired
      ? { label: 'Invitation expired', tone: 'neutral' }
      : { label: 'Invited', tone: 'waiting' };
  }
  return { label: 'Active', tone: 'positive' };
}

/** One of an operator's links (`invitation`) not yet used — a recovery link is the person's own. */
const OPERATORS_LINK: ListFilter[] = [
  { field: 'accepted_at', op: 'isNull' },
  { field: 'purpose', op: 'eq', value: 'invitation' },
];
/** They hold such a link, working or not. */
const ANY_LINK: ListFilter = { field: 'invitations', op: 'some', value: { and: OPERATORS_LINK } };
/** They hold such a link that still works at `now`. */
const WORKING_LINK = (now: Date): ListFilter => ({
  field: 'invitations',
  op: 'some',
  value: { and: [...OPERATORS_LINK, { field: 'expires_at', op: 'gte', value: now.toISOString() }] },
});
/** They have got in at least once. */
const SIGNED_IN: ListFilter = { field: 'events', op: 'some', value: { field: 'kind', op: 'in', value: SIGN_INS } };
const NOT_BLOCKED: ListFilter = { field: 'blocked', op: 'eq', value: false };

/**
 * `personStatus`'s four states as conditions on the people table — table-1's
 * Status facet. Each says over the relationships what `personFacts` works
 * out from the rows they return, so a filtered list and its badges agree.
 */
export const PERSON_STATES: StatusOption[] = [
  {
    label: 'Invited',
    tone: 'waiting',
    where: (now) => ({ and: [NOT_BLOCKED, { not: SIGNED_IN }, WORKING_LINK(now)] }),
  },
  {
    label: 'Invitation expired',
    tone: 'neutral',
    where: (now) => ({ and: [NOT_BLOCKED, { not: SIGNED_IN }, ANY_LINK, { not: WORKING_LINK(now) }] }),
  },
  {
    label: 'Active',
    tone: 'positive',
    where: () => ({ and: [NOT_BLOCKED, { or: [SIGNED_IN, { not: ANY_LINK }] }] }),
  },
  { label: 'Blocked', tone: 'negative', where: () => ({ field: 'blocked', op: 'eq', value: true }) },
];

/** A person's row with what `personFacts` added, which the field types do not name. */
function person(record: unknown): Record<string, unknown> {
  return record as Record<string, unknown>;
}

/** Holding a first link that still works, and never signed in. */
function waitingOnFirstLink(record: Record<string, unknown>): boolean {
  return (
    !record.blocked && Boolean(record.open_invitation) && !record.open_invitation_expired && !record.last_sign_in
  );
}

function usersResource(): StandResource {
  return {
    name: 'users',
    nav: 'Access',
    presentation: {
      description: 'Everyone who can sign in to this deployment, the role each one acts as, and when they last got in.',
      createDescription:
        'An address is enough. They can sign in once they have a password: send them an invitation next.',
      emptyDescription:
        'Nobody can sign in yet. Add a person by their address, then send them an invitation to choose a password.',
      deleteDescription:
        'Their account is removed: they can no longer sign in, and any session they still hold is refused. What the journal says about them stays.',
      // A person's account: deleting one asks for their name, typed.
      typeToDelete: true,
      title: 'user_alias',
      subtitle: 'user_email',
      avatar: true,
      // The engine's own login issues sessions whose subject is `user_id`.
      subjects: true,
      status: {
        label: 'Status',
        covers: ['blocked'],
        of: personStatus,
        // The same four states as conditions the engine can answer, through
        // the two relationships the list reads them with.
        options: PERSON_STATES,
      },
      highlights: ['user_role', 'last_sign_in', 'created_at'],
      unsortable: ['last_sign_in'],
      // `panel/people.tsx` registers it.
      create: { label: 'Invite', dialog: 'invite-person' },
      // The roles people here already have, read once with `distinct_on`
      // rather than from whichever page is loaded.
      facets: [{ field: 'user_role', options: 'distinct', none: 'No role' }],
      // Newest first: somebody just invited is where the person who invited
      // them looks.
      defaultSort: { field: 'created_at', direction: 'desc' },
    },
    mapping: {
      table: USERS_TABLE,
      selectFields: [
        // Selected twice. The table's key is `user_id`, and the framework's
        // lists link and select a row by `row.id` whatever a resource calls
        // its key — so the same value arrives under both names. `id` is an
        // alias in the document, not a column, and no write sends it.
        'id: user_id',
        'user_id',
        'user_email',
        'user_alias',
        'user_role',
        'tenant_id',
        'blocked',
        'created_at',
        // Through the relationships: the newest open invitation, the newest
        // sign-in. One request for the whole page of people.
        // An operator's links only (`invitation`): a recovery link is one the
        // person asked for, and does not make them Invited. A few, newest
        // first, so a newer link that ran out does not hide one that works.
        `invitations(where: { accepted_at: { _is_null: true }, purpose: { _eq: invitation } }, order_by: { created_at: desc }, limit: 5) { id purpose expires_at }`,
        `events(where: { kind: { _in: [${SIGN_INS.join(', ')}] } }, order_by: { at: desc }, limit: 1) { at }`,
      ],
      derive: personFacts,
      // What a role that manages people is granted to change. The address is
      // not among them: it is what a password login finds the row by, so it
      // is chosen when the row is made and left alone afterwards.
      updatableFields: ['user_alias', 'user_role', 'tenant_id', 'blocked'],
      pkType: 'String',
      pkField: 'user_id',
      // Counting needs `allow_aggregations` on the select permission, which
      // nothing here can assume.
      aggregate: false,
      orderByField: 'created_at',
    },
    definition: defineResource('users', {
      basePath: '/users',
      label: { single: 'User', plural: 'Users' },
      data: { idField: 'user_id' },
      displayField: 'user_email',
      fields: (f) => ({
        // Generated by the engine for a row made here; for somebody who first
        // arrived through single sign-on it is the provider's identifier.
        user_id: f.string({ system: true, label: 'User ID', meta: { kind: 'id' } }),
        user_email: f.email({
          label: 'Email',
          required: true,
          write: 'create',
          // The engine's table refuses anything that is not an address, and
          // says so as a constraint's name. The form says it first, in words.
          validate: (value: unknown) =>
            typeof value === 'string' && looksLikeAnAddress(value)
              ? null
              : 'That is not an email address.',
        }),
        user_alias: f.string({ label: 'Name' }),
        user_role: f.string({
          label: 'Role',
          description:
            'A role this deployment declares. A session is issued for exactly this one; without it the person cannot sign in.',
        }),
        tenant_id: f.string({
          label: 'Tenant',
          description:
            'Only where this deployment has tenants: the one this person belongs to. Their session carries it; no request can.',
        }),
        blocked: f.boolean({
          label: 'Blocked',
          write: 'update',
          // Offered only for a row that exists. Nobody is invited already
          // blocked, the role is not granted the column on insert, and an
          // insert naming a column its permission leaves out is refused
          // whole. A form passes its values here; a list passes none.
          visible: (_ctx: unknown, values?: Record<string, unknown>) =>
            values === undefined || values.user_id != null,
          description: 'Cannot sign in, and every session they hold is refused.',
        }),
        created_at: f.dateTime({ system: true, label: 'Created' }),
        last_sign_in: f.dateTime({ system: true, label: 'Last sign-in' }),
      }),
      views: {
        list: {
          columns: ['user_email', 'user_alias', 'user_role', 'blocked', 'last_sign_in', 'created_at'],
          requiredColumns: ['user_email'],
          searchField: 'user_email',
          sortTiebreaker: 'user_id',
        },
      },
      // Each opens a dialog of `panel/people.tsx` that says what it does
      // before it does it, and shows the link once there is one.
      actions: (r) => ({
        item: [
          r.action.handler(
            'invitation-link',
            ({ record }) => ({
              modal: {
                component: 'sign-in-link',
                props: {
                  email: String(record.user_email),
                  invitationId: String(person(record).open_invitation),
                  expiresAt: person(record).open_invitation_expires ?? undefined,
                },
              },
            }),
            {
              label: 'Invitation link',
              icon: 'Link',
              pinned: true,
              showIn: ['row', 'show'],
              visible: ({ record }) => waitingOnFirstLink(person(record)),
            },
          ),
          r.action.handler(
            'new-sign-in-link',
            ({ record }) => ({
              modal: {
                component: 'new-sign-in-link',
                props: { userId: String(record.user_id), email: String(record.user_email) },
              },
            }),
            {
              label: 'New sign-in link',
              icon: 'RefreshCw',
              pinned: true,
              showIn: ['row', 'show'],
              // Somebody still holding a working first link is sent that one.
              visible: ({ record }) => !record.blocked && !waitingOnFirstLink(person(record)),
            },
          ),
          r.action.handler(
            'block',
            ({ record }) => ({
              modal: {
                component: 'block-person',
                props: { userId: String(record.user_id), email: String(record.user_email), block: true },
              },
            }),
            // Not pinned: a record's header keeps it behind "…", so the one
            // thing done most — sending a link — is the button.
            { label: 'Block', icon: 'Ban', showIn: ['row', 'show'], visible: ({ record }) => !record.blocked },
          ),
          r.action.handler(
            'unblock',
            ({ record }) => ({
              modal: {
                component: 'block-person',
                props: { userId: String(record.user_id), email: String(record.user_email), block: false },
              },
            }),
            {
              label: 'Unblock',
              icon: 'ShieldCheck',
              pinned: true,
              showIn: ['row', 'show'],
              visible: ({ record }) => Boolean(record.blocked),
            },
          ),
          // "Copy user ID" is every list's and record's own (the key field is
          // an id), so it is not declared here a second time.
        ],
      }),
    }),
  };
}

/** A link not yet used that still works: the Status facet's Waiting, and the list's default. */
const WAITING: StatusOption = {
  label: 'Waiting',
  tone: 'waiting',
  where: (now) => ({
    and: [
      { field: 'accepted_at', op: 'isNull' },
      { field: 'expires_at', op: 'gte', value: now.toISOString() },
    ],
  }),
};

function invitationsResource(): StandResource {
  return {
    name: 'invitations',
    nav: 'Access',
    presentation: {
      description: 'Links that let a person choose a password and sign in for the first time.',
      createDescription: 'A link for one person to choose a password. It is shown as soon as the invitation is made.',
      emptyDescription:
        'An invitation is a link for one person to choose a password and sign in for the first time. Make one here or from the person’s page.',
      deleteDescription:
        'The link stops working at once. The person keeps their account; send them a new invitation if they still need one.',
      // The link is what the person making an invitation came for: shown
      // right away, to copy, rather than behind a button on the record.
      created: {
        title: 'Copy the invitation link now',
        description:
          'Send it to the person it is for, and to nobody else: whoever holds it can choose their password. It stays on the invitation until it is used.',
        label: 'invitation link',
        value: (record) => invitationLink(String(record.id)),
      },
      title: 'user_id',
      subtitle: 'purpose',
      status: {
        label: 'Status',
        of: (record) => {
          if (record.accepted_at) return { label: 'Accepted', tone: 'positive' };
          const expires = record.expires_at ? new Date(String(record.expires_at)).getTime() : NaN;
          return expires < Date.now() ? { label: 'Expired', tone: 'neutral' } : { label: 'Waiting', tone: 'waiting' };
        },
        // The same three states as conditions the engine can answer.
        options: [
          WAITING,
          { label: 'Accepted', tone: 'positive', where: () => ({ field: 'accepted_at', op: 'isNotNull' }) },
          {
            label: 'Expired',
            tone: 'neutral',
            where: (now) => ({
              and: [
                { field: 'accepted_at', op: 'isNull' },
                { field: 'expires_at', op: 'lt', value: now.toISOString() },
              ],
            }),
          },
        ],
      },
      highlights: ['expires_at', 'accepted_at', 'created_at'],
      // The question this screen is asked is who still has a link out; an
      // accepted one is history. Written as the Status facet writes Waiting,
      // so the facet shows it picked.
      defaultView: {
        filters: (now) => [{ or: [WAITING.where(now)] }],
        empty: 'No invitation links are waiting to be used.',
      },
    },
    mapping: {
      table: INVITATIONS_TABLE,
      selectFields: ['id', 'user_id', 'purpose', 'expires_at', 'accepted_at', 'created_at'],
      // Nothing about an invitation is changed after it is made: it is used,
      // it runs out, or it is deleted.
      updatableFields: [],
      pkType: 'uuid',
      pkField: 'id',
      aggregate: false,
      orderByField: 'created_at',
    },
    definition: defineResource('invitations', {
      basePath: '/invitations',
      label: { single: 'Invitation', plural: 'Invitations' },
      displayField: 'id',
      operations: { edit: false },
      fields: (f) => ({
        // The id is the secret: whoever holds the link built from it may set
        // the account's password. It is shown to the role that may read this
        // table and to nobody else, like any other column — masked until
        // revealed, as a secret is.
        id: f.string({ system: true, label: 'Invitation', meta: { kind: 'secret' } }),
        user_id: f.relation({ to: 'users', label: 'For', required: true, write: 'create' }),
        // `invitation`, or `recovery` for a link the person asked for
        // themselves because they forgot their password. One made here is
        // always the first; the engine writes the second. Shown because where
        // a deployment has nothing delivering links, this list is where
        // somebody notices one was asked for and sends it by hand.
        purpose: f.string({
          system: true,
          label: 'Why',
          meta: { options: { invitation: 'First sign-in', recovery: 'Password recovery' } },
        }),
        // Seven days from creation unless the deployment's permission presets
        // otherwise; the engine decides, so the form does not ask.
        // Said in words ("Expires in 3 days"), the moment in its tooltip.
        expires_at: f.dateTime({ system: true, label: 'Expires', meta: { expiry: true } }),
        accepted_at: f.dateTime({ system: true, label: 'Accepted' }),
        created_at: f.dateTime({ system: true, label: 'Created' }),
      }),
      views: {
        list: {
          columns: ['user_id', 'purpose', 'expires_at', 'accepted_at', 'created_at'],
          // When it runs out is what a phone keeps under the person's name.
          requiredColumns: ['user_id', 'expires_at'],
        },
      },
      actions: (r) => ({
        item: [
          r.action.handler(
            'copy-link',
            async ({ record }) => {
              const link = invitationLink(String(record.id));
              try {
                await navigator.clipboard.writeText(link);
                return { notify: 'The invitation link is copied. Send it to the person it is for.' };
              } catch {
                // A page served over plain HTTP has no clipboard to write to.
                // The link is still the answer, so it is shown instead.
                return { notify: { type: 'info', message: `Send this link: ${link}` } };
              }
            },
            {
              label: 'Copy the link',
              icon: 'Link',
              pinned: true,
              showIn: ['row', 'show'],
              // A used invitation opens nothing; offering its link would be
              // offering a page that says so.
              visible: ({ record }) => !record.accepted_at,
            },
          ),
        ],
      }),
    }),
  };
}

const JOURNAL_TABLE = 'donat_auth_event';

/**
 * What each journal event is, said for a person, and how it reads at a
 * glance. Something ending on purpose — a sign-out, a replaced key — is
 * routine: `info`, the word alone, never a mark that reads as a failure.
 */
export const EVENTS: Record<string, { label: string; tone: StatusTone }> = {
  sign_in: { label: 'Signed in', tone: 'positive' },
  sign_in_sso: { label: 'Signed in (single sign-on)', tone: 'positive' },
  sign_in_failed: { label: 'Sign-in refused', tone: 'negative' },
  sign_out_everywhere: { label: 'Signed out everywhere', tone: 'info' },
  password_changed: { label: 'Password changed', tone: 'positive' },
  password_change_required: { label: 'Must change password', tone: 'waiting' },
  recovery_requested: { label: 'Recovery link asked for', tone: 'waiting' },
  invitation_accepted: { label: 'Invitation accepted', tone: 'positive' },
  application_connected: { label: 'Application connected', tone: 'positive' },
  application_ended: { label: 'Application ended', tone: 'info' },
  application_revoked: { label: 'Application signed itself out', tone: 'info' },
  device_approved: { label: 'Device approved', tone: 'positive' },
  device_denied: { label: 'Device turned away', tone: 'info' },
  key_issued: { label: 'Access key issued', tone: 'positive' },
  upstream_connect_started: { label: 'Started connecting a server account', tone: 'waiting' },
  upstream_connected: { label: 'Server account connected', tone: 'positive' },
  upstream_connect_refused: { label: 'Server account not connected', tone: 'negative' },
  upstream_disconnected: { label: 'Server account disconnected', tone: 'info' },
  key_rotated: { label: 'Access key replaced', tone: 'info' },
  key_revoked: { label: 'Access key revoked', tone: 'info' },
};

/**
 * Why a sign-in was refused, from the fixed shape the engine writes into a
 * refused sign-in's `detail` (`{"reason": …}`), said for a person.
 */
export const REFUSALS: Record<string, string> = {
  credentials: 'wrong password',
  blocked: 'account blocked',
  no_role: 'no role on this deployment',
  throttled: 'too many attempts',
};

/** A refused sign-in's reason in words, or nothing for any other event. */
export function refusalOf(record: Record<string, unknown>): string | null {
  const detail = record.detail;
  const reason = detail && typeof detail === 'object' ? (detail as Record<string, unknown>).reason : undefined;
  if (typeof reason !== 'string' || !reason) return null;
  return REFUSALS[reason] ?? reason.replace(/_/g, ' ');
}

/**
 * An event's facts as the journal shows them: the reason in words as "Why"
 * (`reason`), and `detail` without it, so the reason is said once — "Why:
 * wrong password", never also "Details: reason: credentials". A detail that
 * held only the reason is then empty, and an empty fact is not shown.
 */
export function eventFacts(record: Record<string, unknown>): { reason: string | null; detail: unknown } {
  const reason = refusalOf(record);
  const detail = record.detail;
  if (!reason || !detail || typeof detail !== 'object' || Array.isArray(detail)) return { reason, detail };
  const { reason: _said, ...rest } = detail as Record<string, unknown>;
  return { reason, detail: Object.keys(rest).length ? rest : null };
}

/** What happened, said as the journal's badge and its entry: the refusal's reason after it. */
export function eventState(record: Record<string, unknown>): { label: string; tone: StatusTone } {
  const kind = String(record.kind);
  const event = EVENTS[kind] ?? { label: kind, tone: 'info' as const };
  // A journal row carries its reason in words already (`eventFacts`, which
  // takes it out of `detail`); a row read some other way still has it there.
  const why = kind === 'sign_in_failed' ? (typeof record.reason === 'string' && record.reason ? record.reason : refusalOf(record)) : null;
  return why ? { label: `${event.label} · ${why}`, tone: event.tone } : event;
}

/**
 * The journal's search: the address that was typed (only a refused sign-in
 * carries one), or the person the event is about, by address or name —
 * through the `user` relationship `donat_auth_event.yaml` declares.
 */
export function searchEvents(query: string): ListFilter[] {
  const text = query.trim();
  if (!text) return [];
  const like = (field: string): ListFilter => ({ field, op: 'contains', value: text });
  return [
    {
      or: [
        like('email'),
        { field: 'user', op: 'some', value: { or: [like('user_email'), like('user_alias')] } },
      ],
    },
  ];
}

/**
 * The sign-in journal (`donat.auth_event`, ADR api-surfaces/024): what happened
 * to whose account, and when. The engine writes it and nothing else does, so
 * the panel only reads it — no create, edit or delete, as the table grants
 * none. `operator` reads all of it (deploy/metadata's donat_auth_event.yaml).
 *
 * `user_id` is a relation to the people, so a person's own page lists their
 * events too. A refused sign-in for an address nobody has carries no person,
 * only the address that was typed — which is the point: somebody being
 * guessed at shows up here.
 */
function journalResource(): StandResource {
  return {
    name: 'journal',
    nav: 'Access',
    presentation: {
      description:
        'Every sign-in and refused sign-in, password change, connected application, device and access key, newest first. The engine writes it; nobody can change it.',
      emptyDescription:
        'The engine writes an entry at every sign-in, refused sign-in, password change, connected application, device and access key.',
      // Events in time, read rather than worked on: list-2's activity feed.
      layout: 'activity',
      at: 'at',
      title: 'user_id',
      subtitle: 'email',
      status: {
        label: 'What happened',
        covers: ['kind'],
        // A refused sign-in says why: "Sign-in refused · wrong password".
        of: eventState,
      },
      highlights: ['at', 'address', 'email'],
      // Found by the person or by the address typed, through `user`.
      searchLabel: 'Search by person or address',
      // "What happened last night" is one pick.
      timeRange: 'at',
      // An entry is read and the next one after it: beside the feed, not on a
      // page of its own (`?event=<id>`).
      inspect: 'event',
    },
    mapping: {
      table: JOURNAL_TABLE,
      selectFields: ['id: event_id', 'event_id', 'at', 'kind', 'user_id', 'email', 'client_id', 'key_id', 'address', 'detail'],
      derive: (row) => eventFacts(row),
      updatableFields: [],
      pkType: 'bigint',
      pkField: 'event_id',
      orderByField: 'at',
    },
    definition: defineResource('journal', {
      basePath: '/journal',
      label: { single: 'Event', plural: 'Sign-in journal' },
      data: { idField: 'event_id' },
      displayField: 'email',
      operations: { create: false, edit: false, delete: false },
      fields: (f) => ({
        event_id: f.string({ system: true, label: 'Event', meta: { kind: 'id' } }),
        at: f.dateTime({ system: true, label: 'When' }),
        // A known set of codes, each put into words: the list offers them as
        // a facet, and every screen says the words.
        kind: f.string({
          system: true,
          label: 'What happened',
          meta: { options: Object.fromEntries(Object.entries(EVENTS).map(([code, { label }]) => [code, label])) },
        }),
        user_id: f.relation({ to: 'users', system: true, label: 'Person' }),
        email: f.string({ system: true, label: 'Address typed' }),
        address: f.string({ system: true, label: 'From' }),
        client_id: f.string({ system: true, label: 'Application', meta: { kind: 'id' } }),
        key_id: f.string({ system: true, label: 'Access key', meta: { kind: 'id' } }),
        // A refused sign-in's reason in words, from `detail`.
        reason: f.string({ system: true, label: 'Why' }),
        detail: f.string({ system: true, label: 'Details' }),
      }),
      views: {
        list: {
          columns: ['user_id', 'kind', 'email', 'address', 'at'],
          requiredColumns: ['user_id', 'at'],
          searchField: 'email',
          search: (query: string) => searchEvents(query),
        },
      },
    }),
  };
}

const KEYS_TABLE = 'donat_auth_key';

/** A key row as `keyStatus` reads one (the account page's own list is camel-cased). */
function asKey(record: Record<string, unknown>) {
  const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null);
  return {
    id: String(record.key_id ?? record.id ?? ''),
    name: String(record.name ?? ''),
    createdAt: text(record.created_at),
    expiresAt: text(record.expires_at),
    lastUsedAt: text(record.last_used_at),
    revokeAt: text(record.revoke_at),
  };
}

/**
 * A key's state as the account page says it (`keyStatus`): Active, Expires in
 * N days, Stops <when> (a replaced key's grace), Expired, Revoked.
 */
export function keyState(record: Record<string, unknown>, now: number = Date.now()): { label: string; tone: StatusTone } {
  const status = keyStatus(asKey(record), now);
  switch (status.kind) {
    case 'revoked':
      return { label: 'Revoked', tone: 'neutral' };
    case 'expired':
      return { label: 'Expired', tone: 'negative' };
    case 'ending':
      return { label: `Stops ${formatWhen(status.at)}`, tone: 'waiting' };
    case 'expiring':
      return { label: expiresInLabel(status.days), tone: 'waiting' };
    default:
      return { label: 'Active', tone: 'positive' };
  }
}

/**
 * The access keys each person issued (`donat.auth_key`, ADR api-surfaces/023),
 * as the operator reads them (deploy/metadata's donat_auth_key.yaml): which
 * programs act as whom, until when, and when each was last used. Read-only —
 * the table grants the operator nothing else. A person issues, replaces and
 * revokes their own keys on their account page; a service account's key comes
 * from `donat auth key` at deploy time. Whether an operator may end someone
 * else's key is an open decision, and is not offered here.
 *
 * `user_id` is a relation to the people, so a person's page lists their keys.
 */
function keysResource(): StandResource {
  return {
    name: 'keys',
    // Not a screen of its own in the sidebar: a person's keys are read on
    // their page (the Access keys tab and card), and that card's "View all"
    // opens this list filtered to them.
    nav: false,
    presentation: {
      description:
        'The access keys people issued for programs that act as them: until when each works, and when it was last used. A key itself is never stored.',
      emptyDescription:
        'A person issues a key on their account page; a service account’s key is made with `donat auth key` at deploy time.',
      title: 'name',
      status: { label: 'Status', of: (record) => keyState(record) },
      highlights: ['expires_at', 'last_used_at', 'created_at'],
      related: {
        columns: ['name', 'created_at', 'expires_at', 'last_used_at'],
        note: 'Keys are issued by the person on their account page, or for a service account with `donat auth key` at deploy time.',
      },
      ended: (record) => keyEnded(keyStatus(asKey(record))),
    },
    mapping: {
      table: KEYS_TABLE,
      selectFields: ['id: key_id', 'key_id', 'user_id', 'name', 'user_role', 'created_at', 'expires_at', 'last_used_at', 'revoke_at'],
      updatableFields: [],
      pkType: 'uuid',
      pkField: 'key_id',
      aggregate: false,
      orderByField: 'created_at',
    },
    definition: defineResource('keys', {
      basePath: '/keys',
      label: { single: 'Access key', plural: 'Access keys' },
      data: { idField: 'key_id' },
      displayField: 'name',
      operations: { create: false, edit: false, delete: false },
      fields: (f) => ({
        name: f.string({ system: true, label: 'Name' }),
        user_id: f.relation({ to: 'users', system: true, label: 'Person' }),
        user_role: f.string({ system: true, label: 'Acts as' }),
        created_at: f.dateTime({ system: true, label: 'Created' }),
        expires_at: f.dateTime({ system: true, label: 'Works until' }),
        last_used_at: f.dateTime({ system: true, label: 'Last used' }),
        // Null while it works; a time to come is a replaced key's grace, so
        // the label says when it stops, past or to come — the badge says which.
        revoke_at: f.dateTime({ system: true, label: 'Stops working' }),
        key_id: f.string({ system: true, label: 'Key ID', meta: { kind: 'id' } }),
      }),
      views: {
        list: {
          columns: ['name', 'user_id', 'user_role', 'created_at', 'expires_at', 'last_used_at'],
          requiredColumns: ['name', 'expires_at'],
          searchField: 'name',
          sortTiebreaker: 'key_id',
        },
      },
    }),
  };
}

/**
 * The people resources, in the order somebody uses them: the person first,
 * then the invitation that lets them choose a password, then what happened
 * since — the three Access screens — then the keys that act as them, read on
 * a person's page rather than from the sidebar. Users comes first for a second reason — an
 * invitation's, an event's and a key's `user_id` is a relation to it, and a
 * relation resolves against a resource that is already registered.
 */
export function peopleResources(): StandResource[] {
  return [usersResource(), invitationsResource(), journalResource(), keysResource()];
}
