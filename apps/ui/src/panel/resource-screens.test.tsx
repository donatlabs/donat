import { fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { MemoryRouter, useLocation } from 'react-router';
import { deserializeResourceState } from '@refinest/react';
import { AppRoutes } from '../app';
import { Providers } from '../components/providers';
import { standsFromEnv } from '../stands';
import { EVENTS as JOURNAL_EVENTS } from '../stands/people';
import type { StatusOption } from '../stands/types';
import { MASK } from './ids';
import { recordTitles } from './presentation';
import { atDefaultView, contextScope, dayLabel, optionFacetFields, sameCondition, statusSelection, withStatus } from './resource-list';
import { fieldMeta, formatDateTime, recordName } from './resource-meta';

/**
 * The data screens — a resource's list, its record, the create and edit
 * dialogs — over the engine's own people (`stands/people.ts`), against a
 * stubbed engine that remembers what it was asked.
 */

const NOW = new Date();
const YESTERDAY = new Date(NOW.getTime() - 24 * 60 * 60 * 1000);

const ADA = {
  id: 'u-ada',
  user_id: 'u-ada',
  user_email: 'ada@example.test',
  user_alias: 'Ada Lovelace',
  user_role: 'support',
  tenant_id: null,
  blocked: false,
  created_at: '2026-11-28T10:00:00Z',
};
const GRACE = { ...ADA, id: 'u-grace', user_id: 'u-grace', user_email: 'grace@example.test', user_alias: 'Grace Hopper' };

const INVITATION = {
  id: '3f0c9a52-0d0e-4a57-9d6e-6f3b1f2a7c11',
  user_id: 'u-ada',
  purpose: 'recovery',
  expires_at: '2099-12-05T10:00:00Z',
  accepted_at: null,
  created_at: '2026-11-28T10:00:00Z',
};

const EVENTS = [
  { id: 2, event_id: 2, at: NOW.toISOString(), kind: 'sign_in', user_id: 'u-ada', email: 'ada@example.test', address: '10.0.0.1' },
  { id: 1, event_id: 1, at: YESTERDAY.toISOString(), kind: 'key_revoked', user_id: 'u-ada', email: null, address: null },
  { id: 3, event_id: 3, at: YESTERDAY.toISOString(), kind: 'sign_in_failed', user_id: null, email: 'nobody@example.test', address: '10.0.0.9' },
];

interface Sent {
  query: string;
  variables: Record<string, unknown>;
}

function Where(): React.ReactElement {
  const location = useLocation();
  return <output data-testid="location">{`${location.pathname}${location.search}`}</output>;
}

function mount(
  path: string,
  {
    users = [ADA, GRACE] as Record<string, unknown>[],
    events = EVENTS as Record<string, unknown>[],
    found = true,
    refuse = [] as string[],
  }: { users?: Record<string, unknown>[]; events?: Record<string, unknown>[]; found?: boolean; refuse?: string[] } = {},
) {
  const sent: Sent[] = [];
  const fetchStub = vi.fn<typeof fetch>(async (input, init) => {
    const url = String(input);
    const json = (body: unknown) =>
      new Response(JSON.stringify(body), { status: 200, headers: { 'content-type': 'application/json' } });
    if (url.includes('/auth/session')) {
      return json({
        authenticated: true,
        role: 'support',
        roles: ['support'],
        user: { id: 'u-olive', email: 'olive@example.test', name: 'Olive Operator', password: true },
      });
    }
    if (url.includes('/auth/providers')) return json({ password: true, signup: false, password_min_length: 12, sso: [] });
    const body = JSON.parse((init?.body as string) ?? '{}') as Sent;
    sent.push(body);
    const { query = '', variables = {} } = body;
    if (query.includes('PanelReadableRoots')) {
      const tables = ['donat_auth_user', 'donat_auth_invitation', 'donat_auth_event'];
      return json({ data: { __type: { fields: tables.flatMap((table) => [table, `${table}_by_pk`]).map((name) => ({ name })) } } });
    }
    if (query.includes('_aggregate')) return json({ data: { meta: { aggregate: { count: events.length } } } });
    if (query.includes('delete_donat_auth_user_by_pk(') && refuse.includes(String(variables.id))) {
      return json({ errors: [{ message: 'permission denied', extensions: { code: 'permission-error', path: '$' } }] });
    }
    const byId = (rows: Record<string, unknown>[]) => (found ? (rows.find((row) => row.id === variables.id) ?? null) : null);
    const data = query.includes('delete_donat_auth_user_by_pk(')
      ? { item: byId(users) }
      : query.includes('insert_donat_auth_invitation_one(')
        ? { item: { ...INVITATION, id: 'new-invitation-id', purpose: 'invitation' } }
        : query.includes('update_donat_auth_user_by_pk(')
          ? { item: ADA }
          : query.includes('donat_auth_user_by_pk(')
            ? { item: byId(users) }
            : query.includes('donat_auth_invitation_by_pk(')
              ? { item: found ? INVITATION : null }
              : query.includes('donat_auth_event_by_pk(')
                ? { item: found ? EVENTS[0] : null }
                : query.includes('donat_auth_invitation(')
                  ? { items: [INVITATION] }
                  : query.includes('donat_auth_event(')
                    ? { items: events }
                    : query.includes('donat_auth_user(')
                      ? { items: query.includes('_in') && Array.isArray(variables.ids) ? users.filter((u) => (variables.ids as unknown[]).includes(u.id)) : users }
                      : { items: [] };
    return json({ data });
  });
  vi.stubGlobal('fetch', fetchStub);
  const platform = standsFromEnv(undefined, { graphqlUrl: '/v1/graphql', role: 'support' });
  render(
    <MemoryRouter initialEntries={[path]}>
      <Providers stands={platform}>
        <AppRoutes />
        <Where />
      </Providers>
    </MemoryRouter>,
  );
  return sent;
}

const location = () => screen.getByTestId('location').textContent ?? '';

/** Base UI opens a menu on a pointer press, not on a synthetic click alone. */
function openMenu(trigger: HTMLElement): void {
  fireEvent.pointerDown(trigger, { button: 0, pointerType: 'mouse' });
  fireEvent.mouseDown(trigger, { button: 0 });
  fireEvent.click(trigger);
}

/** The desktop table (the phone list holds the same rows, hidden by CSS). */
async function table(): Promise<HTMLElement> {
  const frame = await screen.findByTestId('resource-table', undefined, { timeout: 5000 });
  return frame.querySelector('table') as HTMLElement;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('the sign-in journal, naming who', () => {
  const refused = (id: number, email: string) => ({
    id,
    event_id: id,
    at: NOW.toISOString(),
    kind: 'sign_in_failed',
    user_id: 'u-ada',
    email,
    address: '10.0.0.9',
  });
  const entry = async (id: number) => {
    const feed = await screen.findByTestId('activity', undefined, { timeout: 5000 });
    await waitFor(() => expect(within(feed).getAllByText('Sign-in refused').length).toBeGreaterThan(0));
    const items = [...feed.querySelectorAll('li')];
    // Wait for the person to be named — by name, as their page titles them —
    // then read the row the event is.
    await waitFor(() => expect(items.some((item) => item.textContent?.includes('Ada Lovelace'))).toBe(true));
    return items[items.length - 1 - (id - 1)]!.textContent ?? '';
  };
  const count = (text: string, needle: string) => text.toLowerCase().split(needle.toLowerCase()).length - 1;

  /** Regression: "Sign-in refused · operator@example.com · operator@example.com". */
  it('names the person once, and not again by the address that is their own, whatever its case', async () => {
    mount('/journal', { events: [refused(1, 'ADA@Example.test')] });
    const text = await entry(1);
    expect(count(text, 'Ada Lovelace')).toBe(1);
    expect(count(text, 'ada@example.test')).toBe(0);
  });

  it('says the address typed beside the person when it is another', async () => {
    mount('/journal', { events: [refused(1, 'typo@example.test')] });
    const text = await entry(1);
    expect(count(text, 'Ada Lovelace')).toBe(1);
    expect(text).toContain('typo@example.test');
  });
});

describe('a list a role only reads (the sign-in journal)', () => {
  it('is laid out as an activity feed by day, with nothing to select', async () => {
    mount('/journal');
    const feed = await screen.findByTestId('activity', undefined, { timeout: 5000 });
    await waitFor(() => expect(within(feed).getByText('Signed in')).toBeDefined());
    expect(within(feed).getByRole('region', { name: 'Today' })).toBeDefined();
    expect(within(feed).getByRole('region', { name: 'Yesterday' })).toBeDefined();
    expect(within(feed).getByText('Access key revoked')).toBeDefined();
    // A refusal for an address nobody has names the address that was typed.
    expect(within(feed).getByText('Sign-in refused').closest('li')?.textContent).toContain('nobody@example.test');
    // No delete, so no selection and no bulk bar; no row menu that only opens.
    expect(screen.queryAllByRole('checkbox')).toHaveLength(0);
    expect(screen.queryByRole('region', { name: 'Bulk actions' })).toBeNull();
    expect(screen.queryByRole('button', { name: /actions for/i })).toBeNull();
  });

  it('filters by what happened, through the kinds the stand declares', async () => {
    const sent = mount('/journal');
    const facet = await screen.findByRole('button', { name: /^what happened$/i }, { timeout: 5000 });
    openMenu(facet);
    fireEvent.click(await screen.findByRole('menuitemcheckbox', { name: 'Sign-in refused' }));
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('donat_auth_event(')).at(-1);
      expect(asked?.variables.where).toEqual({ kind: { _in: ['sign_in_failed'] } });
    });
  });

  it('says where its entries come from when there are none', async () => {
    mount('/journal', { events: [] });
    await waitFor(() => expect(screen.getByText('No sign-in journal yet')).toBeDefined(), { timeout: 5000 });
    expect(screen.getByText(/The engine writes an entry at every sign-in/)).toBeDefined();
  });
});

