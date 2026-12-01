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

const EDITOR_TOOLS = ['config_editors', 'config_set_editors', 'config_diff', 'config_publish', 'config_releases'];

const SERVED = { number: 1, state: 'applied', current: true, outcome: null, created_by: 'deploy', created_at: '2026-12-01T10:00:00Z' };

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

describe('publishing', () => {
  it('publishes the draft and says the release waits for the applier', async () => {
    const releases = [SERVED];
    const { sent } = stubMcp({
      tools: EDITOR_TOOLS,
      calls: {
        config_editors: () => ok({ served: ['staff'], draft: ['staff'] }),
        config_diff: () => ok({ changes: releases.length > 1 ? [] : [{ path: 'databases/default/tables/tables.yaml', kind: 'changed' }] }),
        config_releases: () => ok({ releases: [...releases].reverse() }),
        config_publish: () => {
          releases.push({ ...SERVED, number: 2, state: 'queued', current: false, created_by: 'ann as staff' });
          return ok({ release: 2, state: 'queued' });
        },
      },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    const draft = await screen.findByTestId('configuration-draft');
    await within(draft).findByText('databases/default/tables/tables.yaml');
    fireEvent.click(within(draft).getByRole('button', { name: 'Publish' }));
    await waitFor(() => expect(callsOf(sent, 'config_publish')).toHaveLength(1));
    const list = screen.getByTestId('configuration-releases');
    expect((await within(list).findByTestId('release-2')).textContent).toContain('Waiting for the applier');
    expect(within(list).getByTestId('release-1').textContent).toContain('Served');
    // Who published it, by role: the person's id is not something to read.
    expect(within(list).getByTestId('release-2').textContent).toContain('by staff');
    expect(within(list).getByTestId('release-2').textContent).not.toContain('ann as');
    await waitFor(() =>
      expect(within(draft).getByTestId('configuration-publish-note').textContent).toContain('Release 2 is waiting for the applier'),
    );
  });

  it('looks again while a release waits, and shows what the applier decided', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let decided = false;
    stubMcp({
      tools: EDITOR_TOOLS,
      calls: {
        config_editors: () => ok({ served: ['staff'], draft: ['staff'] }),
        config_diff: () => ok({ changes: [] }),
        config_releases: () =>
          ok({
            releases: [
              decided
                ? { ...SERVED, number: 2, current: true }
                : { ...SERVED, number: 2, state: 'queued', current: false },
              { ...SERVED, current: decided ? false : true },
            ],
          }),
      },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    expect((await screen.findByTestId('release-2')).textContent).toContain('Waiting for the applier');
    decided = true;
    await vi.advanceTimersByTimeAsync(3500);
    await waitFor(() => expect(screen.getByTestId('release-2').textContent).toContain('Served'));
    vi.useRealTimers();
  });

  it('says why the applier refused a release', async () => {
    stubMcp({
      tools: EDITOR_TOOLS,
      calls: {
        config_editors: () => ok({ served: ['staff'], draft: ['staff'] }),
        config_diff: () => ok({ changes: [] }),
        config_releases: () =>
          ok({ releases: [{ ...SERVED, number: 2, state: 'refused', current: false, outcome: 'table public.owners does not exist' }, SERVED] }),
      },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    const refused = await screen.findByTestId('release-2');
    expect(refused.textContent).toContain('Refused');
    expect(refused.textContent).toContain('table public.owners does not exist');
    expect(within(refused).queryByRole('button', { name: 'Publish again' })).toBeNull();
  });

  it('publishes an earlier release again after asking, discarding an unpublished draft', async () => {
    const { sent } = stubMcp({
      tools: [...EDITOR_TOOLS, 'config_republish'],
      calls: {
        config_editors: () => ok({ served: ['staff'], draft: ['staff'] }),
        config_diff: () => ok({ changes: [{ path: 'notes.yaml', kind: 'added' }] }),
        config_releases: () => ok({ releases: [{ ...SERVED, number: 2 }, { ...SERVED, current: false }] }),
        config_republish: () => ok({ release: 3, state: 'queued' }),
      },
    });
    renderAgent(<ConfigurationSettingsScreen />, '/settings/configuration');
    const first = await screen.findByTestId('release-1');
    await screen.findByText('notes.yaml');
    // One button per width (a column on a wide screen, under the state on a phone); jsdom draws both.
    fireEvent.click(within(first).getAllByRole('button', { name: 'Publish again' })[0]);
    const dialog = await screen.findByRole('alertdialog');
    expect(dialog.textContent).toContain('1 unpublished change, which will be discarded');
    fireEvent.click(within(dialog).getByRole('button', { name: 'Publish release 1 again' }));
    await waitFor(() => expect(callsOf(sent, 'config_republish')).toHaveLength(1));
    expect(callsOf(sent, 'config_republish')[0].arguments).toEqual({ release: 1, discard_draft: true });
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
