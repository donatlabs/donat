import { useCallback, useEffect, useRef, useState, type ReactElement, type ReactNode } from 'react';
import { cn } from '@/lib/utils';
import { useRefreshable } from './refresh';

/** What one of the engine's public documents answered. */
export type PublicDocument<T> =
  | { status: 'loading' }
  | { status: 'absent' }
  | { status: 'ready'; data: T }
  | { status: 'failed'; message: string };

/**
 * One of the engine's public documents — `/auth/providers`, a
 * `/.well-known/…` metadata document — read the way a sign-in page or an
 * assistant's client reads it: no credential, the same answer for anybody.
 * A route the deployment does not mount (404) is `absent`: it says the
 * feature is off, which is an answer, not a failure. The header's Refresh
 * reads it again, keeping what is shown until it has.
 */
export function usePublicDocument<T>(path: string): PublicDocument<T> & { reload: () => void } {
  const [state, setState] = useState<PublicDocument<T>>({ status: 'loading' });
  const [attempt, setAttempt] = useState(0);
  const [refreshing, setRefreshing] = useState(false);
  const quiet = useRef(false);
  useEffect(() => {
    let live = true;
    const keep = quiet.current;
    quiet.current = false;
    setRefreshing(keep);
    if (!keep) setState({ status: 'loading' });
    const settle = (next: PublicDocument<T>) => {
      if (!live) return;
      setState(next);
      setRefreshing(false);
    };
    fetch(path, { headers: { accept: 'application/json' }, credentials: 'same-origin' })
      .then(async (response): Promise<PublicDocument<T>> => {
        if (response.status === 404) return { status: 'absent' };
        if (!response.ok) return { status: 'failed', message: `The engine answered ${response.status}.` };
        return { status: 'ready', data: (await response.json()) as T };
      })
      .catch((): PublicDocument<T> => ({ status: 'failed', message: 'The engine could not be reached.' }))
      .then(settle);
    return () => {
      live = false;
    };
  }, [path, attempt]);
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  const refresh = useCallback(() => {
    quiet.current = true;
    setAttempt((n) => n + 1);
  }, []);
  useRefreshable(refresh, state.status === 'loading' || refreshing);
  return { ...state, reload };
}

/**
 * What the settings screens draw inside their cards (settings-11's right-hand
 * column): a card's facts as description-list-1 rows, and a setup as numbered
 * steps, each section-header-1's small head — a muted circled number, a title
 * and one line — over what the step asks for.
 */

/** One fact: what it is, and its value. */
export interface SettingFact {
  label: string;
  value: ReactNode;
  testId?: string;
}

/**
 * Facts as description-list-1 draws them: a label column and a value column
 * from `md` up (4 and 8 of 12), one under the other on a phone, each row
 * ruled from the last.
 */
export function SettingFacts({ facts, testId }: { facts: SettingFact[]; testId?: string }): ReactElement {
  return (
    <dl className="flex flex-col divide-y" data-testid={testId}>
      {facts.map((fact) => (
        <div
          key={fact.label}
          className="grid grid-cols-1 gap-x-6 gap-y-1.5 py-3 first:pt-0 last:pb-0 md:grid-cols-12 md:items-center"
        >
          <dt className="text-sm font-medium md:col-span-4">{fact.label}</dt>
          <dd className="min-w-0 text-sm text-muted-foreground md:col-span-8" data-testid={fact.testId}>
            {fact.value}
          </dd>
        </div>
      ))}
    </dl>
  );
}

/** One step of a setup: its title, what it does in a line, and what it asks for. */
export interface SetupStep {
  key: string;
  title: ReactNode;
  description?: ReactNode;
  children?: ReactNode;
}

/**
 * A setup as numbered steps, in order: each a circled number, a `heading-xs`
 * title and a muted line, with the step's code or value under it, indented to
 * the title so the numbers make a column.
 */
export function Steps({ steps, className, testId }: { steps: SetupStep[]; className?: string; testId?: string }): ReactElement {
  return (
    <ol className={cn('flex flex-col gap-6', className)} data-testid={testId}>
      {steps.map((step, index) => (
        <li key={step.key} className="grid grid-cols-[1.75rem_minmax(0,1fr)] gap-x-3 gap-y-3" data-testid="setup-step">
          <span
            aria-hidden="true"
            className="flex size-7 items-center justify-center rounded-full border text-xs font-medium text-muted-foreground tabular-nums"
          >
            {index + 1}
          </span>
          <div className="flex min-w-0 flex-col gap-1 pt-0.5">
            <h3 className="mb-0 heading-xs">
              <span className="sr-only">Step {index + 1}: </span>
              {step.title}
            </h3>
            {step.description ? <p className="text-sm text-pretty text-muted-foreground">{step.description}</p> : null}
          </div>
          {step.children ? <div className="col-start-2 flex min-w-0 flex-col gap-3">{step.children}</div> : null}
        </li>
      ))}
    </ol>
  );
}