describe('a list a role manages (users)', () => {
  it('selects rows only where there is a bulk action, with table-1’s minus for some of a page', async () => {
    mount('/users');
    const frame = await table();
    await waitFor(() => expect(within(frame).getByText('Ada Lovelace')).toBeDefined(), { timeout: 5000 });
    fireEvent.click(within(frame).getByRole('checkbox', { name: 'Select Ada Lovelace' }));
    await waitFor(() => expect(screen.getByRole('region', { name: 'Bulk actions' })).toBeDefined());
    expect(screen.getByTestId('select-page-some')).toBeDefined();
    expect(screen.getByTestId('list-pager').textContent).toContain('1 of 2 on this page selected');
  });

  it('drops the selection when the page changes', async () => {
    mount('/users?users.size=2');
    const frame = await table();
    await waitFor(() => expect(within(frame).getByText('Ada Lovelace')).toBeDefined(), { timeout: 5000 });
    fireEvent.click(within(frame).getByRole('checkbox', { name: 'Select Ada Lovelace' }));
    await waitFor(() => expect(screen.getByRole('region', { name: 'Bulk actions' })).toBeDefined());
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(screen.queryByRole('region', { name: 'Bulk actions' })).toBeNull());
  });

  it('offers Open, Edit, Copy user ID, the stand’s actions and — last, after a separator — Delete in the row menu', async () => {
    mount('/users');
    const frame = await table();
    const trigger = await within(frame).findByRole('button', { name: 'Actions for Ada Lovelace' }, { timeout: 5000 });
    openMenu(trigger);
    const items = await screen.findAllByRole('menuitem');
    // The key's own label names what is copied; a person's actions (#116)
    // follow it, and Delete stays last.
    expect(items.map((item) => item.textContent)).toEqual([
      'Open',
      'Edit',
      'Copy user ID',
      'New sign-in link',
      'Block',
      'Delete user',
    ]);
  });

  it('asks for the name typed before deleting a person, and says what deleting does', async () => {
    const sent = mount('/users');
    const frame = await table();
    openMenu(await within(frame).findByRole('button', { name: 'Actions for Ada Lovelace' }, { timeout: 5000 }));
    fireEvent.click(await screen.findByRole('menuitem', { name: 'Delete user' }));
    const dialog = await screen.findByTestId('delete-dialog');
    expect(dialog.textContent).toContain('they can no longer sign in');
    expect(dialog.textContent).toContain('This cannot be undone.');
    const action = within(dialog).getByRole('button', { name: 'Delete user' });
    expect(action).toBeDisabled();
    fireEvent.change(within(dialog).getByRole('textbox'), { target: { value: 'Ada Lovelace' } });
    expect(action).not.toBeDisabled();
    fireEvent.click(action);
    await waitFor(() =>
      expect(sent.some((body) => (body.query ?? '').includes('delete_donat_auth_user_by_pk(') && body.variables.id === 'u-ada')).toBe(true),
    );
  });

  it('lists what a bulk delete removes', async () => {
    mount('/users');
    const frame = await table();
    await waitFor(() => expect(within(frame).getByText('Grace Hopper')).toBeDefined(), { timeout: 5000 });
    fireEvent.click(within(frame).getByRole('checkbox', { name: 'Select every row on this page' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
    const dialog = await screen.findByTestId('delete-dialog');
    const doomed = within(dialog).getByRole('list', { name: 'The users to delete' });
    expect(within(doomed).getAllByRole('listitem').map((item) => item.textContent)).toEqual(['Ada Lovelace', 'Grace Hopper']);
    expect(within(dialog).getByRole('button', { name: 'Delete 2 users' })).toBeDisabled();
    expect(dialog.textContent).toContain('2 users');
  });

  /**
   * Regression: after Ada went and Grace was refused, the dialog still said
   * "Delete 2 users", and trying again sent Ada's delete a second time.
   */
  it('keeps only what is left after a refused delete, so trying again never deletes twice', async () => {
    const sent = mount('/users', { refuse: ['u-grace'] });
    const deletes = () =>
      sent.filter((body) => (body.query ?? '').includes('delete_donat_auth_user_by_pk(')).map((body) => body.variables.id);
    const frame = await table();
    await waitFor(() => expect(within(frame).getByText('Grace Hopper')).toBeDefined(), { timeout: 5000 });
    fireEvent.click(within(frame).getByRole('checkbox', { name: 'Select every row on this page' }));
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
    const dialog = await screen.findByTestId('delete-dialog');
    fireEvent.change(within(dialog).getByRole('textbox'), { target: { value: '2 users' } });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Delete 2 users' }));

    expect((await within(dialog).findByTestId('delete-dialog-error')).textContent).toContain('1 of 2 were deleted before it');
    expect(deletes()).toEqual(['u-ada', 'u-grace']);
    // What is left, and only that, is named, counted and asked for.
    const doomed = within(dialog).getByRole('list', { name: 'The user to delete' });
    expect(within(doomed).getAllByRole('listitem').map((item) => item.textContent)).toEqual(['Grace Hopper']);
    const again = within(dialog).getByRole('button', { name: 'Delete user' });
    expect(again).toBeDisabled();
    fireEvent.change(within(dialog).getByRole('textbox'), { target: { value: 'Grace Hopper' } });
    fireEvent.click(again);

    await waitFor(() => expect(deletes()).toEqual(['u-ada', 'u-grace', 'u-grace']));
  });
});

describe('a list on a phone (invitations)', () => {
  /** Regression: each invitation's person was named by their address alone. */
  it('names each invitation by its person — name, then the address — the way the people list does', async () => {
    mount('/invitations');
    const frame = await table();
    const name = await within(frame).findByRole('link', { name: 'Ada Lovelace' }, { timeout: 5000 });
    // The name still opens the invitation, not the person.
    expect(name.getAttribute('href')).toBe(`/invitations/${INVITATION.id}`);
    expect(within(frame).getByText('ada@example.test · Password recovery')).toBeDefined();
    expect(within(frame).getAllByText('AL').length).toBeGreaterThan(0);
  });

  it('keeps the columns the stand requires as a line under the name', async () => {
    mount('/invitations');
    const facts = await screen.findAllByTestId('row-facts', undefined, { timeout: 5000 });
    expect(facts[0]?.textContent).toContain('Expires');
    // The purpose is said in words under the person, after their address
    // (PersonCell's second line), not as its code.
    await waitFor(() => expect(screen.getAllByText(/ · Password recovery$/).length).toBeGreaterThan(0));
    expect(screen.queryByText('recovery')).toBeNull();
  });

  /**
   * Regression: every invitation's checkbox, menu and delete dialog said its
   * purpose ("Select Password recovery"), so nobody could tell whose went.
   */
  it('names each row by its person and its purpose, in its checkbox, its menu and the delete dialog', async () => {
    mount('/invitations');
    const frame = await table();
    const checkbox = await within(frame).findByRole(
      'checkbox',
      { name: 'Select Ada Lovelace, Password recovery' },
      { timeout: 5000 },
    );
    const menu = within(frame).getByRole('button', { name: 'Actions for Ada Lovelace, Password recovery' });
    expect(menu).toBeDefined();
    fireEvent.click(checkbox);
    fireEvent.click(await screen.findByRole('button', { name: 'Delete' }));
    const dialog = await screen.findByTestId('delete-dialog');
    const doomed = within(dialog).getByRole('list', { name: 'The invitation to delete' });
    await waitFor(() =>
      expect(within(doomed).getAllByRole('listitem').map((item) => item.textContent)).toEqual(['Ada Lovelace, Password recovery']),
    );
    // Nowhere in what names it is the invitation's id, which is its secret.
    expect(dialog.textContent).not.toContain(INVITATION.id);
  });

  it('filters by a declared status, as the condition that state is', async () => {
    const sent = mount('/invitations');
    openMenu(await screen.findByRole('button', { name: /^status/i }, { timeout: 5000 }));
    // It opens on Waiting (the list's default); Accepted instead of it.
    const waiting = await screen.findByRole('menuitemcheckbox', { name: 'Waiting' });
    await waitFor(() => expect(waiting.getAttribute('aria-checked')).toBe('true'));
    fireEvent.click(waiting);
    await waitFor(() => expect(waiting.getAttribute('aria-checked')).toBe('false'));
    fireEvent.click(await screen.findByRole('menuitemcheckbox', { name: 'Accepted' }));
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('donat_auth_invitation(')).at(-1);
      expect(asked?.variables.where).toEqual({ accepted_at: { _is_null: false } });
    });
  });

  it('opens on the links still waiting, and shows every one on request', async () => {
    const sent = mount('/invitations');
    const facet = await screen.findByRole('button', { name: /^status/i }, { timeout: 5000 });
    await waitFor(() => expect(facet.textContent).toContain('Waiting'));
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('List_donat_auth_invitation')).at(-1);
      expect(JSON.stringify(asked?.variables.where)).toMatch(
        /^\{"_and":\[\{"accepted_at":\{"_is_null":true\}\},\{"expires_at":\{"_gte":"[^"]+"\}\}\]\}$/,
      );
    });
    // No list was read before the default was in place: none asked for every invitation.
    expect(
      sent.filter((body) => (body.query ?? '').includes('List_donat_auth_invitation') && !body.variables.where),
    ).toEqual([]);
    // At the default there is nothing to reset, and every link is one click away.
    expect(screen.queryByRole('button', { name: /^reset/i })).toBeNull();
    fireEvent.click(screen.getByTestId('list-show-all'));
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('List_donat_auth_invitation')).at(-1);
      expect(asked?.variables.where).toBeUndefined();
    });
    expect(facet.textContent).not.toContain('Waiting');
    // Reset goes back to how the list opens.
    fireEvent.click(await screen.findByRole('button', { name: /^reset/i }));
    await waitFor(() => expect(facet.textContent).toContain('Waiting'));
  });

  it('says an expiry in words, the moment in its tooltip', async () => {
    // Every invitation, on purpose: the empty `and` "Show all" writes.
    mount('/invitations?invitations.filters=eyJ2IjoxLCJmaWx0ZXJzIjpbeyJhbmQiOltdfV19');
    const frame = await table();
    const expiry = await within(frame).findByTestId('expiry', undefined, { timeout: 5000 });
    expect(expiry.textContent).toMatch(/^Expires in \d+ days$/);
    expect(expiry.getAttribute('datetime')).toBe(new Date(INVITATION.expires_at).toISOString());
  });

  it('filters people by a state worked out from related rows, through the relationships', async () => {
    const sent = mount('/users');
    openMenu(await screen.findByRole('button', { name: /^status$/i }, { timeout: 5000 }));
    const offered = (await screen.findAllByRole('menuitemcheckbox')).map((item) => item.textContent);
    expect(offered).toEqual(['Invited', 'Invitation expired', 'Active', 'Blocked']);
    fireEvent.click(screen.getByRole('menuitemcheckbox', { name: 'Invited' }));
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('donat_auth_user(')).at(-1);
      const where = JSON.stringify(asked?.variables.where);
      // Not blocked, never signed in, and holding an operator's link that still works.
      expect(where).toContain('{"blocked":{"_eq":false}}');
      expect(where).toContain('{"_not":{"events":{"kind":{"_in":["sign_in","sign_in_sso","invitation_accepted"]}}}}');
      expect(where).toMatch(/\{"invitations":\{"_and":\[\{"accepted_at":\{"_is_null":true\}\},\{"purpose":\{"_eq":"invitation"\}\},\{"expires_at":\{"_gte":"[^"]+"\}\}\]\}\}/);
    });
  });

  it('names the record a list is filtered to, and lets the filter go', async () => {
    const href = (await import('./resource-show')).filteredListHref('/invitations', 'invitations', {
      field: 'user_id',
      op: 'eq',
      value: 'u-ada',
    });
    const sent = mount(href);
    const chip = await screen.findByRole('button', { name: /stop showing only those for this for/i }, { timeout: 5000 });
    // The person as their own page titles them: by name, not address.
    await waitFor(() => expect(chip.textContent).toContain('Ada Lovelace'));
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('donat_auth_invitation(')).at(-1);
      expect(asked?.variables.where).toEqual({ user_id: { _eq: 'u-ada' } });
    });
    fireEvent.click(chip);
    // Let go, on a list that opens on the waiting links, it is every link —
    // "every row" on purpose, so the default is not written back over it.
    await waitFor(() => {
      const asked = sent.filter((body) => (body.query ?? '').includes('List_donat_auth_invitation')).at(-1);
      expect(asked?.variables.where).toBeUndefined();
    });
    const state = deserializeResourceState(new URL(location(), 'http://panel').searchParams, {
      resource: 'invitations',
      defaults: { filters: [], sort: [], page: 1, pageSize: 10, search: '', visibleColumns: null },
    });
    expect(state.filters).toEqual([{ and: [] }]);
  });
});

