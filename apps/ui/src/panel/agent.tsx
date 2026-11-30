import { useCallback, useEffect, useMemo, useState, type ReactElement, type ReactNode } from 'react';
import { Link, useLocation } from 'react-router';
import {
  ArrowRightIcon,
  BookOpenIcon,
  BrainIcon,
  ChartColumnIcon,
  ClipboardCheckIcon,
  Link2Icon,
  LockIcon,
  MessageCircleQuestionIcon,
  ScrollTextIcon,
  type LucideIcon,
  ServerIcon,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { CodeBlock, CodeBlockContent } from '@/components/ui/code-block';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  Item,
  ItemActions,
  ItemContent,
  ItemDescription,
  ItemGroup,
  ItemMedia,
  ItemTitle,
} from '@/components/ui/item';
import {
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuButton,
  SidebarMenuItem,
} from '@/components/ui/sidebar';
import { cn } from '@/lib/utils';
import { useAuth } from '../auth/auth-context';
import { createMcpClient, mcpErrorMessage, type McpClient } from '../data/mcp-client';
import { useStand } from '../stands/stand-context';
import { ButtonLink } from './link';
import { Page, PageHeader } from './page';
import { EmptyState, ErrorState, LoadingState, RetryButton } from './states';

/**
 * What the agent screens share: which of them a role has, the client they
 * call the engine's MCP tools through, the way a call is loaded, and the
 * pieces more than one of them draws.
 *
 * A screen is offered by `tools/list`, never by a role's name: the engine
 * publishes its context, memory, metric, approval, journal and unanswered-question tools per role in the
 * deployment's `mcp.yaml`, and the screens are those tools rendered. A role
 * the deployment gives none of them sees no Agent group at all; a role sent
 * to a screen it is not given is told so, and nothing is asked of the engine
 * on its behalf.
 */

/** One agent screen: where it lives, and the tools that make it. */
export interface AgentScreen {
  key: 'knowledge' | 'memory' | 'numbers' | 'approvals' | 'journal' | 'unanswered' | 'servers' | 'connections';
  path: string;
  label: string;
  icon: LucideIcon;
  /** Offered when the role is published every one of these… */
  all: string[];
  /** …and at least one of these. */
  any: string[];
}

export const AGENT_SCREENS: AgentScreen[] = [
  {
    key: 'knowledge',
    path: '/agent/knowledge',
    label: 'Knowledge',
    icon: BookOpenIcon,
    all: [],
    any: ['get_instructions', 'describe_schema', 'list_stored_queries'],
  },
  {
    key: 'memory',
    path: '/agent/memory',
    label: 'Memory',
    icon: BrainIcon,
    // What a person's agent stored is read back through list_stored_queries;
    // only a role that may store has anything there.
    all: ['store_query', 'list_stored_queries'],
    any: ['store_query'],
  },
  {
    key: 'numbers',
    path: '/agent/numbers',
    label: 'Numbers',
    icon: ChartColumnIcon,
    all: ['list_cubes', 'describe_cube', 'query_cube'],
    any: ['query_cube'],
  },
  {
    key: 'approvals',
    path: '/agent/approvals',
    label: 'Approvals',
    icon: ClipboardCheckIcon,
    all: [],
    any: ['list_pending_calls', 'list_my_calls'],
  },
  {
    key: 'journal',
    path: '/agent/calls',
    label: 'Calls',
    icon: ScrollTextIcon,
    all: [],
    any: ['list_calls', 'call_totals', 'describe_journal'],
  },
  {
    key: 'unanswered',
    path: '/agent/unanswered',
    label: 'Unanswered',
    icon: MessageCircleQuestionIcon,
    // The questions an assistant could not answer, for a role
    // `context.unanswered.readers` names; reporting them is the agent's.
    all: ['list_unanswered'],
    any: ['list_unanswered'],
  },
  {
    key: 'servers',
    path: '/agent/servers',
    label: 'Servers',
    icon: ServerIcon,
    all: [],
    any: ['describe_upstreams'],
  },
  {
    key: 'connections',
    path: '/agent/connections',
    label: 'Connections',
    icon: Link2Icon,
    all: [],
    any: ['describe_my_connections'],
  },
];

