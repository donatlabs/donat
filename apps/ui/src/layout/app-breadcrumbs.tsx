import { Fragment, type ReactElement } from 'react';
import { Link, useLocation } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp, useOne } from '@refinest/react';
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from '@/components/ui/breadcrumb';
import { cn } from '@/lib/utils';
import { AGENT_SCREENS, screenAt } from '../panel/agent';
import { SETTINGS_SCREENS } from '../panel/provisioning';
import { recordTitles, titleRelation, usePresentation, useRelatedName } from '../panel/presentation';
import { useCanRead } from '../panel/readable';
import { pluralLabel, singularLabel } from '../panel/resource-meta';
import { useStand } from '../stands/stand-context';
import { useRouteMatch } from './route-match';

export interface Crumb {
  label: string;
  /** A way back; a nav group has none. */
  href?: string;
}

/** The sidebar's groups that are not resources, each with the screens under it. */
const NAV_GROUPS: { label: string; screens: { path: string; label: string }[] }[] = [
  { label: 'Agent', screens: AGENT_SCREENS },
  { label: 'Settings', screens: SETTINGS_SCREENS },
];

/**
 * Where a screen that is not a resource is, by the sidebar's own words: its
 * group, then its name ("Agent › Approvals", "Settings › Provisioning"), or
 * "Your account". `undefined` for a path the sidebar does not list.
 */
export function screenCrumbs(pathname: string): Crumb[] | undefined {
  if (pathname === '/account') return [{ label: 'Your account', href: '/account' }];
  // Reached from the header's "Onboard your agent", not from the sidebar.
  if (pathname === '/agent/connect') return [{ label: 'Agent' }, { label: 'Connect your agent', href: pathname }];
  for (const group of NAV_GROUPS) {
    // The most specific path: the overview's `/agent` is above every agent screen's.
    const screen = screenAt(group.screens, pathname);
    if (screen) return [{ label: group.label }, { label: screen.label, href: screen.path }];
  }
  return undefined;
}

/**
 * Where this screen is — app-shell-4's breadcrumbs: for a resource, its list,
 * the record and the action on it; for any other screen, its sidebar group
 * and its name. Every crumb but the last that has a page is a link back, and
 * below `md` only the last is shown.
 */
export function AppBreadcrumbs(): ReactElement | null {
  const app = useApp();
  const match = useRouteMatch();
  const { pathname } = useLocation();
  const { stand } = useStand();
  // The record is named only for a role that may read it: otherwise its
  // page says so, and the crumb asking for it would be a refused query.
  const readable = useCanRead(match?.id ? stand.resources.find((entry) => entry.name === match.resource) : undefined);
  const query = useOne(match?.resource ?? 'users', {
    id: match?.id ?? '',
    enabled: Boolean(match?.id) && readable === true,
  });

  // The record is named as its own page titles it: the presentation's title
  // first (a person by their name), then the display field — or, for one
  // titled by a relation (an invitation), the related record's name.
  const def = match ? app.registry.get(match.resource) : undefined;
  const presentation = usePresentation(match?.resource ?? '');
  const shown = match?.id ? (query.data?.data as Record<string, unknown> | undefined) : undefined;
  const relation = shown ? titleRelation(shown, def, presentation) : undefined;
  const related = useRelatedName(relation?.to, relation?.id);
  const named = related ?? (shown ? recordTitles(shown, def, presentation).title : '');

  let crumbs: Crumb[];
  if (!match) {
    const screen = screenCrumbs(pathname);
    if (!screen) return null;
    crumbs = screen;
  } else {
    crumbs = [{ label: pluralLabel(def, match.resource), href: `/${match.resource}` }];
    // A stand's own create dialog says its own word ("Invite").
    if (match.action === 'create') crumbs.push({ label: presentation.create?.label ?? 'New' });
    if (match.id) {
      // A record named only by its id is called what it is, as on its page.
      const title = named && named !== match.id ? named : singularLabel(def, match.resource);
      crumbs.push({
        label: title,
        href: hrefFor(app.registry, match.resource, { action: 'show', id: match.id }),
      });
      if (match.action === 'edit') crumbs.push({ label: 'Edit' });
    }
  }

  return (
    <Breadcrumb data-testid="header-breadcrumbs" className="min-w-0">
      <BreadcrumbList className="flex-nowrap">
        {crumbs.map((crumb, index) => {
          const last = index === crumbs.length - 1;
          return (
            <Fragment key={`${index}-${crumb.label}`}>
              {index > 0 ? <BreadcrumbSeparator className="hidden md:block" /> : null}
              <BreadcrumbItem className={cn('min-w-0', !last && 'hidden md:inline-flex')}>
                {last ? (
                  <BreadcrumbPage className="truncate">{crumb.label}</BreadcrumbPage>
                ) : crumb.href ? (
                  <BreadcrumbLink render={<Link to={crumb.href} />} className="truncate">
                    {crumb.label}
                  </BreadcrumbLink>
                ) : (
                  <span className="truncate">{crumb.label}</span>
                )}
              </BreadcrumbItem>
            </Fragment>
          );
        })}
      </BreadcrumbList>
    </Breadcrumb>
  );
}