describe('a record', () => {
  /** Regression: the breadcrumb named Ada by her address while her page said "Ada Lovelace". */
  it('is named in the breadcrumb as its own page titles it', async () => {
    mount('/users/u-ada');
    await screen.findByRole('heading', { level: 1, name: /Ada Lovelace/ }, { timeout: 5000 });
    const crumbs = screen.getByTestId('header-breadcrumbs');
    await waitFor(() => expect(crumbs.textContent).toContain('Ada Lovelace'));
    expect(crumbs.textContent).not.toContain('ada@example.test');
  });

  /** Regression: "Blocked: No" in the details, under the header's Active badge. */
  it('does not repeat in its details a field its status badge already says', async () => {
    mount('/users/u-ada');
    await screen.findByRole('heading', { level: 1, name: /Ada Lovelace/ }, { timeout: 5000 });
    const terms = [...document.querySelectorAll('dl dt')].map((term) => term.textContent);
    expect(terms).toContain('Email');
    expect(terms).not.toContain('Blocked');
    expect(screen.getAllByText('Active').length).toBeGreaterThan(0);
  });

  it('keeps a covered field out of an event’s details too, which its badge says in words', async () => {
    mount('/journal/2');
    await screen.findAllByText('Signed in', undefined, { timeout: 5000 });
    const terms = [...document.querySelectorAll('dl dt')].map((term) => term.textContent);
    expect(terms).toContain('From');
    expect(terms).not.toContain('What happened');
  });

  it('keeps unpinned actions, Copy ID and Delete under one More, one Edit label, and the details once', async () => {
    mount('/users/u-ada');
    const more = await screen.findByRole('button', { name: 'More actions' }, { timeout: 5000 });
    expect(screen.queryByRole('button', { name: /^delete/i })).toBeNull();
    expect(screen.queryByText('Change')).toBeNull();
    // The header's Edit and the details' pencil are both called Edit.
    expect(screen.getAllByRole('link', { name: 'Edit' }).length).toBe(2);
    // On a phone the details are a tab, not a second card in the overview.
    expect(screen.getAllByRole('heading', { name: 'Details' })).toHaveLength(1);
    openMenu(more);
    const items = await screen.findAllByRole('menuitem');
    // One "…": the stand's unpinned action (Block), the key, then Delete.
    expect(items.map((item) => item.textContent)).toEqual(['Block', 'Copy user ID', 'Delete user']);
    // The pinned one is a button of its own.
    expect(screen.getByRole('button', { name: 'New sign-in link' })).toBeDefined();
  });

  it('masks an invitation’s id, which is its secret', async () => {
    mount(`/invitations/${INVITATION.id}`);
    await screen.findByRole('button', { name: 'Show invitation' }, { timeout: 5000 });
    expect(screen.queryByText(INVITATION.id)).toBeNull();
    expect(screen.getAllByText(MASK).length).toBeGreaterThan(0);
    // Nowhere else either: not in text an exact match would miss, and not in
    // what assistive technology or a hover reads (`aria-label`, `title`).
    // The screen, without this test's own address probe (`Where`).
    const page = document.body.cloneNode(true) as HTMLElement;
    page.querySelector('[data-testid="location"]')?.remove();
    expect(page.textContent).not.toContain(INVITATION.id);
    const said = [...page.querySelectorAll('*')].flatMap((element) =>
      ['aria-label', 'aria-description', 'title', 'alt', 'placeholder']
        .map((name) => element.getAttribute(name))
        .filter((value): value is string => value !== null),
    );
    expect(said.length).toBeGreaterThan(0);
    expect(said.filter((value) => value.includes(INVITATION.id))).toEqual([]);
    // Who it is for is a person — avatar, name, address — leading to their record.
    const person = await screen.findAllByRole('link', { name: 'Ada Lovelace' });
    // (The breadcrumb's current page names the invitation by its person too,
    // as a link to nowhere: the person's own link is the anchor.)
    expect(person.find((link) => link.tagName === 'A')?.getAttribute('href')).toBe('/users/u-ada');
    expect(screen.getAllByText('AL').length).toBeGreaterThan(0);
  });

  /** Regression: the Details column wrapped "operator@example.co" / "m". */
  it('wraps an address only at its "@" and dots, in the details and under the name', async () => {
    mount('/users/u-ada');
    await screen.findByRole('button', { name: 'More actions' }, { timeout: 5000 });
    const shown = [...document.querySelectorAll<HTMLElement>('span.break-normal')].filter(
      (element) => element.textContent === 'ada@example.test',
    );
    expect(shown.length).toBeGreaterThanOrEqual(2);
    for (const address of shown) {
      expect(address.className).not.toMatch(/break-(all|words)/);
      expect([...address.querySelectorAll(':scope > span')].map((piece) => piece.textContent)).toEqual(['ada@', 'example', '.test']);
    }
  });

  it('gives a user’s id to copy, whole', async () => {
    mount('/users/u-ada');
    await screen.findByRole('button', { name: 'More actions' }, { timeout: 5000 });
    expect(screen.getAllByRole('button', { name: 'Copy user id' }).length).toBeGreaterThan(0);
  });

  it('links its related card to the list filtered by it, and opens a related row on click', async () => {
    mount('/users/u-ada');
    const card = await screen.findByTestId('related-invitations', undefined, { timeout: 5000 });
    const viewAll = await within(card).findByRole('link', { name: 'View all' });
    const url = new URL(viewAll.getAttribute('href') ?? '', 'http://panel.test');
    expect(url.pathname).toBe('/invitations');
    const state = deserializeResourceState(url.searchParams, {
      resource: 'invitations',
      defaults: { filters: [], sort: [], page: 1, pageSize: 10, search: '', visibleColumns: null },
    });
    expect(state.filters).toEqual([{ field: 'user_id', op: 'eq', value: 'u-ada' }]);
    const row = within(card).getByText('Password recovery').closest('tr') as HTMLElement;
    fireEvent.click(row);
    await waitFor(() => expect(location()).toBe(`/invitations/${INVITATION.id}`));
  });

  /**
   * Regression: the route reused the record page, so the Invitations tab
   * stayed chosen on the invitation, which has no such tab — no tab, no panel.
   */
  it('opens a row followed from a related tab on its overview, never on a tab it does not have', async () => {
    mount('/users/u-ada');
    fireEvent.click(await screen.findByRole('tab', { name: 'Invitations' }, { timeout: 5000 }));
    const panel = await screen.findByRole('tabpanel');
    const row = (await within(panel).findByText('Password recovery')).closest('tr') as HTMLElement;
    fireEvent.click(row);

    await waitFor(() => expect(location()).toBe(`/invitations/${INVITATION.id}`));
    await waitFor(() => expect(screen.getByRole('tab', { name: 'Overview' })).toHaveAttribute('aria-selected', 'true'), {
      timeout: 5000,
    });
    expect(screen.getByRole('tabpanel')).toBeDefined();
  });

  it('says a record that is not there is not there, with a way back', async () => {
    const sent = mount('/users/u-nobody', { found: false });
    // Once the engine has answered, not only before it is asked: the
    // provider's `record-not-found` is "no such user", never "could not be loaded".
    await waitFor(() => expect(sent.some((body) => (body.query ?? '').includes('donat_auth_user_by_pk('))).toBe(true), {
      timeout: 5000,
    });
    const missing = await screen.findByTestId('not-found', undefined, { timeout: 5000 });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByText(/could not be loaded/)).toBeNull();
    expect(screen.getByTestId('not-found')).toBe(missing);
    expect(missing.textContent).toContain('No such user');
    expect(within(missing).getByRole('link', { name: 'Back to users' }).getAttribute('href')).toBe('/users');
  });

  it('shows a skeleton of itself while it loads', async () => {
    mount('/users/u-ada');
    expect(await screen.findByTestId('record-loading')).toBeDefined();
  });
});

