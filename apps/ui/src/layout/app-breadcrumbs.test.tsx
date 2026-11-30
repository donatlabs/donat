import { describe, expect, it } from 'vitest';
import { AGENT_SCREENS } from '../panel/agent';
import { SETTINGS_SCREENS } from '../panel/provisioning';
import { screenCrumbs } from './app-breadcrumbs';

/** Every screen of the shell says where it is, in the sidebar's own words. */

describe('screenCrumbs', () => {
  it('names every agent screen by its group and its nav label', () => {
    for (const screen of AGENT_SCREENS) {
      expect(screenCrumbs(screen.path)).toEqual([{ label: 'Agent' }, { label: screen.label, href: screen.path }]);
    }
    expect(screenCrumbs('/agent/approvals')!.map((crumb) => crumb.label)).toEqual(['Agent', 'Approvals']);
    expect(screenCrumbs('/agent/calls')!.map((crumb) => crumb.label)).toEqual(['Agent', 'Calls']);
  });

  it('names every settings screen likewise', () => {
    for (const screen of SETTINGS_SCREENS) {
      expect(screenCrumbs(screen.path)).toEqual([{ label: 'Settings' }, { label: screen.label, href: screen.path }]);
    }
    expect(screenCrumbs('/settings/provisioning')!.map((crumb) => crumb.label)).toEqual(['Settings', 'Provisioning']);
  });

  it('names the account, and nothing the sidebar does not list', () => {
    expect(screenCrumbs('/account')!.map((crumb) => crumb.label)).toEqual(['Your account']);
    expect(screenCrumbs('/nowhere')).toBeUndefined();
  });
});
