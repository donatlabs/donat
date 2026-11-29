import { describe, expect, it } from 'vitest';
import type { ResourceDef } from '@refinest/core';
import { itemActions } from './actions';

function defWith(item: unknown[]): ResourceDef {
  return { actions: { item, bulk: [], resource: [] } } as unknown as ResourceDef;
}

describe('itemActions', () => {
  const handler = () => ({});

  it('offers an action on the surfaces it names, and only there', () => {
    const def = defWith([{ kind: 'handler', name: 'copy', handler, showIn: ['show'] }]);
    expect(itemActions(def, {}, 'show', {}).map((a) => a.name)).toEqual(['copy']);
    expect(itemActions(def, {}, 'row', {})).toEqual([]);
  });

  it('asks the predicate about this record, with the visibility context', () => {
    const seen: unknown[] = [];
    const def = defWith([
      {
        kind: 'handler',
        name: 'copy',
        handler,
        visible: (di: unknown) => {
          seen.push(di);
          return true;
        },
      },
    ]);
    itemActions(def, { id: 'r1' }, 'row', { role: 'support' });
    expect(seen).toEqual([{ record: { id: 'r1' }, ctx: { role: 'support' } }]);
  });

  /** It runs once per row: one stand's broken predicate must not take the list down. */
  it('hides an action whose predicate throws, instead of throwing', () => {
    const def = defWith([
      {
        kind: 'handler',
        name: 'broken',
        handler,
        visible: () => {
          throw new TypeError('ctx.permissions is undefined');
        },
      },
      { kind: 'handler', name: 'fine', handler },
    ]);
    expect(itemActions(def, {}, 'row', undefined).map((a) => a.name)).toEqual(['fine']);
  });
});
