import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { ApprovalsScreen, dayLabel, returnedOf } from './agent-approvals';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';
import { formatWhen } from './format';
import { RefreshProvider, createRefreshBus } from './refresh';
import { notify } from './notify';

let at = '';
function Location() {
  const location = useLocation();
  at = `${location.pathname}${location.search}`;
  return null;
}

/**
 * The Approvals screen: an approver's inbox from `list_pending_calls`, decided
 * through `approve_call` and `reject_call`, and the requester's own calls from
 * `list_my_calls` with what became of each.
 */

const APPROVER = ['list_pending_calls', 'approve_call', 'reject_call'];
const REQUESTER = ['list_my_calls', 'mark_pet_sold'];

const WAITING = {
  id: '0b5e6a0e-3d0c-4b8e-9a51-2f0f6c1d7e42',
  tool: 'mark_pet_sold',
  arguments: { pet_id: 2, price: 420 },
  requested_by: { role: 'staff', subject: '951b23a6-7122-46a9-9bca-df79b7da5635' },
  requested_at: '2026-11-29T13:27:58Z',
  expires_at: '2026-12-06T13:27:58Z',
  condition: 'the pet is sold at 400 dollars or more',
};

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The inbox's table as it is now (the phone list under it repeats every call). */
const inboxNow = () => within(screen.getByTestId('approvals-inbox')).getByRole('table');

/**
 * Hold every `approve_call` until `release` is called: a decision that is
 * still running when the person does something else.
 */
function holdApprovals(): { release: () => void } {
  const inner = globalThis.fetch;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => {
    release = resolve;
  });
  vi.stubGlobal('fetch', async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(init?.body).includes('"approve_call"')) await gate;
    return inner(input, init);
  });
  return { release };
}

/** A screen wide enough for the inspector to sit beside the list, not over it. */
function largeScreen(): void {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: true,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
}

/**
 * Approve a call from its row: the row asks first, and the person confirms
 * in the dialog that names the call.
 */
async function approveFromRow(scope: HTMLElement, name: RegExp = /^approve/i): Promise<HTMLElement> {
  fireEvent.click(within(scope).getByRole('button', { name }));
  const dialog = await screen.findByTestId('approve-dialog');
  fireEvent.click(within(dialog).getByRole('button', { name: 'Approve' }));
  return dialog;
}

/** The inbox's table once the engine has answered. */
async function inboxTable(): Promise<HTMLElement> {
  const inbox = await screen.findByTestId('approvals-inbox');
  await waitFor(() => expect(inbox).not.toHaveAttribute('aria-busy'));
  return within(inbox).getByRole('table');
}

