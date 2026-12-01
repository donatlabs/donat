import { describe, expect, it } from 'vitest';
import { chosen, featureLine, splitPrice } from './offers';
import { declaredResourceProblem } from '../stands/declared';

describe('an offer card', () => {
  it('draws a price as its amount and its period', () => {
    expect(splitPrice('$49 / month')).toEqual(['$49', 'month']);
    expect(splitPrice('Free')).toEqual(['Free', undefined]);
  });

  it('says a number with its label, a yes by its label, and nothing for a no', () => {
    expect(featureLine({ label: 'Organizations', kind: 'number' }, 10)).toBe('10 organizations');
    expect(featureLine({ label: 'Always on', kind: 'boolean' }, true)).toBe('Always on');
    expect(featureLine({ label: 'Always on', kind: 'boolean' }, false)).toBeNull();
    expect(featureLine({ label: 'Support', kind: 'string' }, 'Email')).toBe('Support: Email');
    expect(featureLine(undefined, 3)).toBeNull();
  });

  it('marks the person\'s own choice, or the stand\'s default when they have no row yet', () => {
    const from = { field: 'plan_code', otherwise: 'free' };
    expect(chosen({ plan_code: 'team' }, from)).toBe('team');
    expect(chosen(undefined, from)).toBe('free');
    expect(chosen(undefined, { field: 'plan_code' })).toBeUndefined();
  });

  it('is declared with fields the resource has, never a write-only one', () => {
    const base = {
      name: 'plans',
      table: 'plan',
      label: { single: 'Plan', plural: 'Plans' },
      fields: [
        { name: 'label', label: 'Plan' },
        { name: 'price_label', label: 'Price' },
        { name: 'max_members', label: 'Members', kind: 'number' as const },
        { name: 'secret', label: 'Secret', writeOnly: true as const },
      ],
    };
    expect(declaredResourceProblem({ ...base, offer: { price: 'price_label', features: ['max_members'] } })).toBeNull();
    expect(declaredResourceProblem({ ...base, offer: { price: 'cost', features: [] } })).toContain('cost is not one of its fields');
    expect(declaredResourceProblem({ ...base, offer: { price: 'price_label', features: ['secret'] } })).toContain('written and never read');
    expect(declaredResourceProblem({ ...base, offer: { features: [] } })).toContain('names its price field');
  });

  it('names a sidebar icon from the panel\'s own set, and nothing else', () => {
    const base = { name: 'orgs', table: 'organization', label: { single: 'Org', plural: 'Orgs' }, fields: [{ name: 'name', label: 'Name' }] };
    expect(declaredResourceProblem({ ...base, icon: 'building' })).toBeNull();
    expect(declaredResourceProblem({ ...base, icon: 'rocket-ship' })).toContain('there is no icon called rocket-ship');
  });
});
