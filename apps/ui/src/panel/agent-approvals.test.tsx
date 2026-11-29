import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { ApprovalsScreen, dayLabel, returnedOf } from './agent-approvals';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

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
});

describe('ApprovalsScreen, as an approver', () => {
  it('lists what waits: the call, who asked, why it waits', async () => {
    stubMcp({ tools: APPROVER, calls: { list_pending_calls: () => ok({ calls: [WAITING], next: null }) } });
    renderAgent(<ApprovalsScreen />);

    const inbox = await screen.findByTestId('approvals-inbox');
    expect(within(inbox).getByText('mark_pet_sold')).toBeTruthy();
    expect(within(inbox).getByText('420')).toBeTruthy();
    expect(within(inbox).getByText('staff')).toBeTruthy();
    expect(within(inbox).getByText('the pet is sold at 400 dollars or more')).toBeTruthy();
    // An approver is not offered the requester's list.
    expect(screen.queryByRole('tab', { name: /my requests/i })).toBeNull();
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
    const inbox = await screen.findByTestId('approvals-inbox');

    fireEvent.click(within(inbox).getByRole('button', { name: /^approve mark_pet_sold/i }));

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
    const inbox = await screen.findByTestId('approvals-inbox');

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
    fireEvent.click(within(await screen.findByTestId('approvals-inbox')).getByRole('button', { name: /^reject/i }));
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
    await screen.findByTestId('approvals-inbox');

    fireEvent.click(screen.getByRole('button', { name: 'Next page' }));
    await waitFor(() => expect(within(screen.getByTestId('approvals-inbox')).getByText('900')).toBeTruthy());
    expect(callsOf(sent, 'list_pending_calls').at(-1)?.arguments).toEqual({ limit: 20, after: '1796000000123456.x' });
    expect(screen.getByRole('button', { name: 'Next page' })).toBeDisabled();

    fireEvent.click(screen.getByRole('button', { name: 'Previous page' }));
    await waitFor(() => expect(within(screen.getByTestId('approvals-inbox')).getByText('420')).toBeTruthy());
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

describe('ApprovalsScreen, as the person who asked', () => {
  const mine = [
    { ...WAITING, status: 'pending', id: 'a', decided_at: null, decided_by: null, rejection: null, result: null, error: null },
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
    { ...WAITING, id: 'e', status: 'failed', error: { message: 'the pet is no longer listed at 420.00' } },
  ];

  it('shows each request with what became of it', async () => {
    const { sent } = stubMcp({ tools: REQUESTER, calls: { list_my_calls: () => ok({ calls: mine }) } });
    renderAgent(<ApprovalsScreen />);

    const list = await screen.findByTestId('approvals-mine');
    const items = within(list).getAllByTestId('approvals-mine-item');
    expect(items.map((item) => within(item).getAllByText(/^(Waiting|Rejected|Approved|Expired|Failed)$/)[0]!.textContent)).toEqual([
      'Waiting',
      'Rejected',
      'Approved',
      'Expired',
      'Failed',
    ]);
    expect(items[1]!.textContent).toContain('Max is promised to a breeder.');
    expect(items[2]!.textContent).toContain('Luna');
    expect(items[4]!.textContent).toContain('the pet is no longer listed at 420.00');
    expect(callsOf(sent, 'list_pending_calls')).toEqual([]);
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