describe('ApprovalsScreen, as an approver', () => {
  it('lists what waits: the call, who asked, why it waits', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) } });
    renderAgent(<ApprovalsScreen />);

    const inbox = await inboxTable();
    expect(within(inbox).getByText('mark_pet_sold')).toBeTruthy();
    expect(within(inbox).getByText('420')).toBeTruthy();
    expect(within(inbox).getByText('staff')).toBeTruthy();
    expect(within(inbox).getByText('the pet is sold at 400 dollars or more')).toBeTruthy();
    // An approver is not offered the requester's list.
    expect(screen.queryByRole('tab', { name: /my requests/i })).toBeNull();
  });

  it('shows why the person asked, in their words, when they said', async () => {
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () =>
          ok({ calls: [{ ...WAITING, reason: 'The buyer pays cash today' }, { ...WAITING, id: 'other' }], next: null }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    await inboxTable();
    const reasons = screen.getAllByTestId('approval-reason');
    // Once in the table and once in the phone list, for the one call that has one.
    expect(reasons.map((reason) => reason.textContent)).toEqual([
      'Reason: The buyer pays cash today',
      'Reason: The buyer pays cash today',
    ]);
  });

  it('approves through approve_call with the call’s id, and asks again for what waits', async () => {
    let pages = 0;
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: pages++ === 0 ? [WAITING] : [], next: null }),
        approve_call: () => ok({ id: WAITING.id, status: 'executed' }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    const inbox = await inboxTable();

    await approveFromRow(inbox, /^approve mark_pet_sold/i);

    await screen.findByTestId('approvals-inbox-empty');
    expect(callsOf(sent, 'approve_call').map((call) => call.arguments)).toEqual([{ id: WAITING.id }]);
    expect(callsOf(sent, 'list_pending_calls')).toHaveLength(2);
  });

  it('rejects with the reason typed, through reject_call', async () => {
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        reject_call: () => ok({ id: WAITING.id, status: 'rejected' }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    const inbox = await inboxTable();

    fireEvent.click(within(inbox).getByRole('button', { name: /^reject mark_pet_sold/i }));
    const dialog = await screen.findByTestId('reject-dialog');
    expect(within(dialog).getByTestId('reject-submit')).toBeDisabled();
    fireEvent.change(within(dialog).getByTestId('reject-reason'), { target: { value: '  Bella is reserved for a show.  ' } });
    fireEvent.click(within(dialog).getByTestId('reject-submit'));

    await waitFor(() => expect(screen.queryByTestId('reject-dialog')).toBeNull());
    expect(callsOf(sent, 'reject_call').map((call) => call.arguments)).toEqual([
      { id: WAITING.id, reason: 'Bella is reserved for a show.' },
    ]);
  });

  it('keeps the dialog open with the engine’s sentence when the rejection is refused', async () => {
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        reject_call: () => refuse(`no call \`${WAITING.id}\` is waiting for your approval`),
      },
    });
    renderAgent(<ApprovalsScreen />);
    fireEvent.click(within(await inboxTable()).getByRole('button', { name: /^reject/i }));
    const dialog = await screen.findByTestId('reject-dialog');
    fireEvent.change(within(dialog).getByTestId('reject-reason'), { target: { value: 'No.' } });
    fireEvent.click(within(dialog).getByTestId('reject-submit'));

    expect((await within(dialog).findByTestId('reject-error')).textContent).toContain('is waiting for your approval');
  });

  it('follows the engine’s cursor to the next page and back', async () => {
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: (args) =>
          args.after
            ? ok({ calls: [{ ...WAITING, id: 'second', arguments: { pet_id: 9, price: 900 } }], next: null })
            : ok({ calls: [WAITING], next: '1796000000123456.x' }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    await inboxTable();

    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(within(inboxNow()).getByText('900')).toBeTruthy());
    expect(callsOf(sent, 'list_pending_calls').at(-1)?.arguments).toEqual({ limit: 20, after: '1796000000123456.x' });
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: 'Previous page' }));
    await waitFor(() => expect(within(inboxNow()).getByText('420')).toBeTruthy());
  });

  it('steps back a page when a decision empties the last one', async () => {
    let decided = false;
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: (args) =>
          args.after
            ? ok({ calls: decided ? [] : [{ ...WAITING, id: 'second', arguments: { pet_id: 9, price: 900 } }], next: null })
            : ok({ calls: [WAITING], next: 'cursor' }),
        approve_call: () => {
          decided = true;
          return ok({ id: 'second', status: 'executed' });
        },
      },
    });
    renderAgent(<ApprovalsScreen />);
    await inboxTable();
    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(within(inboxNow()).getByText('900')).toBeTruthy());

    await approveFromRow(inboxNow(), /^approve mark_pet_sold/i);

    await waitFor(() => expect(within(inboxNow()).getByText('420')).toBeTruthy());
    expect(screen.getByRole('button', { name: 'Previous page' })).toBeDisabled();
  });

  it('refuses a reason longer than the engine keeps before asking it', async () => {
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) },
    });
    renderAgent(<ApprovalsScreen />);
    fireEvent.click(within(await inboxTable()).getByRole('button', { name: /^reject/i }));
    const dialog = await screen.findByTestId('reject-dialog');
    // 300 Cyrillic letters: under 512 characters, 600 bytes.
    fireEvent.change(within(dialog).getByTestId('reject-reason'), { target: { value: 'я'.repeat(300) } });
    fireEvent.click(within(dialog).getByTestId('reject-submit'));

    expect((await within(dialog).findByTestId('reject-error')).textContent).toMatch(/512 bytes.*600/);
    expect(callsOf(sent, 'reject_call')).toHaveLength(0);
  });

  it('says an approved call that failed was approved, and failed', async () => {
    const error = vi.spyOn(notify, 'error');
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        approve_call: () => refuse('the pet is no longer available', { id: WAITING.id, status: 'failed' }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    await approveFromRow(await inboxTable());
    await waitFor(() =>
      expect(error).toHaveBeenCalledWith('Approved, and the call failed', 'the pet is no longer available'),
    );
  });

  it('opens a call in the inspector with its arguments, the person and its id, and decides it there', async () => {
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        approve_call: () => ok({ id: WAITING.id, status: 'executed' }),
      },
    });
    renderAgent(
      <>
        <ApprovalsScreen />
        <Location />
      </>,
    );
    const table = await inboxTable();
    fireEvent.click(table.querySelector('tbody tr')!);
    const inspector = await screen.findByTestId('approvals-inspector');
    expect(at).toBe(`/?request=${WAITING.id}`);
    expect(inspector.textContent).toContain('"price": 420');
    expect(inspector.textContent).toContain(WAITING.requested_by.subject);
    expect(inspector.textContent).toContain('the pet is sold at 400 dollars or more');
    expect(within(inspector).getByRole('button', { name: 'Copy request id' })).toBeTruthy();
    expect(within(inspector).getByRole('button', { name: 'Copy the arguments' })).toBeTruthy();

    fireEvent.click(within(inspector).getByRole('button', { name: /^approve mark_pet_sold/i }));
    await waitFor(() => expect(callsOf(sent, 'approve_call')).toHaveLength(1));
    // Decided: the inspector closes with it.
    await waitFor(() => expect(at).toBe('/'));
  });

  it('keeps only the call and how long it waits in the table while a call is open beside it', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) } });
    largeScreen();
    renderAgent(<ApprovalsScreen />);
    const headers = async () => [...(await inboxTable()).querySelectorAll('thead th')].map((th) => th.textContent);
    expect(await headers()).toEqual(['Call', 'Asked by', 'Why it waits', 'Waits until', 'Decide']);
    fireEvent.click((await inboxTable()).querySelector('tbody tr')!);
    await screen.findByTestId('approvals-inspector');
    await waitFor(async () => expect(await headers()).toEqual(['Call', 'Waits until']));
    // What left the table is in the inspector.
    const inspector = screen.getByTestId('approvals-inspector');
    expect(inspector.textContent).toContain('Asked by');
    expect(inspector.textContent).toContain('Why it waits');
    expect(within(inspector).getByRole('button', { name: /^approve/i })).toBeTruthy();
  });

  it('leaves the call the person opened meanwhile open when an earlier approval answers', async () => {
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING, { ...WAITING, id: 'second' }], next: null }),
        approve_call: () => ok({ id: WAITING.id, status: 'executed' }),
      },
    });
    const { release } = holdApprovals();
    largeScreen();
    renderAgent(
      <>
        <ApprovalsScreen />
        <Location />
      </>,
    );
    const rows = (await inboxTable()).querySelectorAll('tbody tr');
    fireEvent.click(rows[0]!);
    await waitFor(() => expect(at).toBe(`/?request=${WAITING.id}`));
    // Beside the inspector the row is only the call: the decision is the inspector's.
    fireEvent.click(within(await screen.findByTestId('approvals-inspector')).getByRole('button', { name: /^approve/i }));
    // While it runs, the person opens the other call.
    fireEvent.click(rows[1]!);
    await waitFor(() => expect(at).toBe('/?request=second'));
    await act(async () => release());
    await waitFor(() => expect(screen.getByTestId('approvals-inbox')).not.toHaveAttribute('aria-busy'));
    expect(at).toBe('/?request=second');
  });

  it('leaves the view the person switched to when an approval answers after they left the inbox', async () => {
    stubMcp({
      tools: [...APPROVER, 'list_my_calls'],
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        approve_call: () => ok({ id: WAITING.id, status: 'executed' }),
        list_my_calls: () => ok({ calls: [] }),
      },
    });
    const { release } = holdApprovals();
    largeScreen();
    renderAgent(
      <>
        <ApprovalsScreen />
        <Location />
      </>,
    );
    const row = (await inboxTable()).querySelector('tbody tr') as HTMLElement;
    fireEvent.click(row);
    await waitFor(() => expect(at).toBe(`/?request=${WAITING.id}`));
    fireEvent.click(within(await screen.findByTestId('approvals-inspector')).getByRole('button', { name: /^approve/i }));
    fireEvent.click(screen.getByRole('tab', { name: /my requests/i }));
    await waitFor(() => expect(at).toBe('/?view=mine'));
    await act(async () => release());
    await screen.findByTestId('approvals-mine-empty');
    expect(at).toBe('/?view=mine');
  });

  it('says how long a call still waits, and marks one that expires within the hour', async () => {
    const soon = new Date(Date.now() + 20 * 60_000).toISOString();
    const later = new Date(Date.now() + 3 * 86_400_000).toISOString();
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () =>
          ok({ calls: [{ ...WAITING, expires_at: soon }, { ...WAITING, id: 'later', expires_at: later }], next: null }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    const table = await inboxTable();
    const [first, second] = within(table).getAllByTestId('approvals-expires');
    expect(first!.textContent).toMatch(/in 20 minutes/);
    expect(first!.className).toContain('text-destructive');
    expect(second!.textContent).toMatch(/in 3 days/);
    expect(second!.className).not.toContain('text-destructive');
    expect(first!.getAttribute('datetime')).toBe(soon);
  });

  it('names the person who asked in the reject dialog, not only their role', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) } });
    renderAgent(<ApprovalsScreen />);
    fireEvent.click(within(await inboxTable()).getByRole('button', { name: /^reject/i }));
    const dialog = await screen.findByTestId('reject-dialog');
    expect(dialog.textContent).toContain(WAITING.requested_by.subject);
  });

  it('counts what waits beside its tab for a role that also asks', async () => {
    const stubbed = stubMcp({
      tools: [...APPROVER, 'list_my_calls'],
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING, { ...WAITING, id: 'two' }], next: null }),
        list_my_calls: () => ok({ calls: [] }),
      },
    });
    const { sent } = stubbed;
    renderAgent(<ApprovalsScreen />);
    expect(await screen.findByRole('tab', { name: /^Waiting for you\s*2$/ })).toBeTruthy();
    await screen.findByTestId('approvals-inbox');
    await waitFor(() => expect(within(screen.getByTestId('approvals-inbox')).getAllByRole('row').length).toBeGreaterThan(1));
    // Regression: the tab's count and the inbox's first page asked the same
    // question twice (and the nav's badge a third time): one request now.
    expect(callsOf(sent, 'list_pending_calls')).toHaveLength(1);
    fireEvent.click(screen.getByRole('tab', { name: /my requests/i }));
    expect(await screen.findByTestId('approvals-mine-empty')).toBeTruthy();
  });

  it('asks before an Approve pressed on a row, naming the call and who it runs as', async () => {
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        approve_call: () => ok({ id: WAITING.id, status: 'executed' }),
      },
    });
    renderAgent(<ApprovalsScreen />);
    fireEvent.click(within(await inboxTable()).getByRole('button', { name: /^approve mark_pet_sold/i }));
    const dialog = await screen.findByTestId('approve-dialog');
    // Nothing is made until the person confirms.
    expect(callsOf(sent, 'approve_call')).toEqual([]);
    expect(dialog.textContent).toContain('Approve and make this call?');
    expect(dialog.textContent).toMatch(/as the person who asked/);
    const call = within(dialog).getByTestId('decision-call');
    expect(call.textContent).toContain('mark_pet_sold');
    expect(call.textContent).toContain('420');
    expect(call.textContent).toContain(WAITING.requested_by.subject);

    // Cancel makes nothing.
    fireEvent.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(screen.queryByTestId('approve-dialog')).toBeNull());
    expect(callsOf(sent, 'approve_call')).toEqual([]);

    await approveFromRow(await inboxTable(), /^approve mark_pet_sold/i);
    await waitFor(() => expect(callsOf(sent, 'approve_call').map((one) => one.arguments)).toEqual([{ id: WAITING.id }]));
  });

  it('approves in one click from the inspector, where the call is shown whole', async () => {
    const { sent } = stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        approve_call: () => ok({ id: WAITING.id, status: 'executed' }),
      },
    });
    largeScreen();
    renderAgent(<ApprovalsScreen />);
    fireEvent.click((await inboxTable()).querySelector('tbody tr')!);
    const inspector = await screen.findByTestId('approvals-inspector');
    fireEvent.click(within(inspector).getByRole('button', { name: /^approve/i }));
    await waitFor(() => expect(callsOf(sent, 'approve_call')).toHaveLength(1));
    expect(screen.queryByTestId('approve-dialog')).toBeNull();
  });

  it('reads a call in the inspector summary first: who, when, why, then the reason and the arguments', async () => {
    stubMcp({
      tools: [...APPROVER, 'list_calls', 'describe_journal'],
      calls: {
        list_pending_calls: () => ok({ calls: [{ ...WAITING, reason: 'The buyer pays cash today' }], next: null }),
        describe_journal: () => ok({ your_rows: 'shared' }),
      },
    });
    largeScreen();
    renderAgent(<ApprovalsScreen />, `/?request=${WAITING.id}`);
    const inspector = await screen.findByTestId('approvals-inspector');
    await waitFor(() => expect(inspector.textContent).toContain('"price": 420'));
    const text = inspector.textContent ?? '';
    const order = ['Asked by', 'Waits until', 'Why it waits', 'Reason: The buyer pays cash today', '"price": 420', 'Request id'].map(
      (part) => text.indexOf(part),
    );
    expect(order.every((index) => index >= 0)).toBe(true);
    expect([...order].sort((a, b) => a - b)).toEqual(order);
    // The requester's recent calls are a link away, for a role that reads them.
    // Once the journal said the role reads everybody's calls.
    expect((await within(inspector).findByTestId('approvals-requester-calls')).getAttribute('href')).toBe(
      `/agent/calls?subject=${WAITING.requested_by.subject}&range=24h`,
    );
  });

  it('offers no link to the requester’s calls to a role that reads only its own calls', async () => {
    const { sent } = stubMcp({
      tools: [...APPROVER, 'list_calls', 'describe_journal'],
      calls: {
        list_pending_calls: () => ok({ calls: [WAITING], next: null }),
        describe_journal: () => ok({ your_rows: 'own' }),
      },
    });
    largeScreen();
    renderAgent(<ApprovalsScreen />, `/?request=${WAITING.id}`);
    const inspector = await screen.findByTestId('approvals-inspector');
    await waitFor(() => expect(inspector.textContent).toContain('"price": 420'));
    await waitFor(() => expect(callsOf(sent, 'describe_journal')).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(within(inspector).queryByTestId('approvals-requester-calls')).toBeNull();
  });

  it('offers no link to the requester’s calls to a role that does not read the journal', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) } });
    largeScreen();
    renderAgent(<ApprovalsScreen />, `/?request=${WAITING.id}`);
    const inspector = await screen.findByTestId('approvals-inspector');
    await waitFor(() => expect(inspector.textContent).toContain('"price": 420'));
    expect(within(inspector).queryByTestId('approvals-requester-calls')).toBeNull();
  });

  it('counts what waits above the inbox, and narrows it to what expires within the hour', async () => {
    const soon = new Date(Date.now() + 20 * 60_000).toISOString();
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () =>
          ok({
            calls: [
              { ...WAITING, id: 'first', requested_at: '2026-11-20T10:00:00Z' },
              { ...WAITING, id: 'soon', arguments: { pet_id: 7, price: 777 }, expires_at: soon },
            ],
            next: null,
          }),
      },
    });
    renderAgent(
      <>
        <ApprovalsScreen />
        <Location />
      </>,
    );
    await inboxTable();
    const tiles = () => within(screen.getByTestId('approvals-tiles')).getAllByTestId('approvals-tile');
    await waitFor(() => expect(tiles()[0]!.textContent).toMatch(/^Waiting for you2/));
    expect(tiles()[1]!.textContent).toBe('Expire within an hour1On this page');
    expect(tiles()[2]!.textContent).toMatch(/^Waiting longest/);
    // The soon tile is a warning.
    expect(tiles()[1]!.querySelector('.text-destructive')).toBeTruthy();

    fireEvent.click(tiles()[1]!);
    await waitFor(() => expect(at).toBe('/?waits=soon'));
    await waitFor(() => expect(within(inboxNow()).queryByText('420')).toBeNull());
    expect(within(inboxNow()).getByText('777')).toBeTruthy();
    expect(tiles()[1]).toHaveAttribute('aria-pressed', 'true');

    fireEvent.click(tiles()[0]!);
    await waitFor(() => expect(at).toBe('/'));
    expect(within(inboxNow()).getByText('420')).toBeTruthy();

    // The longest-waiting tile opens that call.
    fireEvent.click(tiles()[2]!);
    await waitFor(() => expect(at).toBe('/?request=first'));
  });

  it('says when no call on the page expires within the hour, and shows them all again', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) } });
    renderAgent(<ApprovalsScreen />, '/?waits=soon');
    const table = await inboxTable();
    expect(within(table).getByText('No call on this page expires within an hour')).toBeTruthy();
    fireEvent.click(within(table).getByRole('button', { name: 'Show every call' }));
    await waitFor(() => expect(within(inboxNow()).getByText('420')).toBeTruthy());
  });

  it('says nothing waits when nothing does', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [], next: null }) } });
    renderAgent(<ApprovalsScreen />);
    expect((await screen.findByTestId('approvals-inbox-empty')).textContent).toMatch(/nothing waits for your approval/i);
  });

  it('says what the engine said when the inbox cannot be read', async () => {
    stubMcp({
      tools: APPROVER,
      calls: { list_pending_calls: () => refuse('list_pending_calls could not read the calls waiting for you') },
    });
    renderAgent(<ApprovalsScreen />);
    expect((await screen.findByRole('alert')).textContent).toContain('could not read the calls waiting for you');
  });
});

