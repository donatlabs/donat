import type { ReactElement, ReactNode } from 'react';
import { Navigate } from 'react-router';
import { useApp } from '@refinest/react';
import { useStand } from '../stands/stand-context';
import { AGENT_SCREENS, ScreenSkeleton, offers, useAgentTools } from './agent';
import { ButtonLink } from './link';
import { Page, PageHeader } from './page';
import { useCanRead, useReadableResources } from './readable';
import { pluralLabel } from './resource-meta';
import { EmptyState } from './states';
import { ContextLanding, useContextResource } from '../layout/context-nav';

/**
 * Where a role may go, decided from what the engine says it may do — the
 * role's own schema (`useReadableResources`) and the agent tools it is
 * published (`tools/list`) — never by sending it somewhere to be refused.
 *
 * A list the role cannot read is not a screen that fails: it is never linked
 * (the sidebar leaves it out), never landed on, and an address that names it
 * anyway says so in the empty-section block's words (empty-section-1)
 * without asking the engine for a single row.
 */

/** The page while it is being worked out where a person may go: a skeleton, never a refused list. */
function Working({ testId }: { testId: string }): ReactElement {
  return (
    <Page testId={testId}>
      <ScreenSkeleton />
    </Page>
  );
}

/**
 * The panel's first screen for this role: the chosen record's page when the
 * stand is about one record at a time (`context`), else the first resource it may read,
 * else the first agent screen it is offered — the agent overview, when the
 * role has any of the tools behind its cards — else the person's own account.
 */
export function Landing(): ReactElement {
  const app = useApp();
  const { stand } = useStand();
  const readable = useReadableResources();
  const tools = useAgentTools();
  const context = useContextResource();
  if (readable === undefined) return <Working testId="landing-loading" />;
  // A stand about one record at a time opens on the chosen one's page, or on
  // the list when there is none yet.
  if (context && readable.includes(context.name)) {
    return <ContextLanding resource={context} loading={<Working testId="landing-loading" />} />;
  }
  // Never a resource the sidebar does not list (`nav: false`): it is read from the records it points at.
  const listed = (name: string) => stand.resources.find((entry) => entry.name === name)?.nav !== false;
  const first = app.registry.list().find((def) => readable.includes(def.name) && listed(def.name));
  if (first) return <Navigate to={`/${first.name}`} replace />;
  if (tools.status === 'loading') return <Working testId="landing-loading" />;
  const screen = tools.status === 'ready' ? AGENT_SCREENS.find((entry) => offers(entry, tools.tools)) : undefined;
  return <Navigate to={screen?.path ?? '/account'} replace />;
}

/**
 * A resource's screens — list, record, create, edit — for a role that may
 * read it. Nothing under it is mounted until that is known, so a role that
 * may not read it asks the engine nothing.
 */
export function ReadableResource({
  resource,
  checking,
  children,
}: {
  resource: string;
  /** What is drawn while that is found out: the screen's own skeleton. */
  checking?: ReactNode;
  children: ReactNode;
}): ReactElement {
  const app = useApp();
  const { stand } = useStand();
  const entry = stand.resources.find((candidate) => candidate.name === resource);
  const readable = useCanRead(entry);
  if (readable === undefined) return checking ? <>{checking}</> : <Working testId="resource-checking" />;
  if (readable) return <>{children}</>;
  const plural = pluralLabel(app.registry.get(resource), resource);
  return (
    <Page testId="resource-unreadable">
      <PageHeader title={plural} />
      <EmptyState
        title={`Your role cannot read ${plural}`}
        description={`This deployment gives your role no access to ${plural.toLowerCase()}. Whoever operates it decides what each role may read; ask them if you need to see these.`}
        action={
          <ButtonLink to="/" variant="outline">
            Go to the start
          </ButtonLink>
        }
        testId="resource-unreadable-state"
      />
    </Page>
  );
}
