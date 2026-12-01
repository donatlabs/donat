import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { ConfigurationSettingsScreen } from './settings-configuration';
import { SettingsLayout } from './settings-layout';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Configuration settings screen: who edits the configuration, chosen
 * here and saved to the draft through `config_set_editors`, and what the
 * draft changes, from `config_diff`. Offered only to a role `tools/list`
 * gives `config_editors`.
 */

afterEach(() => {
  vi.unstubAllGlobals();
});

const EDITOR_TOOLS = ['config_editors', 'config_set_editors', 'config_diff'];

describe('ConfigurationSettingsScreen', () => {
  it('lists the editors and saves a role added to the draft', async () => {
    const editors = { served: ['staff'], draft: ['staff'] };
    const { sent } = stubMcp({
      tools: EDITOR_TOOLS,
      calls: {
        config_editors: () => ok(editors),
        config_set_editors: (args) => {
          editors.draft = args.editors as string[];
          return ok({ edits: [] });
        },
        config_diff: () =>
          ok({ changes: editors.draft.length > 1 ? [{ path: 'configuration.yaml', kind: 'changed' }] : [] }),
      },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');

    const card = await screen.findByTestId('configuration-editors');
    await within(card).findByTestId('editor-staff');
    expect(within(card).getByText('Editor now')).toBeTruthy();
    expect(await screen.findByText('The draft is the same as what is served.')).toBeTruthy();
    const save = within(card).getByRole('button', { name: 'Save' }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);

    fireEvent.change(within(card).getByLabelText('Add a role'), { target: { value: 'analyst' } });
    fireEvent.click(within(card).getByRole('button', { name: 'Add' }));
    expect(within(card).getByTestId('editor-analyst').textContent).toContain('After publishing');
    fireEvent.click(save);

    await waitFor(() => expect(callsOf(sent, 'config_set_editors')).toHaveLength(1));
    expect(callsOf(sent, 'config_set_editors')[0].arguments).toEqual({ editors: ['staff', 'analyst'] });
    // The draft card reads the draft again.
    expect(await screen.findByText('configuration.yaml')).toBeTruthy();
  });

  it('refuses a name that is not a role and keeps the last editor', async () => {
    stubMcp({
      tools: EDITOR_TOOLS,
      calls: { config_editors: () => ok({ served: ['staff'], draft: ['staff'] }), config_diff: () => ok({ changes: [] }) },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    const card = await screen.findByTestId('configuration-editors');
    await within(card).findByTestId('editor-staff');
    expect((within(card).getByRole('button', { name: 'Remove staff' }) as HTMLButtonElement).disabled).toBe(true);
    fireEvent.change(within(card).getByLabelText('Add a role'), { target: { value: 'Bad Role' } });
    fireEvent.click(within(card).getByRole('button', { name: 'Add' }));
    expect(within(card).getByText(/A role name is lower-case letters/)).toBeTruthy();
    expect(within(card).queryByTestId('editor-Bad Role')).toBeNull();
  });

  it('warns a person who removes their own role', async () => {
    stubMcp({
      tools: EDITOR_TOOLS,
      calls: {
        config_editors: () => ok({ served: ['staff'], draft: ['staff', 'analyst'] }),
        config_diff: () => ok({ changes: [] }),
      },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    const card = await screen.findByTestId('configuration-editors');
    fireEvent.click(await within(card).findByRole('button', { name: 'Remove staff' }));
    expect(within(card).getByTestId('configuration-own-access')).toBeTruthy();
    expect(within(card).getByTestId('editor-staff').textContent).toContain('Removed after publishing');
  });

  it('says what the engine said when the editors cannot be read', async () => {
    stubMcp({
      tools: EDITOR_TOOLS,
      calls: { config_editors: () => refuse('the database is unreachable'), config_diff: () => ok({ changes: [] }) },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    expect(await screen.findByText('Who edits the configuration could not be read')).toBeTruthy();
    expect(screen.getByText(/the database is unreachable/)).toBeTruthy();
  });
});

describe('the Configuration section', () => {
  it('is listed only to a role given the configuration tools', async () => {
    stubMcp({ tools: EDITOR_TOOLS });
    renderAgent(<SettingsLayout>{null}</SettingsLayout>, '/settings/assistants');
    expect(await screen.findByTestId('settings-section-configuration')).toBeTruthy();
  });

  it('is not listed to any other role', async () => {
    const { sent } = stubMcp({ tools: ['describe_schema'] });
    renderAgent(<SettingsLayout>{null}</SettingsLayout>, '/settings/assistants');
    await waitFor(() => expect(sent.some((call) => call.method === 'tools/list')).toBe(true));
    await screen.findByTestId('settings-section-assistants');
    expect(screen.queryByTestId('settings-section-configuration')).toBeNull();
  });
});