describe('ApprovalsScreen, stepping through the inbox', () => {
  const three = ['first', 'second', 'third'].map((id, index) => ({ ...WAITING, id, arguments: { pet_id: index, price: 100 * (index + 1) } }));

  function Where() {
    const location = useLocation();
    return <output data-testid="where">{location.search}</output>;
  }
  const where = () => screen.getByTestId('where').textContent;

  it('opens the next call with j and the previous one with k, and stops at either end', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: three, next: null }) } });
    largeScreen();
    renderAgent(
      <>
        <ApprovalsScreen />
        <Where />
      </>,
      '/?request=first',
    );
    await screen.findByTestId('approvals-inspector');
    await waitFor(() => expect(screen.getByTestId('approvals-inspector').textContent).toContain('"price": 100'));
    // The keys step through the inbox as it is listed: the inspector can
    // open from the address before the list has arrived, so wait for the
    // list, not only the open call.
    await waitFor(() => within(inboxNow()).getByText('300'));
    fireEvent.keyDown(window, { key: 'k' });
    expect(where()).toBe('?request=first');
    fireEvent.keyDown(window, { key: 'j' });
    await waitFor(() => expect(where()).toBe('?request=second'));
    fireEvent.keyDown(window, { key: 'j' });
    await waitFor(() => expect(where()).toBe('?request=third'));
    fireEvent.keyDown(window, { key: 'j' });
    expect(where()).toBe('?request=third');
    fireEvent.keyDown(window, { key: 'k' });
    await waitFor(() => expect(where()).toBe('?request=second'));
    // Not while a modifier is held: that is the browser's.
    fireEvent.keyDown(window, { key: 'k', metaKey: true });
    expect(where()).toBe('?request=second');
  });

  it('skips a call that was just decided, even while the page still lists it', async () => {
    // The engine is slow to forget: the page read again still lists `second`.
    stubMcp({
      tools: APPROVER,
      calls: {
        list_pending_calls: () => ok({ calls: three, next: null }),
        approve_call: (args) => ok({ id: args.id, status: 'executed' }),
      },
    });
    largeScreen();
    renderAgent(
      <>
        <ApprovalsScreen />
        <Where />
      </>,
    );
    const table = await inboxTable();
    await approveFromRow(within(table).getByText('200').closest('tr')!, /^approve/i);
    await waitFor(() => expect(screen.queryByTestId('approve-dialog')).toBeNull());
    // The inbox is read again after the decision: wait for the row to be back
    // on screen, not for the read to have happened by the next line.
    fireEvent.click(await waitFor(() => within(inboxNow()).getByText('100')));
    await waitFor(() => expect(where()).toBe('?request=first'));
    fireEvent.keyDown(window, { key: 'j' });
    await waitFor(() => expect(where()).toBe('?request=third'));
  });
});

