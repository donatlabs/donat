import { useLocation } from 'react-router';
import { useApp, useList } from '@refinest/react';
import { recordTitles } from '../panel/presentation';
import { useStand } from '../stands/stand-context';
import type { StandResource } from '../stands/types';

/**
 * Which record a stand about one record at a time (`context: true`, a
 * console's organization) is about: the one the address is on, else the last
 * one opened in this browser, else the first. Shared by the sidebar, the
 * landing, a section's list and its create form, so they agree.
 */

/** The stand's context resource, when it declares one. */
export function useContextResource(): StandResource | undefined {
  const { stand } = useStand();
  return stand.resources.find((entry) => entry.context);
}

const remembered = (stand: string): string | undefined => {
  try {
    return window.localStorage.getItem(`donat.context.${stand}`) ?? undefined;
  } catch {
    return undefined;
  }
};

const remember = (stand: string, id: string) => {
  try {
    window.localStorage.setItem(`donat.context.${stand}`, id);
  } catch {
    // A browser that keeps nothing chooses the first one next time.
  }
};

export interface Choice {
  id: string;
  title: string;
  subtitle?: string;
}

/** The context's records, and which one is chosen. */
export function useContextChoice(
  resource: StandResource,
  /** `false` asks the engine nothing: a hook that has no context to choose in. */
  enabled = true,
): {
  loading: boolean;
  choices: Choice[];
  current?: Choice;
  base: string;
} {
  const app = useApp();
  const { stand } = useStand();
  const { pathname } = useLocation();
  const name = resource.name;
  const def = app.registry.get(name);
  const base = (def?.basePath ?? `/${name}`).replace(/\/$/, '');
  const list = useList(name, { pagination: { kind: 'offset', page: 1, pageSize: 50 }, enabled } as never);
  const rows = ((list.data?.data ?? []) as Record<string, unknown>[]).filter((row) => row.id !== undefined && row.id !== null);
  const choices = rows.map((row) => {
    const { title, subtitle } = recordTitles(row, def, resource.presentation ?? {});
    return { id: String(row.id), title, ...(subtitle ? { subtitle } : {}) };
  });
  const onPage = pathname.startsWith(`${base}/`) ? pathname.slice(base.length + 1).split('/')[0] : undefined;
  const wanted = onPage ?? remembered(stand.id);
  const current = choices.find((choice) => choice.id === wanted) ?? choices[0];
  if (current && onPage === current.id) remember(stand.id, current.id);
  // Not loaded yet is loading, whether or not the request has started: a
  // list that has not been asked for has no rows, and landing on "none" then
  // opened the list instead of the organization wherever nothing else had
  // asked for it first (a phone, whose sidebar is not drawn until opened).
  return { loading: list.isPending, choices, current, base };
}


/** The chosen record's id, where the stand is about one; read by a section's list for its scope. */
export function useChosenContextId(
  /** The resource the caller is drawing: the hook's stand-in where there is no context, asked nothing. */
  resource: string,
): string | undefined {
  const context = useContextResource();
  const choice = useContextChoice(context ?? ({ name: resource } as StandResource), Boolean(context));
  return context ? choice.current?.id : undefined;
}
