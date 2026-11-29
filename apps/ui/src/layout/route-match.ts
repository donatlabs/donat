import { useLocation } from 'react-router';
import { useApp } from '@refinest/react';

export interface RouteMatch {
  resource: string;
  action: 'list' | 'create' | 'show' | 'edit';
  id?: string;
}

/**
 * Which resource screen the current path is, read against the registry's own
 * base paths (`/users`, `/users/create`, `/users/<id>`, `/users/<id>/edit`) —
 * the same routes `app.tsx` generates. `undefined` off a resource screen
 * (the account page).
 */
export function useRouteMatch(): RouteMatch | undefined {
  const app = useApp();
  const { pathname } = useLocation();
  for (const def of app.registry.list()) {
    const base = (def.basePath ?? `/${def.name}`).replace(/\/$/, '');
    if (pathname !== base && !pathname.startsWith(`${base}/`)) continue;
    const rest = pathname.slice(base.length).split('/').filter(Boolean);
    if (rest.length === 0) return { resource: def.name, action: 'list' };
    if (rest.length === 1 && rest[0] === 'create') return { resource: def.name, action: 'create' };
    const id = decodeURIComponent(rest[0]!);
    if (rest.length === 2 && rest[1] === 'edit') return { resource: def.name, action: 'edit', id };
    return { resource: def.name, action: 'show', id };
  }
  return undefined;
}
