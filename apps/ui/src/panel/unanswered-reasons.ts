import { BookXIcon, CircleHelpIcon, DatabaseIcon, ShieldXIcon, type LucideIcon } from 'lucide-react';
import type { StatusTone } from '../stands/types';
import type { BarSeries } from './stacked-bars';

/**
 * Why an assistant could not answer a question, as the engine's
 * `report_unanswered` takes it — said the one way on every screen that shows
 * one: the Unanswered screen's tiles, filter, badges, chart and inspector,
 * and the agent overview's chart and latest questions. Not a screen: agent
 * screens do not import one another (`src/design-system.test.ts`), so the
 * words they share live here.
 */

export type Reason = 'no_knowledge' | 'no_data' | 'not_permitted' | 'unclear';

/**
 * Each reason as a person reads it, with what the owner can do about it. A
 * reason is a fact, not a state: an outline badge with its own icon, and only
 * a missing permission in the destructive tone.
 */
export const REASONS: Record<Reason, { label: string; note: string; tone: StatusTone; icon: LucideIcon }> = {
  no_knowledge: { label: 'No knowledge', note: 'add a rule or a worked example', tone: 'info', icon: BookXIcon },
  no_data: { label: 'No data', note: 'publish a tool or a number', tone: 'info', icon: DatabaseIcon },
  not_permitted: { label: 'Not permitted', note: 'review the role’s permissions', tone: 'negative', icon: ShieldXIcon },
  unclear: { label: 'Unclear', note: 'the question could not be understood', tone: 'info', icon: CircleHelpIcon },
};

/** The reasons in the order every list, tile row and legend gives them. */
export const REASON_ORDER: readonly Reason[] = ['no_knowledge', 'no_data', 'not_permitted', 'unclear'];

/** Whether `value` is one of the engine's reasons. */
export function isReason(value: unknown): value is Reason {
  return typeof value === 'string' && Object.hasOwn(REASONS, value);
}

/** A reason in words; one the panel does not know is shown as the engine spelt it. */
export function reasonLabel(reason: string): string {
  return isReason(reason) ? REASONS[reason].label : reason;
}

/** Each reason's bars in a daily chart: the system's chart colours, a missing permission in the destructive one. */
export const REASON_SERIES: BarSeries[] = REASON_ORDER.map((reason, index) => ({
  key: reason,
  label: REASONS[reason].label,
  color: reason === 'not_permitted' ? 'var(--destructive)' : `var(--chart-${index + 1})`,
}));
