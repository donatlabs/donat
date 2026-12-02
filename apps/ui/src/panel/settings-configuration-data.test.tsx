import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { DatabasesCard, SecretsCard } from './settings-configuration-data';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The databases and secrets cards of Settings → Configuration: through the
 * configuration tools only, and a secret's value is never shown back.
 */

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('SecretsCard', () => {
  it('keeps a secret, then lists its name and never its value', async () => {
    const kept: { variable: string; updated_by: string; updated_at: string }[] = [];
    const { sent } = stubMcp({
      tools: ['config_secrets', 'config_set_secret', 'config_delete_secret'],
      calls: {
        config_secrets: () => ok({ secrets: kept }),
        config_set_secret: (args) => {
          kept.push({ variable: String(args.variable), updated_by: 'ann as staff', updated_at: '2026-12-01T10:00:00Z' });
          return ok({ kept: args.variable });
        },
      },
    });
    renderAgent(<SecretsCard />, '/settings/configuration');
    const card = await screen.findByTestId('configuration-secrets');
    expect(await within(card).findByText('No secret is kept yet.')).toBeTruthy();
    fireEvent.change(within(card).getByLabelText('Variable'), { target: { value: 'APP_STRIPE_KEY' } });
    const value = within(card).getByLabelText('Value') as HTMLInputElement;
    expect(value.type).toBe('password');
    fireEvent.change(value, { target: { value: 'sk_live_secret' } });
    fireEvent.click(within(card).getByRole('button', { name: 'Keep' }));
    await waitFor(() => expect(callsOf(sent, 'config_set_secret')).toHaveLength(1));
    const row = await within(card).findByTestId('secret-APP_STRIPE_KEY');
    expect(row.textContent).toContain('by staff');
    expect(card.textContent).not.toContain('sk_live_secret');
    expect((within(card).getByLabelText('Value') as HTMLInputElement).value).toBe('');
  });

  it('asks before it stops keeping one', async () => {
    const { sent } = stubMcp({
      tools: ['config_secrets', 'config_delete_secret'],
      calls: {
        config_secrets: () => ok({ secrets: [{ variable: 'APP_KEY', updated_by: 'deploy', updated_at: '2026-12-01T10:00:00Z' }] }),
        config_delete_secret: () => ok({ deleted: true }),
      },
    });
    renderAgent(<SecretsCard />, '/settings/configuration');
    fireEvent.click(await screen.findByRole('button', { name: 'Delete APP_KEY' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.textContent).toContain('cannot be shown or brought back');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Delete APP_KEY' }));
    await waitFor(() => expect(callsOf(sent, 'config_delete_secret')).toHaveLength(1));
  });

  it('says what the engine refused, under the field', async () => {
    stubMcp({
      tools: ['config_secrets', 'config_set_secret'],
      calls: {
        config_secrets: () => ok({ secrets: [] }),
        config_set_secret: () => refuse('the deployment’s environment sets `APP_KEY` itself'),
      },
    });
    renderAgent(<SecretsCard />, '/settings/configuration');
    const card = await screen.findByTestId('configuration-secrets');
    fireEvent.change(within(card).getByLabelText('Variable'), { target: { value: 'APP_KEY' } });
    fireEvent.change(within(card).getByLabelText('Value'), { target: { value: 'x' } });
    fireEvent.click(within(card).getByRole('button', { name: 'Keep' }));
    expect(await within(card).findByText(/environment sets `APP_KEY` itself/)).toBeTruthy();
  });
});

describe('DatabasesCard', () => {
  it('lists each database with its tables and connects another to the draft', async () => {
    const { sent } = stubMcp({
      tools: ['config_tables', 'config_add_source'],
      calls: {
        config_tables: () =>
          ok({
            sources: [
              { source: 'default', tables: [{ table: 'public.orders', owned: true, columns: ['id', 'total'] }] },
              { source: 'crm', tables: [{ table: 'public.accounts', owned: false, columns: [] }] },
            ],
          }),
        config_add_source: () => ok({ edits: [] }),
      },
    });
    const changed = vi.fn();
    renderAgent(<DatabasesCard changed={0} onChanged={changed} />, '/settings/configuration');
    const card = await screen.findByTestId('configuration-databases');
    expect((await within(card).findByTestId('table-default-public.orders')).textContent).toContain('Created here');
    expect(within(card).getByTestId('table-crm-public.accounts').textContent).toContain('Tracked');
    fireEvent.change(within(card).getByLabelText('Database name'), { target: { value: 'billing' } });
    fireEvent.change(within(card).getByLabelText('Variable holding its address'), {
      target: { value: 'APP_BILLING_DATABASE_URL' },
    });
    fireEvent.click(within(card).getByRole('button', { name: 'Connect' }));
    await waitFor(() => expect(callsOf(sent, 'config_add_source')).toHaveLength(1));
    expect(callsOf(sent, 'config_add_source')[0].arguments).toEqual({
      name: 'billing',
      url_variable: 'APP_BILLING_DATABASE_URL',
    });
    expect(changed).toHaveBeenCalled();
  });

  it('drops a table it created, asking for the rows it destroys, and never a tracked one', async () => {
    const { sent } = stubMcp({
      tools: ['config_tables', 'config_drop_table'],
      calls: {
        config_tables: () =>
          ok({
            sources: [
              {
                source: 'default',
                tables: [
                  { table: 'public.notes', owned: true, columns: ['id', 'body'] },
                  { table: 'public.ledger', owned: false, columns: [] },
                ],
              },
            ],
          }),
        config_drop_table: () => ok({ edits: [] }),
      },
    });
    const changed = vi.fn();
    renderAgent(<DatabasesCard changed={0} onChanged={changed} />, '/settings/configuration');
    const card = await screen.findByTestId('configuration-databases');
    await within(card).findByTestId('table-default-public.notes');
    expect(within(card).queryByRole('button', { name: 'Drop public.ledger' })).toBeNull();
    fireEvent.click(within(card).getByRole('button', { name: 'Drop public.notes' }));
    const dialog = await screen.findByTestId('configuration-drop-table');
    fireEvent.change(within(dialog).getByLabelText('Rows it holds'), { target: { value: '3' } });
    fireEvent.change(within(dialog).getByRole('textbox', { name: /To confirm, type/ }), {
      target: { value: 'public.notes' },
    });
    fireEvent.click(within(dialog).getByRole('button', { name: 'Drop public.notes' }));
    await waitFor(() => expect(callsOf(sent, 'config_drop_table')).toHaveLength(1));
    expect(callsOf(sent, 'config_drop_table')[0].arguments).toEqual({
      source: 'default',
      table: 'public.notes',
      confirm: 3,
    });
    expect(changed).toHaveBeenCalled();
  });
});
