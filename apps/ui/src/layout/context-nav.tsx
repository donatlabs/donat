import type { ReactElement } from 'react';
import { Link, Navigate, useLocation, useNavigate } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp } from '@refinest/react';
import { CheckIcon, ChevronsUpDownIcon, LayoutDashboardIcon, TableIcon } from 'lucide-react';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import {
  SidebarGroup,
  SidebarGroupContent,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSkeleton,
} from '@/components/ui/sidebar';
import { DonatMark } from '../components/brand';
import { useReadableResources } from '../panel/readable';
import { filteredListHref, relatedResources } from '../panel/resource-show';
import { pluralLabel, singularLabel } from '../panel/resource-meta';
import { useStand } from '../stands/stand-context';
import { useContextChoice, useContextResource } from './context-choice';

export { useContextChoice, useContextResource } from './context-choice';
import type { StandResource } from '../stands/types';
import { RESOURCE_ICON_NAMES, isResourceIconName } from './resource-icons';

/**
 * The records the rest of the stand is about (`context: true`, a console's
 * organizations), on the app shell block whose sidebar starts with the
 * workspace (app-shell-5): its header is a button naming the one chosen, with
 * the others under it, and the primary entries below have no group heading —
 * the chosen record's overview and every resource that points at it, each a
 * tab of its page (`?tab=`).
 *
 * Which one is chosen: the one the address is on, else the last one opened
 * in this browser, else the first.
 */

/** Where a section's rows are made and listed: the relation, the chosen record, its page. */
export interface SectionScope {
  field: string;
  id: string;
  href: string;
}

/**
 * Where `resource` sits inside the chosen record, when it is one of that
 * record's sections: the relation that points at it, the chosen record, and
 * the section's page — what a new row of it is made in, and where closing
 * its form goes back to. `pending` while the chosen record is not known yet,
 * so a form is not drawn without it; no `scope` outside a context stand or for
 * a resource that is not a section.
 */
export function useSectionScope(resource: string): { pending: boolean; scope?: SectionScope } {
  const app = useApp();
  const context = useContextResource();
  const section = context
    ? relatedResources(app.registry.list(), context.name).find(
        ({ def }) => def.name === resource && def.name !== context.name,
      )
    : undefined;
  const choice = useContextChoice(context ?? ({ name: resource } as StandResource), Boolean(section));
  if (!context || !section) return { pending: false };
  if (choice.loading) return { pending: true };
  if (!choice.current) return { pending: false };
  const list = hrefFor(app.registry, resource, { action: 'list' });
  return {
    pending: false,
    scope: {
      field: section.via,
      id: choice.current.id,
      href: filteredListHref(list, resource, { field: section.via, op: 'eq', value: choice.current.id }),
    },
  };
}

/** The sidebar's header: the chosen record, and the others to switch to. */
export function ContextSwitcher({ resource }: { resource: StandResource }): ReactElement {
  const app = useApp();
  const navigate = useNavigate();
  const { loading, choices, current, base } = useContextChoice(resource);
  const plural = pluralLabel(app.registry.get(resource.name), resource.name);
  const mark = (
    <div className="flex aspect-square size-8 items-center justify-center">
      <DonatMark />
    </div>
  );
  if (loading || !current) {
    return (
      <SidebarMenu>
        <SidebarMenuItem>
          <SidebarMenuButton size="lg" render={<Link to={base} />} data-testid="context-switcher">
            {mark}
            <span className="truncate font-heading text-base font-medium tracking-tight">{plural}</span>
          </SidebarMenuButton>
        </SidebarMenuItem>
      </SidebarMenu>
    );
  }
  return (
    <SidebarMenu>
      <SidebarMenuItem>
        <DropdownMenu>
          <DropdownMenuTrigger
            data-testid="context-switcher"
            render={<SidebarMenuButton size="lg" className="data-popup-open:bg-sidebar-accent" />}
          >
            {mark}
            <div className="grid flex-1 text-left text-sm leading-tight">
              <span className="truncate font-heading text-base font-medium tracking-tight">{current.title}</span>
              {current.subtitle ? <span className="truncate text-xs text-muted-foreground">{current.subtitle}</span> : null}
            </div>
            <ChevronsUpDownIcon className="ml-auto size-4 text-muted-foreground" />
          </DropdownMenuTrigger>
          <DropdownMenuContent className="min-w-56" side="bottom" align="start">
            <DropdownMenuGroup>
              <DropdownMenuLabel>{plural}</DropdownMenuLabel>
              {choices.map((choice) => (
                <DropdownMenuItem key={choice.id} onClick={() => navigate(`${base}/${choice.id}`)}>
                  <span className="truncate">{choice.title}</span>
                  {choice.id === current.id ? <CheckIcon className="ml-auto" /> : null}
                </DropdownMenuItem>
              ))}
            </DropdownMenuGroup>
          </DropdownMenuContent>
        </DropdownMenu>
      </SidebarMenuItem>
    </SidebarMenu>
  );
}

