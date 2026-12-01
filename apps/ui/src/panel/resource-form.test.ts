import { describe, expect, it } from 'vitest';
import { editedValue } from './resource-form';

describe('what an edit sends', () => {
  it('never erases a write-only value by leaving it empty', () => {
    expect(editedValue({ kind: 'secret', writeOnly: true }, '', true, false)).toEqual({ send: false });
    expect(editedValue({ kind: 'secret', writeOnly: true }, 'new-value', true, false)).toEqual({ send: true, value: 'new-value' });
  });

  it('clears a field somebody emptied, and leaves alone one nobody touched', () => {
    expect(editedValue({ kind: 'string' }, '', true, true)).toEqual({ send: true, value: null });
    expect(editedValue({ kind: 'boolean' }, undefined, true, true)).toEqual({ send: true, value: false });
    expect(editedValue({ kind: 'string' }, 'x', false, false)).toEqual({ send: false });
  });
});
