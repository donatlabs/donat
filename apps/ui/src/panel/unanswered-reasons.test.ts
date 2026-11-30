import { describe, expect, it } from 'vitest';
import { REASONS, REASON_ORDER, REASON_SERIES, isReason, reasonLabel } from './unanswered-reasons';

/**
 * The reasons are said one way on the Unanswered screen and on the agent
 * overview: both read this map, so a label, an icon or a bar's colour cannot
 * drift between them.
 */
describe('unanswered reasons', () => {
  it('names every reason once, in one order, for tiles, filters and the chart alike', () => {
    expect(REASON_ORDER).toEqual(Object.keys(REASONS));
    expect(REASON_SERIES.map((series) => series.key)).toEqual(REASON_ORDER);
    expect(REASON_SERIES.map((series) => series.label)).toEqual(REASON_ORDER.map((reason) => REASONS[reason].label));
  });

  it('draws only a missing permission in the destructive tone and colour', () => {
    expect(REASON_ORDER.filter((reason) => REASONS[reason].tone === 'negative')).toEqual(['not_permitted']);
    expect(REASON_SERIES.filter((series) => series.color === 'var(--destructive)').map((series) => series.key)).toEqual(['not_permitted']);
  });

  it('says a reason it does not know as the engine spelt it', () => {
    expect(isReason('no_data')).toBe(true);
    expect(isReason('toString')).toBe(false);
    expect(reasonLabel('no_data')).toBe('No data');
    expect(reasonLabel('out_of_scope')).toBe('out_of_scope');
  });
});
