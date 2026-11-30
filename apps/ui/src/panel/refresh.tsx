import { createContext, useContext, useEffect, useMemo, useRef, useSyncExternalStore, type ReactElement, type ReactNode } from 'react';

/**
 * The header's Refresh, reaching every screen.
 *
 * The record lists keep their data in the data runtime's query cache, which
 * the shell invalidates; the agent and settings screens keep theirs in hooks
 * of their own (`useToolCall`, `useAgentTools`, the provisioning config). Each
 * of those registers its refresh here, and the shell's button calls them all
 * and spins while any of them is still loading — the app shell's refresh
 * (app-shell-4), which the reference dashboards keep spinning while a fetch
 * runs.
 *
 * A refresh keeps what is on screen until the new answer arrives: it is not a
 * reload, which empties the screen into its loading state.
 */

interface Entry {
  refresh: () => void;
  busy: boolean;
}

export interface RefreshBus {
  /** Ask every registered loader again. */
  refreshAll: () => void;
  /** Whether any registered loader is loading right now. */
  busy: () => boolean;
  register: (entry: Entry) => () => void;
  update: () => void;
  subscribe: (listener: () => void) => () => void;
}

export function createRefreshBus(): RefreshBus {
  const entries = new Set<Entry>();
  const listeners = new Set<() => void>();
  const notify = () => {
    for (const listener of listeners) listener();
  };
  return {
    refreshAll: () => {
      for (const entry of [...entries]) entry.refresh();
    },
    busy: () => [...entries].some((entry) => entry.busy),
    register: (entry) => {
      entries.add(entry);
      notify();
      return () => {
        entries.delete(entry);
        notify();
      };
    },
    update: notify,
    subscribe: (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

const RefreshContext = createContext<RefreshBus | null>(null);

/** The bus a shell's Refresh drives; one per shell. */
export function RefreshProvider({ children, bus }: { children: ReactNode; bus?: RefreshBus }): ReactElement {
  const own = useMemo(() => bus ?? createRefreshBus(), [bus]);
  return <RefreshContext.Provider value={own}>{children}</RefreshContext.Provider>;
}

/**
 * Register a loader with the header's Refresh: `refresh` is called when the
 * person presses it, and `busy` says whether this loader is fetching. Outside
 * a shell (a test rendering one screen) it does nothing.
 */
export function useRefreshable(refresh: () => void, busy: boolean): void {
  const bus = useContext(RefreshContext);
  const entry = useRef<Entry>({ refresh, busy });
  entry.current.refresh = refresh;

  useEffect(() => {
    if (!bus) return undefined;
    const registered = entry.current;
    return bus.register(registered);
  }, [bus]);

  useEffect(() => {
    if (entry.current.busy === busy) return;
    entry.current.busy = busy;
    bus?.update();
  }, [bus, busy]);
}

/** The shell's side: refresh everything, and whether anything is loading. */
export function useRefreshBus(): { refreshAll: () => void; busy: boolean } {
  const bus = useContext(RefreshContext);
  const busy = useSyncExternalStore(
    bus?.subscribe ?? noSubscribe,
    () => bus?.busy() ?? false,
    () => false,
  );
  return { refreshAll: bus?.refreshAll ?? noop, busy };
}

const noop = () => {};
const noSubscribe = () => noop;