export function offers(screen: AgentScreen, tools: ReadonlySet<string>): boolean {
  return screen.all.every((name) => tools.has(name)) && screen.any.some((name) => tools.has(name));
}

/** The MCP client for the stand being looked at, as its role. */
export function useMcpClient(): McpClient {
  const auth = useAuth();
  const { stand } = useStand();
  return useMemo(() => createMcpClient({ authorize: () => auth.authorize(stand.role), recover: () => auth.recover() }), [auth, stand.role]);
}

/* ------------------------------------------------------------- tools/list */

export type ToolsState =
  | { status: 'loading' }
  | { status: 'ready'; tools: ReadonlySet<string> }
  | { status: 'failed'; message: string };

// One `tools/list` per stand: the nav and the screen under it ask the same
// question, and the answer changes only with a deployment.
const listed = new Map<string, Promise<ReadonlySet<string>>>();
// Every hook asking it: a retry on one screen asks again for all of them, so
// the sidebar's Agent group comes back with the screen that retried.
const askers = new Set<() => void>();

/** Forget what `tools/list` answered — for a test, or after a session ends. */
export function forgetAgentTools(): void {
  listed.clear();
}

export function useAgentTools(): ToolsState & { retry: () => void } {
  const client = useMcpClient();
  const { stand } = useStand();
  const key = `${stand.id}:${stand.role}`;
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<ToolsState>({ status: 'loading' });

  useEffect(() => {
    const askAgain = () => setAttempt((n) => n + 1);
    askers.add(askAgain);
    return () => {
      askers.delete(askAgain);
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let pending = listed.get(key);
    if (!pending) {
      pending = client.listTools().then((tools) => new Set(tools.map((tool) => tool.name)));
      listed.set(key, pending);
      // A failed answer is not kept: the next screen asks again.
      pending.catch(() => listed.delete(key));
    }
    pending.then(
      (tools) => !cancelled && setState({ status: 'ready', tools }),
      (error: unknown) => !cancelled && setState({ status: 'failed', message: mcpErrorMessage(error) }),
    );
    return () => {
      cancelled = true;
    };
  }, [client, key, attempt]);

  const retry = useCallback(() => {
    listed.delete(key);
    setState({ status: 'loading' });
    for (const askAgain of askers) askAgain();
  }, [key]);
  return { ...state, retry };
}

/* -------------------------------------------------------------- one call */

export type CallState<T> =
  | { status: 'idle' }
  | { status: 'loading' }
  | { status: 'ready'; data: T }
  | { status: 'failed'; message: string };

export type ToolCall<T> = CallState<T> & { reload: () => void };

/**
 * One tool call, made when `args` is given and again when it changes;
 * `reload` makes it once more. `null` args make no call.
 */
export function useToolCall<T>(
  name: string,
  args: Record<string, unknown> | null,
): ToolCall<T> {
  const client = useMcpClient();
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<CallState<T>>(args ? { status: 'loading' } : { status: 'idle' });
  const wanted = args ? JSON.stringify(args) : null;

  useEffect(() => {
    if (wanted === null) {
      setState({ status: 'idle' });
      return;
    }
    let cancelled = false;
    setState({ status: 'loading' });
    client.callTool<T>(name, JSON.parse(wanted) as Record<string, unknown>).then(
      (data) => !cancelled && setState({ status: 'ready', data }),
      (error: unknown) => !cancelled && setState({ status: 'failed', message: mcpErrorMessage(error) }),
    );
    return () => {
      cancelled = true;
    };
  }, [client, name, wanted, attempt]);

  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  return { ...state, reload };
}

/* ------------------------------------------------------------------ gate */

/**
 * A screen's frame until `tools/list` has answered: the title, then either the
 * screen — given the tools the role is published — or why it is not here.
 */
export function AgentGate({
  screen,
  title,
  description,
  testId,
  children,
}: {
  screen: AgentScreen['key'];
  title: string;
  description: string;
  testId: string;
  children: (tools: ReadonlySet<string>) => ReactNode;
}): ReactElement {
  const tools = useAgentTools();
  const declared = AGENT_SCREENS.find((entry) => entry.key === screen)!;
  if (tools.status === 'ready' && offers(declared, tools.tools)) return <>{children(tools.tools)}</>;
  return (
    <AgentPage testId={testId}>
      <PageHeader title={title} description={description} />
      {tools.status === 'loading' ? (
        <LoadingState />
      ) : tools.status === 'failed' ? (
        <ErrorState
          title="The engine's tools could not be listed"
          description={tools.message}
          action={<RetryButton onRetry={tools.retry} />}
        />
      ) : (
        <EmptyState
          title="Your role is not given this screen"
          description={`The deployment publishes no ${title.toLowerCase()} tools to the role you are signed in as. Its mcp.yaml decides which roles they are published to.`}
        />
      )}
    </AgentPage>
  );
}

/** The column a workspace block's content sits in (workspace-1…4: max-w-6xl). */
export function AgentPage({ children, testId }: { children: ReactNode; testId?: string }): ReactElement {
  return (
    <Page className="mx-auto w-full max-w-6xl" testId={testId}>
      {children}
    </Page>
  );
}

/* ------------------------------------------------------------------- nav */

/**
 * The sidebar's Agent group: one entry per agent screen the role is given.
 * Nothing at all — not an empty heading — for a role given none, and nothing
 * while the answer is coming or when the engine could not be asked.
 */
export function AgentNav(): ReactElement | null {
  const tools = useAgentTools();
  const { pathname } = useLocation();
  if (tools.status !== 'ready') return null;
  const shown = AGENT_SCREENS.filter((screen) => offers(screen, tools.tools));
  if (shown.length === 0) return null;
  return (
    <SidebarGroup data-testid="agent-nav">
      <SidebarGroupLabel>Agent</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {shown.map((screen) => {
            const active = pathname === screen.path || pathname.startsWith(`${screen.path}/`);
            const Icon = screen.icon;
            return (
              <SidebarMenuItem key={screen.key}>
                <SidebarMenuButton isActive={active} tooltip={screen.label} render={<Link to={screen.path} />}>
                  <Icon />
                  <span>{screen.label}</span>
                </SidebarMenuButton>
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
  );
}

/* ----------------------------------------------------------- empty section */

export interface EmptyItem {
  icon: LucideIcon;
  title: string;
  description: string;
  /** A screen of this panel that says more; omitted when there is none. */
  to?: string;
}

/**
 * Nothing here yet, said the way the empty-section block (empty-section-2)
 * says it: a heading, a line, and outlined items for what will appear — each
 * with a way to a screen that says more, when there is one.
 */
export function AgentEmpty({
  title,
  description,
  items,
  testId,
}: {
  title: string;
  description: string;
  items: EmptyItem[];
  testId?: string;
}): ReactElement {
  return (
    <section className="flex flex-col gap-4" data-testid={testId}>
      <div className="space-y-1">
        <h2 className="mb-0 text-card-foreground heading-sm">{title}</h2>
        <p className="text-sm text-pretty text-muted-foreground">{description}</p>
      </div>
      <ItemGroup className={cn('grid', items.length > 1 && 'md:grid-cols-2')}>
        {items.map((item) => {
          const Icon = item.icon;
          return (
            <Item key={item.title} variant="outline" className="items-start">
              <ItemMedia variant="icon">
                <Icon className="text-primary" />
              </ItemMedia>
              <ItemContent>
                <ItemTitle>{item.title}</ItemTitle>
                <ItemDescription>{item.description}</ItemDescription>
              </ItemContent>
              {item.to ? (
                <ItemActions>
                  <ButtonLink to={item.to} variant="ghost" size="icon" aria-label={`Open ${item.title}`}>
                    <ArrowRightIcon />
                  </ButtonLink>
                </ItemActions>
              ) : null}
            </Item>
          );
        })}
      </ItemGroup>
    </section>
  );
}

/* ----------------------------------------------------------- a tool call */

/** A value as a call's argument reads in one line. */
export function argumentText(value: unknown): string {
  if (typeof value === 'string') return value;
  return JSON.stringify(value);
}

/** A call's arguments, each as `name value`, in the order they were given. */
export function ArgumentChips({ args, className }: { args: Record<string, unknown>; className?: string }): ReactElement {
  const entries = Object.entries(args);
  if (entries.length === 0) {
    return <span className={cn('text-xs text-muted-foreground', className)}>No arguments</span>;
  }
  return (
    <span className={cn('flex min-w-0 flex-wrap gap-1.5', className)}>
      {entries.map(([name, value]) => (
        <span
          key={name}
          className="inline-flex h-6 max-w-full min-w-0 items-center gap-1 rounded-md bg-muted px-2 font-mono text-xs"
        >
          <span className="shrink-0 text-muted-foreground">{name}</span>
          <span className="truncate text-foreground">{argumentText(value)}</span>
        </span>
      ))}
    </span>
  );
}

/** A tool's name, as code. */
export function ToolName({ name }: { name: string }): ReactElement {
  return (
    <Badge variant="outline" className="font-mono font-normal">
      {name}
    </Badge>
  );
}

/** The tags a pair was stored or written with, comma-separated by the engine. */
export function tagsOf(tags: string | undefined): string[] {
  return (tags ?? '')
    .split(',')
    .map((tag) => tag.trim())
    .filter(Boolean);
}

/** A question paired with a tool call, as `list_stored_queries` returns one. */
export interface WorkedExample {
  nl_query: string;
  tool: string;
  arguments: Record<string, unknown>;
  tags: string;
  notes?: string;
  source: string;
  path: string;
}

/** What only the caller's own agent stored carries this source. */
export const AGENT_SOURCE = 'agent';

/**
 * One question and the call that answers it, whole: the dialog block
 * (dialog-1) with the call's arguments as code and the author's notes.
 */
export function CallDialog({
  example,
  onClose,
}: {
  example: WorkedExample | null;
  onClose: () => void;
}): ReactElement {
  const stored = example?.source === AGENT_SOURCE;
  return (
    <Dialog open={example !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-lg" data-testid="call-dialog">
        {example ? (
          <>
            <DialogHeader className="gap-2">
              <DialogTitle className="mb-0 pr-8 leading-snug heading-xs">{example.nl_query}</DialogTitle>
              <DialogDescription className="text-pretty">
                {stored
                  ? 'Stored by your agent after this call answered you. Only you are shown it.'
                  : `Written in ${example.path}, and given to every role the file names.`}
              </DialogDescription>
            </DialogHeader>
            <div className="flex flex-wrap items-center gap-2">
              <ToolName name={example.tool} />
              {tagsOf(example.tags).map((tag) => (
                <Badge key={tag} variant="secondary" className="font-normal">
                  {tag}
                </Badge>
              ))}
            </div>
            <CodeBlock size="sm">
              <CodeBlockContent wrap>{JSON.stringify(example.arguments, null, 2)}</CodeBlockContent>
            </CodeBlock>
            {example.notes ? (
              <p className="rounded-lg border bg-muted/30 px-3.5 py-3 text-sm leading-relaxed text-pretty">
                {example.notes}
              </p>
            ) : null}
          </>
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

/** A moment, as these screens print one: the day and the time, in the reader's zone. */
export function formatWhen(iso: string | null | undefined): string {
  if (!iso) return '';
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  return at.toLocaleString('en-US', { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
}

/** Read-only, said once, in the muted note the workspace blocks use for a state. */
export function ReadOnlyNote({ title, children }: { title: string; children: ReactNode }): ReactElement {
  return (
    <div role="note" className="flex flex-col gap-3 rounded-xl border bg-muted/50 p-4 sm:flex-row sm:items-center">
      <span className="flex size-8 shrink-0 items-center justify-center rounded-full border border-muted-foreground/60">
        <LockIcon className="size-3.5" aria-hidden="true" />
      </span>
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <p className="text-sm font-medium">{title}</p>
        <p className="text-sm text-pretty text-muted-foreground">{children}</p>
      </div>
    </div>
  );
}