describe('ApprovalsScreen, as the person who asked', () => {
  const mine = [
    {
      ...WAITING,
      status: 'pending',
      id: 'a',
      decided_at: null,
      decided_by: null,
      rejection: null,
      result: null,
      error: null,
      reason: 'For the Saturday fair',
    },
    {
      ...WAITING,
      id: 'b',
      status: 'rejected',
      decided_at: '2026-11-29T14:00:00Z',
      decided_by: { role: 'manager', subject: 'm' },
      rejection: 'Max is promised to a breeder.',
    },
    {
      ...WAITING,
      id: 'c',
      status: 'executed',
      decided_by: { role: 'manager', subject: 'm' },
      result: { mark_pet_sold: { name: 'Luna', status: 'sold' } },
    },
    { ...WAITING, id: 'd', status: 'expired' },
    { ...WAITING, id: 'f', status: 'dispatched', decided_by: { role: 'manager', subject: 'm' } },
    { ...WAITING, id: 'e', status: 'failed', error: { message: 'the pet is no longer listed at 420.00' } },
  ];

  it('shows each request with what became of it', async () => {
    const { sent } = stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: mine }) } });
    renderAgent(<ApprovalsScreen />);

    const list = await screen.findByTestId('approvals-mine');
    const items = within(list).getAllByTestId('approvals-mine-item');
    expect(items.map((item) => within(item).getAllByText(/^(Waiting|Rejected|Approved|Expired|Failed|Sent)$/)[0]!.textContent)).toEqual([
      'Waiting',
      'Rejected',
      'Approved',
      'Expired',
      'Sent',
      'Failed',
    ]);
    expect(items[1]!.textContent).toContain('Max is promised to a breeder.');
    expect(items[2]!.textContent).toContain('Luna');
    expect(items[5]!.textContent).toContain('the pet is no longer listed at 420.00');
    expect(within(items[4]!).getByTestId('approval-dispatched').textContent).toContain('it will not be sent again');
    expect(within(items[0]!).getByTestId('approval-reason').textContent).toBe('Reason: For the Saturday fair');
    expect(within(items[1]!).queryByTestId('approval-reason')).toBeNull();
    expect(callsOf(sent, 'list_pending_calls')).toEqual([]);
  });

  it('draws each request’s state with one icon, in its dot and its badge alike, and a sent one with no ✗', async () => {
    stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: mine }) } });
    renderAgent(<ApprovalsScreen />);
    const items = within(await screen.findByTestId('approvals-mine')).getAllByTestId('approvals-mine-item');
    const sent = items[4]!;
    const icons = [...sent.querySelectorAll('svg')].map((svg) => svg.getAttribute('class') ?? '');
    expect(icons.filter((name) => name.includes('lucide-send'))).toHaveLength(2);
    expect(icons.some((name) => name.includes('lucide-x '))).toBe(false);
    // Under a day's heading a request says its time only.
    expect(within(items[0]!).getAllByRole('time')[0]!.textContent).toBe(formatWhen(WAITING.requested_at, 'time'));
    // Who decided, as a person where the engine names them.
    expect(within(items[1]!).getByTestId('approval-decided-by').textContent).toContain('manager');
  });

  it('shows every request again when a refresh leaves none of the status it was filtered to', async () => {
    let calls = [mine[1]!, mine[0]!];
    stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls }) } });
    const bus = createRefreshBus();
    renderAgent(
      <RefreshProvider bus={bus}>
        <ApprovalsScreen />
      </RefreshProvider>,
    );
    fireEvent.click(await screen.findByRole('tab', { name: /^Rejected/ }));
    await waitFor(() => expect(screen.getAllByTestId('approvals-mine-item')).toHaveLength(1));
    calls = [mine[0]!];
    act(() => bus.refreshAll());
    await waitFor(() => expect(screen.queryByRole('tab', { name: /^Rejected/ })).toBeNull());
    expect(screen.getAllByTestId('approvals-mine-item')).toHaveLength(1);
    expect(screen.getByRole('tab', { name: /^All/ })).toHaveAttribute('aria-selected', 'true');
  });

  it('says an approved call that could not be sent with the person’s own account waits again, and why', async () => {
    const notMade = {
      ...WAITING,
      id: 'n',
      status: 'pending',
      not_made: {
        code: 'upstream-not-connected',
        message: '`jira_file` was approved and not sent: your account at `jira` is not connected; connect it at https://ops.example/connect/jira. It waits for approval again.',
      },
    };
    stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: [notMade] }) } });
    renderAgent(<ApprovalsScreen />);
    const said = await screen.findByTestId('approval-not-made');
    expect(said.textContent).toContain('Approved, and not sent:');
    expect(said.textContent).toContain('your account at `jira` is not connected');
  });

  /**
   * Regression: a status the panel did not know fell back to "Waiting", and
   * its outcome to "Approved … made once, as you".
   */
  it('shows a status it does not know as that word, neutral, and claims no outcome for it', async () => {
    const cancelled = { ...WAITING, id: 'x', status: 'cancelled', decided_at: '2026-11-29T14:00:00Z', result: null };
    stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: [cancelled] }) } });
    renderAgent(<ApprovalsScreen />);
    const item = within(await screen.findByTestId('approvals-mine')).getByTestId('approvals-mine-item');
    const badge = within(item).getByText('cancelled');
    expect(badge.closest('[data-slot="badge"]')?.className ?? badge.className).toContain('text-muted-foreground');
    expect(item.textContent).not.toMatch(/Waiting|Approved|made once/);
    expect(item.textContent).not.toMatch(/Waits for a decision/);
  });

  it('says a result the engine did not keep was not kept', async () => {
    const omitted = { ...WAITING, id: 'f', status: 'executed', decided_by: { role: 'manager' }, result: null, result_omitted: true };
    stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: [omitted] }) } });
    renderAgent(<ApprovalsScreen />);
    expect((await screen.findByTestId('result-omitted')).textContent).toMatch(/too large to keep/);
  });

  it('says when the list stops at the latest hundred', async () => {
    const many = Array.from({ length: 100 }, (_, index) => ({ ...WAITING, id: `r${index}`, status: 'expired' }));
    const { sent } = stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: many }) } });
    renderAgent(<ApprovalsScreen />);
    expect((await screen.findByTestId('approvals-mine')).textContent).toContain('Your latest 100');
    expect(callsOf(sent, 'list_my_calls')[0]?.arguments).toEqual({ limit: 100 });
  });

  it('says the person has asked for nothing that waits', async () => {
    stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: [] }) } });
    renderAgent(<ApprovalsScreen />);
    expect((await screen.findByTestId('approvals-mine-empty')).textContent).toMatch(/asked for nothing that waits/i);
  });

  it('is not offered to a role that neither asks nor decides', async () => {
    stubMcp({ tools: ['get_instructions'] });
    renderAgent(<ApprovalsScreen />);
    await screen.findByText('Your role is not given this screen');
  });
});

describe('approvals, in words', () => {
  it('names the day a request was made', () => {
    const now = new Date(2026, 10, 29, 15, 0);
    expect(dayLabel(new Date(2026, 10, 29, 9, 0).toISOString(), now)).toBe('Today');
    expect(dayLabel(new Date(2026, 10, 28, 23, 0).toISOString(), now)).toBe('Yesterday');
  });

  it('opens a saved operation’s single root to show what it returned', () => {
    expect(returnedOf({ mark_pet_sold: { name: 'Luna' } })).toEqual({ name: 'Luna' });
    expect(returnedOf({ a: 1, b: 2 })).toEqual({ a: 1, b: 2 });
    expect(returnedOf(null)).toBeNull();
  });
});