/** The chosen record's entries: its overview, then what points at it. */
export function ContextNav({ resource }: { resource: StandResource }): ReactElement | null {
  const app = useApp();
  const { stand } = useStand();
  const { pathname } = useLocation();
  const readable = useReadableResources();
  const { loading, current, base } = useContextChoice(resource);
  if (loading || readable === undefined) {
    return (
      <SidebarGroup aria-busy="true" data-testid="context-nav-loading">
        <SidebarGroupContent>
          <SidebarMenu>
            {[0, 1, 2].map((index) => (
              <SidebarMenuItem key={index}>
                <SidebarMenuSkeleton showIcon />
              </SidebarMenuItem>
            ))}
          </SidebarMenu>
        </SidebarGroupContent>
      </SidebarGroup>
    );
  }
  if (!current) return null;
  const page = `${base}/${current.id}`;
  const onPage = pathname === page;
  // A record that points at its own kind (a parent organization) is not a
  // section of itself: its list is the switcher's.
  const related = relatedResources(app.registry.list(), resource.name).filter(
    ({ def }) => def.name !== resource.name && readable.includes(def.name),
  );
  const single = singularLabel(app.registry.get(resource.name), resource.name);
  const entries = [
    { key: 'overview', label: 'Overview', href: page, section: page, Icon: LayoutDashboardIcon },
    ...related.map(({ def, via }) => {
      const declared = stand.resources.find((entry) => entry.name === def.name)?.icon;
      const list = hrefFor(app.registry, def.name, { action: 'list' });
      return {
        key: def.name,
        label: pluralLabel(def, def.name),
        // A page of its own: the section's list, showing only this record's rows.
        href: filteredListHref(list, def.name, { field: via, op: 'eq', value: current.id }),
        section: list.replace(/\/$/, ''),
        Icon: (isResourceIconName(declared) ? RESOURCE_ICON_NAMES[declared] : undefined) ?? TableIcon,
      };
    }),
  ];
  return (
    <SidebarGroup data-testid="context-nav" aria-label={`${single}: ${current.title}`}>
      <SidebarGroupContent>
        <SidebarMenu>
          {entries.map(({ key, label, href, section, Icon }) => {
            // The overview is the record's own page; a section is its list
            // and every record opened from it.
            const active = key === 'overview' ? onPage : pathname === section || pathname.startsWith(`${section}/`);
            return (
              <SidebarMenuItem key={key}>
                <SidebarMenuButton
                  isActive={active}
                  tooltip={label}
                  render={<Link to={href} aria-current={active ? 'page' : undefined} />}
                >
                  <Icon />
                  <span className="truncate">{label}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

/** The first screen of a stand about one record at a time: the chosen one's page, or the list when there is none. */
export function ContextLanding({ resource, loading }: { resource: StandResource; loading: ReactElement }): ReactElement {
  const { loading: waiting, current, base } = useContextChoice(resource);
  if (waiting) return loading;
  return <Navigate to={current ? `${base}/${current.id}` : base} replace />;
}
