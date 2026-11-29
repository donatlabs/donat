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
import { pluralLabel, recordName, singularLabel } from '../panel/resource-meta';
import { useRouteMatch } from './route-match';

interface Crumb {
  label: string;
  href?: string;
}

/**
 * Where this screen is: the resource's list, the record, and the action on
 * it. Every crumb but the last is a link back.
 */
export function AppBreadcrumbs(): ReactElement | null {
  const app = useApp();
  const match = useRouteMatch();
  const { pathname } = useLocation();
  const query = useOne(match?.resource ?? 'users', {
    id: match?.id ?? '',
    enabled: Boolean(match?.id),
  });
  if (!match) {
    if (pathname !== '/account') return null;
    return (
      <Breadcrumb data-testid="header-breadcrumbs">
        <BreadcrumbList>
          <BreadcrumbItem>
            <BreadcrumbPage>Your account</BreadcrumbPage>
          </BreadcrumbItem>
        </BreadcrumbList>
      </Breadcrumb>
    );
  }

  const def = app.registry.get(match.resource);
  const crumbs: Crumb[] = [{ label: pluralLabel(def, match.resource), href: `/${match.resource}` }];
  if (match.action === 'create') crumbs.push({ label: 'New' });
  if (match.id) {
    const named = recordName(query.data?.data as Record<string, unknown> | undefined, def);
    // A record named only by its id is called what it is, as on its page.
    const title = named && named !== match.id ? named : singularLabel(def, match.resource);
    crumbs.push({
      label: title,
      href: hrefFor(app.registry, match.resource, { action: 'show', id: match.id }),
    });
    if (match.action === 'edit') crumbs.push({ label: 'Edit' });
  }

  return (
    <Breadcrumb data-testid="header-breadcrumbs" className="min-w-0">
      <BreadcrumbList className="flex-nowrap">
        {crumbs.map((crumb, index) => {
          const last = index === crumbs.length - 1;
          return (
            <Fragment key={`${index}-${crumb.label}`}>
              {index > 0 ? <BreadcrumbSeparator /> : null}
              <BreadcrumbItem className="min-w-0">
                {last || !crumb.href ? (
                  <BreadcrumbPage className="truncate">{crumb.label}</BreadcrumbPage>
                ) : (
                  <BreadcrumbLink render={<Link to={crumb.href} />} className="truncate">
                    {crumb.label}
                  </BreadcrumbLink>
                )}
              </BreadcrumbItem>
            </Fragment>
          );
        })}
      </BreadcrumbList>
    </Breadcrumb>
  );
}