describe('making and changing a record', () => {
  it('returns to the record after a save, and reads it again', async () => {
    const sent = mount('/users/u-ada/edit');
    await waitFor(() => expect(screen.getByLabelText(/^role/i)).toBeDefined(), { timeout: 5000 });
    fireEvent.change(screen.getByLabelText(/^role/i), { target: { value: 'auditor' } });
    const reads = () =>
      sent.filter((body) => /donat_auth_user_by_pk\(/.test(body.query ?? '') && !/^\s*mutation/.test(body.query ?? '')).length;
    fireEvent.click(screen.getByRole('button', { name: /^save$/i }));
    await waitFor(() =>
      expect(sent.some((body) => (body.query ?? '').includes('update_donat_auth_user_by_pk('))).toBe(true),
    );
    const before = reads();
    await waitFor(() => expect(location()).toBe('/users/u-ada'));
    // The record page is drawn from what the engine has now, not from the form.
    await waitFor(() => expect(reads()).toBeGreaterThan(before), { timeout: 5000 });
    expect(await screen.findByRole('button', { name: 'More actions' }, { timeout: 5000 })).toBeDefined();
  });

  it('shows a new invitation’s link once, to copy, instead of sending the person to the record', async () => {
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    mount('/users/u-ada');
    fireEvent.click(await screen.findByRole('button', { name: /new invitation/i }, { timeout: 5000 }));
    fireEvent.click(await screen.findByRole('button', { name: /^create$/i }));
    const shown = await screen.findByTestId('created-value');
    // Drawn as dialog-1's copy-link row (`CopyField`), the one way every
    // dialog shows a link made once.
    expect((shown as HTMLInputElement).value).toBe(`${window.location.origin}/invitation/new-invitation-id`);
    fireEvent.click(screen.getByRole('button', { name: 'Copy the invitation link' }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(`${window.location.origin}/invitation/new-invitation-id`));
    fireEvent.click(screen.getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(screen.queryByTestId('created-value')).toBeNull());
    expect(location()).toBe('/users/u-ada');
  });
});

describe('an address nothing answers', () => {
  it('is a page that says so, with a way back', async () => {
    mount('/nowhere');
    const missing = await screen.findByTestId('not-found', undefined, { timeout: 5000 });
    expect(missing.textContent).toContain('No such page');
  });
});

describe('the declarations the screens read', () => {
  const OPTIONS: StatusOption[] = [
    {
      label: 'Waiting',
      tone: 'waiting',
      where: (now) => ({ and: [{ field: 'accepted_at', op: 'isNull' }, { field: 'expires_at', op: 'gte', value: now.toISOString() }] }),
    },
    { label: 'Accepted', tone: 'positive', where: () => ({ field: 'accepted_at', op: 'isNotNull' }) },
    {
      label: 'Expired',
      tone: 'neutral',
      where: (now) => ({ and: [{ field: 'accepted_at', op: 'isNull' }, { field: 'expires_at', op: 'lt', value: now.toISOString() }] }),
    },
  ];

  it('knows a status picked yesterday as the same status today', () => {
    const picked = withStatus([], OPTIONS, [2, 0], new Date('2026-11-29T08:00:00Z'));
    expect(statusSelection(picked, OPTIONS)).toEqual({ at: 0, picked: [0, 2] });
    // Waiting and Expired differ only by the comparison, which is not a moment.
    expect(sameCondition(OPTIONS[0]!.where(new Date()), OPTIONS[2]!.where(new Date()))).toBe(false);
    expect(withStatus(picked, OPTIONS, [])).toEqual([]);
  });

  it('keeps the other filters when the status changes', () => {
    const other = { field: 'user_id', op: 'eq', value: 'u-ada' };
    const next = withStatus([other], OPTIONS, [1]);
    expect(next).toEqual([other, { or: [{ field: 'accepted_at', op: 'isNotNull' }] }]);
  });

  it('offers a field of declared words as a facet once, by the status facet when it is the status', () => {
    const status = fieldMeta('status', { kind: 'string', meta: { options: { awaiting_payment: 'Awaiting payment' } } });
    const purpose = fieldMeta('purpose', { kind: 'string', meta: { options: { recovery: 'Password recovery' } } });
    expect(optionFacetFields([status, purpose], new Set(['status'])).map((field) => field.name)).toEqual(['purpose']);
    expect(optionFacetFields([status, purpose], new Set()).map((field) => field.name)).toEqual(['status', 'purpose']);
  });

  it('reads declared id, secret and option fields', () => {
    expect(fieldMeta('id', { kind: 'string', meta: { kind: 'secret' } }).kind).toBe('secret');
    expect(fieldMeta('user_id', { kind: 'string', meta: { kind: 'id' } }).kind).toBe('id');
    // Only a string can be declared one: a relation stays a relation.
    expect(fieldMeta('user_id', { kind: 'relation', meta: { kind: 'id', to: 'users' } }).kind).toBe('relation');
    expect(fieldMeta('purpose', { kind: 'string', meta: { options: { recovery: 'Password recovery', n: 1 } } }).options).toEqual({
      recovery: 'Password recovery',
    });
  });

  /** An invitation's id is the secret that sets a password: never a name, which ends up in labels. */
  it('never names a record by a secret field, display field or key', () => {
    const secretKeyed = {
      name: 'tokens',
      displayField: 'token',
      fields: {
        id: { kind: 'string', meta: { kind: 'secret' } },
        token: { kind: 'string', meta: { kind: 'secret' } },
        label: { kind: 'string' },
      },
    } as unknown as Parameters<typeof recordName>[1];
    expect(recordName({ id: 's3cr3t-id', token: 's3cr3t-token', label: 'x' }, secretKeyed)).toBe('');
    const plain = { name: 'pets', displayField: 'name', fields: { id: { kind: 'string' }, name: { kind: 'string' } } } as unknown as Parameters<
      typeof recordName
    >[1];
    expect(recordName({ id: 'p-1', name: '' }, plain)).toBe('p-1');
    expect(recordName({ id: 'p-1', name: 'Luna' }, plain)).toBe('Luna');
  });

  it('names a record whose display field is a time as a person reads that time', () => {
    const samples = {
      name: 'traffic',
      displayField: 'period_start',
      fields: { id: { kind: 'string' }, period_start: { kind: 'dateTime' } },
    } as unknown as Parameters<typeof recordName>[1];
    const name = recordName({ id: 'u-1', period_start: '2026-11-30T22:00:00+00:00' }, samples);
    expect(name).not.toContain('T22:00:00');
    expect(name).toBe(formatDateTime('2026-11-30T22:00:00+00:00'));
    // And as the list's title, which a stand's presentation names.
    const { title } = recordTitles({ id: 'u-1', period_start: '2026-11-30T22:00:00+00:00' }, samples, { title: 'period_start' } as never);
    expect(title).toBe(formatDateTime('2026-11-30T22:00:00+00:00'));
  });

  it('reads a routine journal event as information, never as a failure', () => {
    for (const routine of ['sign_out_everywhere', 'application_ended', 'key_rotated', 'key_revoked', 'upstream_disconnected']) {
      expect(JOURNAL_EVENTS[routine]?.tone).toBe('info');
    }
    expect(JOURNAL_EVENTS.sign_in_failed?.tone).toBe('negative');
  });

  it('heads a day of activity Today, Yesterday, or with its date', () => {
    const now = new Date(2026, 10, 30, 12);
    expect(dayLabel(new Date(2026, 10, 30, 1), now)).toBe('Today');
    expect(dayLabel(new Date(2026, 10, 29, 23), now)).toBe('Yesterday');
    expect(dayLabel(new Date(2026, 10, 20, 9), now)).not.toMatch(/Today|Yesterday/);
  });
});



describe('the scope of a section of the record a stand is about', () => {
  it('is a relation to that resource equal to the chosen record, and nothing else', () => {
    const org = fieldMeta('organization_id', { kind: 'relation', meta: { to: 'organizations' } } as never);
    const author = fieldMeta('created_by', { kind: 'relation', meta: { to: 'people' } } as never);
    const scope = { field: 'organization_id', op: 'eq', value: 'o-1' };
    const picked = { field: 'created_by', op: 'eq', value: 'u-1' };
    expect(contextScope([scope, picked], [org, author], 'organizations', 'o-1')).toEqual([scope]);
    expect(contextScope([scope, picked], [org, author], undefined, 'o-1')).toEqual([]);
    expect(contextScope([{ ...scope, op: 'in', value: ['o-1'] }], [org, author], 'organizations', 'o-1')).toEqual([]);
    // Another organization than the chosen one — an old link, a choice in
    // the relation facet — stays a chip the person can see and remove.
    expect(contextScope([scope], [org, author], 'organizations', 'o-2')).toEqual([]);
    // Until the chosen one is known, nothing is hidden.
    expect(contextScope([scope], [org, author], 'organizations', undefined)).toEqual([]);
  });
});

describe('a section with a default view', () => {
  it('is at its default view with the scope there, so Reset is not offered', () => {
    const scope = { field: 'organization_id', op: 'eq', value: 'o-1' };
    const open = { field: 'status', op: 'eq', value: 'queued' };
    const presentation = { defaultView: { filters: () => [open], empty: '' } } as never;
    const list = (value: unknown[]) => ({ filters: { search: '', value } }) as never;
    expect(atDefaultView(list([scope, open]), presentation, [scope])).toBe(true);
    expect(atDefaultView(list([scope, open]), presentation)).toBe(false);
    expect(atDefaultView(list([scope]), presentation, [scope])).toBe(false);
  });
});
