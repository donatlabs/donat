import type { ReactElement, ReactNode } from 'react';
import { Link, useLocation, useNavigate } from 'react-router';
import { cn } from '@/lib/utils';
import { ScreenTabs, useAgentTools } from './agent';
import { SETTINGS_SCREENS } from './provisioning';

/**
 * Settings as one place: the settings block (settings-1) — its sections listed
 * down the left beside the open one, and a select instead at phone width —
 * so the sidebar carries a single Settings entry (app-shell-5's secondary
 * "Settings") rather than every section of it. Each section keeps its own page
 * header; this adds only the list of sections around it.
 */
export function SettingsLayout({ children }: { children: ReactNode }): ReactElement {
  const { pathname } = useLocation();
  const navigate = useNavigate();
  const tools = useAgentTools();
  // A section that needs a tool is listed once `tools/list` gives it.
  const screens = SETTINGS_SCREENS.filter(
    (screen) => !screen.tool || (tools.status === 'ready' && tools.tools.has(screen.tool)),
  );
  const current = screens.find((screen) => screen.path === pathname) ?? SETTINGS_SCREENS.find((screen) => screen.path === pathname) ?? screens[0];
  return (
    <div className="mx-auto flex w-full max-w-6xl flex-col md:flex-row" data-testid="settings-layout">
      <nav aria-label="Settings" className="hidden w-52 shrink-0 py-6 pl-6 md:block lg:pl-8" data-testid="settings-sections">
        <ul className="flex flex-col gap-1">
          {screens.map((screen) => {
            const active = screen.path === current.path;
            const Icon = screen.icon;
            return (
              <li key={screen.path}>
                <Link
                  to={screen.path}
                  aria-current={active ? 'page' : undefined}
                  className={cn(
                    'flex items-center gap-2 rounded-md px-3 py-2 text-sm font-medium text-muted-foreground hover:bg-accent-foreground/10 [&_svg]:size-4',
                    active && 'bg-accent-foreground/5 text-accent-foreground',
                  )}
                  data-testid={`settings-section-${screen.path.split('/').pop()}`}
                >
                  <Icon aria-hidden />
                  {screen.label}
                </Link>
              </li>
            );
          })}
        </ul>
      </nav>
      <div className="min-w-0 flex-1">
        <div className="px-4 pt-6 sm:px-6 md:hidden">
          <ScreenTabs
            tabs={screens.map((screen) => ({ value: screen.path, label: screen.label }))}
            value={current.path}
            onChange={(path) => navigate(path)}
            label="Settings"
            testId="settings-sections-mobile"
          />
        </div>
        {children}
      </div>
    </div>
  );
}
