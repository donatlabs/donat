import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactElement,
  type ReactNode,
} from 'react';
import { Link, useLocation, useSearchParams } from 'react-router';
import {
  BookOpenIcon,
  BrainIcon,
  ChartColumnIcon,
  ClipboardCheckIcon,
  CodeIcon,
  LayoutDashboardIcon,
  Link2Icon,
  LockIcon,
  MessageCircleQuestionIcon,
  ScrollTextIcon,
  type LucideIcon,
  ServerIcon,
  UsersIcon,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { CodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton } from '@/components/ui/code-block';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import {
  SidebarGroup,
  SidebarGroupContent,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
} from '@/components/ui/sidebar';
import { Skeleton } from '@/components/ui/skeleton';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { useAuth } from '../auth/auth-context';
import { createMcpClient, mcpErrorMessage, type McpClient } from '../data/mcp-client';
import { useStand } from '../stands/stand-context';
import { CopyButton, IdValue } from './ids';
import { ButtonLink } from './link';
import { Page, PageHeader, PageNotice } from './page';
import { useRefreshable } from './refresh';
import { EmptyState, ErrorState, RetryButton } from './states';
import { DataTable, type Column } from './table';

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
  key: 'overview' | 'knowledge' | 'memory' | 'numbers' | 'approvals' | 'journal' | 'unanswered' | 'servers' | 'connections';
  path: string;
  label: string;
  icon: LucideIcon;
  /** Offered when the role is published every one of these… */
  all: string[];
  /** …and at least one of these. */
  any: string[];
}

/**
 * The tools behind the overview's cards: what was called and what could not
 * be answered (counted), what waits for a decision, and what the role's
 * agent is given and has stored. A role with none of them has no overview —
 * its first agent screen is the screen its one tool makes.
 */
export const OVERVIEW_TOOLS = [
  'call_totals',
  'unanswered_totals',
  'list_unanswered',
  'list_pending_calls',
  'list_my_calls',
  'get_instructions',
  'list_stored_queries',
  'list_skills',
  'recall_facts',
] as const;

export const AGENT_SCREENS: AgentScreen[] = [
  {
    key: 'overview',
    path: '/agent',
    label: 'Overview',
    icon: LayoutDashboardIcon,
    all: [],
    any: [...OVERVIEW_TOOLS],
  },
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

/**
 * Which of `screens` a path is on: the one whose path is the longest that
 * the path is or lies under. The overview's `/agent` is above every other
 * agent screen's path, so a plain "starts with" would put every agent screen
 * under it.
 */
export function screenAt<T extends { path: string }>(screens: readonly T[], pathname: string): T | undefined {
  let found: T | undefined;
  for (const screen of screens) {
    const at = pathname === screen.path || pathname.startsWith(`${screen.path}/`);
    if (at && (!found || screen.path.length > found.path.length)) found = screen;
  }
  return found;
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
// A refresh in flight, per stand: the nav and the screen both refresh, and
// one `tools/list` answers both.
const relisting = new Map<string, Promise<ReadonlySet<string>>>();

/** Forget what `tools/list` answered — for a test, or after a session ends. */
export function forgetAgentTools(): void {
  listed.clear();
  relisting.clear();
  lastPending.clear();
}

function relist(key: string, client: McpClient): Promise<ReadonlySet<string>> {
  let pending = relisting.get(key);
  if (!pending) {
    pending = client.listTools().then((tools) => new Set(tools.map((tool) => tool.name)));
    relisting.set(key, pending);
    listed.set(key, pending);
    const settled = pending;
    settled.then(
      () => relisting.delete(key),
      () => {
        relisting.delete(key);
        if (listed.get(key) === settled) listed.delete(key);
      },
    );
  }
  return pending;
}

export function useAgentTools(): ToolsState & { retry: () => void } {
  const client = useMcpClient();
  const { stand } = useStand();
  const key = `${stand.id}:${stand.role}`;
  const [attempt, setAttempt] = useState(0);
  const [state, setState] = useState<ToolsState>({ status: 'loading' });
  const [refreshing, setRefreshing] = useState(false);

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

  // The header's Refresh asks `tools/list` again without emptying the screen:
  // what is shown stays until the answer comes, and a failed refresh keeps it.
  const refresh = useCallback(() => {
    setRefreshing(true);
    relist(key, client)
      .then(
        (tools) => setState({ status: 'ready', tools }),
        () => {},
      )
      .finally(() => setRefreshing(false));
  }, [client, key]);
  useRefreshable(refresh, state.status === 'loading' || refreshing);

  return { ...state, retry };
}

/* -------------------------------------------------------------- one call */

// Reads in flight, per sign-in (the auth provider's value) and per question:
// a second asker of the same thing while the first waits gets its answer.
// Only while it is in flight — a later ask, a Refresh, asks the engine again.
const inFlight = new WeakMap<object, Map<string, Promise<unknown>>>();

function shared<T>(owner: object, key: string, ask: () => Promise<T>): Promise<T> {
  let calls = inFlight.get(owner);
  if (!calls) {
    calls = new Map();
    inFlight.set(owner, calls);
  }
  const running = calls.get(key);
  if (running) return running as Promise<T>;
  const asked = ask();
  const settle = () => calls.delete(key);
  asked.then(settle, settle);
  calls.set(key, asked);
  return asked;
}

export type CallState<T> =
  | { status: 'idle' }
  | { status: 'loading' }
  | { status: 'ready'; data: T }
  | { status: 'failed'; message: string };

export type ToolCall<T> = CallState<T> & {
  /** Ask again from the loading state: Try again. */
  reload: () => void;
  /** Ask again keeping what is shown until the answer comes: the header's Refresh. */
  refresh: () => void;
  /** A refresh is in flight. */
  refreshing: boolean;
};

/**
 * One tool call, made when `args` is given and again when it changes;
 * `reload` makes it once more. `null` args make no call. Every call
 * registers with the header's Refresh, which `refresh`es it.
 *
 * An answer is shown only for the arguments it answers: while new arguments
 * are being asked, the call is loading, never the previous answer under the
 * new question (old rows read with a new grouping, an old cursor sent with a
 * new window). A refresh of the same arguments keeps what is shown until its
 * answer comes.
 *
 * Calls asking the same tool the same thing at the same time share one
 * request (`shared`): the nav's pending badge, the Approvals tab's count and
 * the inbox's first page are one `list_pending_calls`, not three.
 */
export function useToolCall<T>(
  name: string,
  args: Record<string, unknown> | null,
): ToolCall<T> {
  const client = useMcpClient();
  const auth = useAuth();
  const { stand } = useStand();
  const [attempt, setAttempt] = useState(0);
  const wanted = args ? JSON.stringify(args) : null;
  // What was answered, and for which arguments.
  const [answered, setAnswered] = useState<{ wanted: string | null; state: CallState<T> }>(() => ({
    wanted,
    state: args ? { status: 'loading' } : { status: 'idle' },
  }));
  const [refreshing, setRefreshing] = useState(false);
  const quiet = useRef(false);

  useEffect(() => {
    const keep = quiet.current;
    quiet.current = false;
    if (wanted === null) {
      setRefreshing(false);
      setAnswered({ wanted, state: { status: 'idle' } });
      return;
    }
    let cancelled = false;
    setRefreshing(keep);
    if (!keep) setAnswered({ wanted, state: { status: 'loading' } });
    shared(auth, `${stand.id}\n${stand.role}\n${name}\n${wanted}`, () =>
      client.callTool<T>(name, JSON.parse(wanted) as Record<string, unknown>),
    ).then(
      (data) => {
        if (cancelled) return;
        setAnswered({ wanted, state: { status: 'ready', data } });
        setRefreshing(false);
      },
      (error: unknown) => {
        if (cancelled) return;
        setAnswered({ wanted, state: { status: 'failed', message: mcpErrorMessage(error) } });
        setRefreshing(false);
      },
    );
    return () => {
      cancelled = true;
    };
  }, [auth, stand.id, stand.role, client, name, wanted, attempt]);

  const state: CallState<T> =
    wanted === null ? { status: 'idle' } : answered.wanted === wanted ? answered.state : { status: 'loading' };
  const reload = useCallback(() => setAttempt((n) => n + 1), []);
  const refresh = useCallback(() => {
    quiet.current = true;
    setAttempt((n) => n + 1);
  }, []);
  useRefreshable(refresh, state.status === 'loading' || refreshing);
  return { ...state, reload, refresh, refreshing: refreshing && answered.wanted === wanted };
}

/* ------------------------------------------------------------------ gate */

/**
 * A screen's frame until `tools/list` has answered: the title, then either the
 * screen — given the tools the role is published — or why it is not here.
 * While it waits it draws the skeleton the screens' own lists draw, so a first
 * load is one skeleton, not a spinner and then a skeleton.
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
  // What waits for the person is said on every agent screen but the one
  // where it is decided, under the screen's header.
  const notice =
    screen !== 'approvals' && tools.status === 'ready' && tools.tools.has('list_pending_calls') ? <PendingBanner /> : null;
  if (tools.status === 'ready' && offers(declared, tools.tools)) {
    return <PageNotice.Provider value={notice}>{children(tools.tools)}</PageNotice.Provider>;
  }
  return (
    <Page testId={testId}>
      <PageHeader title={title} description={description} />
      {tools.status === 'loading' ? (
        <ScreenSkeleton />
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
    </Page>
  );
}

/* ------------------------------------------------------------------- nav */

/**
 * The sidebar's Agent group: one entry per agent screen the role is given.
 * Nothing at all — not an empty heading — for a role given none, and nothing
 * while the answer is coming or when the engine could not be asked.
 *
 * Approvals carries how many calls wait for the person (`SidebarMenuBadge`,
 * as the workspace blocks mark an entry) when the role decides any.
 */
export function AgentNav(): ReactElement | null {
  const tools = useAgentTools();
  const { pathname } = useLocation();
  const pending = pendingLabel(usePendingCount(tools.status === 'ready' && tools.tools.has('list_pending_calls')));
  if (tools.status !== 'ready') return null;
  const shown = AGENT_SCREENS.filter((screen) => offers(screen, tools.tools));
  if (shown.length === 0) return null;
  const current = screenAt(shown, pathname);
  return (
    <SidebarGroup data-testid="agent-nav">
      <SidebarGroupLabel>Agent</SidebarGroupLabel>
      <SidebarGroupContent>
        <SidebarMenu>
          {shown.map((screen) => {
            const active = current?.key === screen.key;
            const Icon = screen.icon;
            return (
              <SidebarMenuItem key={screen.key}>
                <SidebarMenuButton
                  isActive={active}
                  aria-current={active ? 'page' : undefined}
                  tooltip={screen.label}
                  render={<Link to={screen.path} />}
                >
                  <Icon />
                  <span>{screen.label}</span>
                </SidebarMenuButton>
                {screen.key === 'approvals' && pending ? (
                  <SidebarMenuBadge data-testid="agent-nav-pending">
                    {pending}
                    <span className="sr-only"> waiting for you</span>
                  </SidebarMenuBadge>
                ) : null}
              </SidebarMenuItem>
            );
          })}
        </SidebarMenu>
      </SidebarGroupContent>
    </SidebarGroup>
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

/**
 * A tool's name, as code: what a call called, never a message about a tool.
 * Never broken inside the name: where the column is narrower than it, it is
 * cut at the end, and the whole name is in a tooltip.
 */
export function ToolName({ name }: { name: string }): ReactElement {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Badge
            variant="outline"
            className="max-w-full min-w-0 shrink justify-start font-mono font-normal"
            data-testid="tool-name"
          />
        }
      >
        <span className="min-w-0 truncate">{name}</span>
      </TooltipTrigger>
      <TooltipContent className="font-mono">{name}</TooltipContent>
    </Tooltip>
  );
}

/**
 * A GraphQL or REST operation as the journal names it (`query
 * donat_auth_user`): one line, cut at the end where the column is narrower,
 * the whole of it in a tooltip — never wrapped inside a name.
 */
/** What a call the journal names no tool or operation for is, in words. */
export const UNNAMED_CALL = 'A call the engine refused before it named a tool';

/**
 * What a journalled call called, as the journal recorded it: an MCP tool as
 * `ToolName`, any other operation as `OperationName` — or, where the engine
 * refused the call before it named one (a malformed request, an argument it
 * does not know), that, said in words. Never a made-up name like "unknown".
 */
export function CalledName({ surface, operation }: { surface: string; operation: string | null | undefined }): ReactElement {
  if (!operation) {
    return (
      // A sentence, not a name: it wraps in its cell (table cells do not wrap
      // by default) rather than push the table's other columns out of view.
      <span className="min-w-0 text-sm text-pretty whitespace-normal text-muted-foreground italic" data-testid="call-unnamed">
        {UNNAMED_CALL}
      </span>
    );
  }
  return surface === 'mcp' ? <ToolName name={operation} /> : <OperationName name={operation} />;
}

export function OperationName({ name }: { name: string }): ReactElement {
  return (
    <Tooltip>
      <TooltipTrigger
        render={<span className="block max-w-full min-w-0 truncate font-mono text-sm" data-testid="operation-name" />}
      >
        {name}
      </TooltipTrigger>
      <TooltipContent className="font-mono">{name}</TooltipContent>
    </Tooltip>
  );
}

/** The tags a pair was stored or written with, comma-separated by the engine. */
export function tagsOf(tags: string | undefined): string[] {
  return (tags ?? '')
    .split(',')
    .map((tag) => tag.trim())
    .filter(Boolean);
}

/**
 * Tags, the one way: outline badges in the body font, as workspace-3 marks a
 * memory's category. Nothing at all when there are none.
 */
export function TagList({
  tags,
  className,
}: {
  /** The engine's comma-separated text, or the tags themselves. */
  tags: string | string[] | undefined;
  className?: string;
}): ReactElement | null {
  const list = Array.isArray(tags) ? tags : tagsOf(tags);
  if (list.length === 0) return null;
  return (
    <ul className={cn('flex min-w-0 flex-wrap gap-1.5', className)} aria-label="Tags" data-testid="tag-list">
      {list.map((tag, index) => (
        // A tag written twice is drawn twice: the key is its place, not its words.
        <li key={index} className="flex">
          <Badge variant="outline" className="font-normal">
            {tag}
          </Badge>
        </li>
      ))}
    </ul>
  );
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

/** One rule of the instructions, as `get_instructions` serves it. */
export interface Rule {
  /** The file's name under `knowledge/rules`, without `.md`. */
  id: string;
  /** Its first paragraph, on one line. */
  summary: string;
  /** All of it, as Markdown, without its heading. */
  body: string;
}

/**
 * The `## rules/<id>.md` sections of the instructions: each rule's id, its
 * first paragraph and the whole of it.
 *
 * Only the engine's own heading starts a rule. A rule's body is the
 * deployment's markdown and may carry `## ` headings of its own; those stay
 * inside the rule they belong to.
 */
export function rulesOf(instructions: string): Rule[] {
  return instructions
    .split(/^## (?=rules\/\S+\.md\s*$)/m)
    .slice(1)
    .map((section) => {
      const [heading = '', ...rest] = section.split('\n');
      const id = heading.trim().replace(/^rules\//, '').replace(/\.md$/, '');
      const body = rest.join('\n').trim();
      const summary = body.split(/\n\s*\n/)[0]?.replace(/\s+/g, ' ') ?? '';
      return { id, summary, body };
    });
}

/** What only the caller's own agent stored carries this source. */
export const AGENT_SOURCE = 'agent';

/** "Show the call": the one button that opens a question's call, on every screen that lists one. */
export function ShowCallButton({
  question,
  onOpen,
}: {
  /** The question whose call it opens, for the button's name. */
  question: string;
  onOpen: () => void;
}): ReactElement {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={`Show the call for: ${question}`}
            onClick={(event) => {
              event.stopPropagation();
              onOpen();
            }}
          />
        }
      >
        <CodeIcon />
      </TooltipTrigger>
      <TooltipContent>Show the call</TooltipContent>
    </Tooltip>
  );
}

/** The arguments of a call as JSON, with a copy button: the code every dialog and inspector shows a call's arguments in. */
export function ArgumentsCode({ args }: { args: Record<string, unknown> }): ReactElement {
  const json = JSON.stringify(args, null, 2);
  return (
    <CodeBlock size="sm">
      <CodeBlockActions>
        <CodeBlockCopyButton value={json} aria-label="Copy the arguments" />
      </CodeBlockActions>
      <CodeBlockContent wrap>{json}</CodeBlockContent>
    </CodeBlock>
  );
}

/** Where a question and its call came from, said the same way wherever one is shown. */
export function exampleOrigin(example: WorkedExample): string {
  return example.source === AGENT_SOURCE
    ? 'Stored by your agent after this call answered you. Only you are shown it.'
    : `Written in ${example.path}, and given to every role the file names.`;
}

/**
 * One question and the call that answers it, whole: the dialog block
 * (dialog-1) with the call's arguments as code, a copy button on them, the
 * author's notes, and where it came from — a written example's file, to copy
 * and open in the repository. `actions` are the ways on from it (the calls of
 * its tool), and `link` the address that opens this very dialog, to copy.
 */
export function CallDialog({
  example,
  onClose,
  actions,
  link,
}: {
  example: WorkedExample | null;
  onClose: () => void;
  actions?: ReactNode;
  /** The address of the page with this example open, for "Copy link". */
  link?: string;
}): ReactElement {
  const stored = example?.source === AGENT_SOURCE;
  return (
    <Dialog open={example !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-lg" data-testid="call-dialog">
        {example ? (
          <>
            <DialogHeader className="gap-2">
              <DialogTitle className="mb-0 pr-8 leading-snug heading-xs">{example.nl_query}</DialogTitle>
              <DialogDescription className="text-pretty">{exampleOrigin(example)}</DialogDescription>
            </DialogHeader>
            <div className="flex flex-wrap items-center gap-2">
              <ToolName name={example.tool} />
              <TagList tags={example.tags} />
            </div>
            <ArgumentsCode args={example.arguments} />
            {example.notes ? (
              <p className="rounded-lg border bg-muted/30 px-3.5 py-3 text-sm leading-relaxed text-pretty">
                {example.notes}
              </p>
            ) : null}
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-4 gap-y-2 text-sm">
              <dt className="text-muted-foreground">Source</dt>
              <dd className="min-w-0" data-testid="call-dialog-source">
                {stored ? 'Your agent' : example.source}
              </dd>
              <dt className="text-muted-foreground">{stored ? 'Id' : 'File'}</dt>
              <dd className="min-w-0">
                <IdValue value={example.path} label={stored ? 'id' : 'file path'} max={40} testId="call-dialog-path" />
              </dd>
            </dl>
            {actions || link ? (
              <div className="flex flex-wrap items-center gap-2 border-t pt-4" data-testid="call-dialog-actions">
                {actions}
                {link ? <CopyLinkButton link={link} /> : null}
              </div>
            ) : null}
          </>
        ) : null}
      </DialogContent>
    </Dialog>
  );
}

/**
 * "Copy link": the address that opens what is shown, made absolute so it
 * can be pasted into a chat. A page with no clipboard says the address in a
 * toast instead.
 */
export function CopyLinkButton({ link, label = 'Copy link' }: { link: string; label?: string }): ReactElement {
  return (
    <CopyButton
      value={new URL(link, window.location.origin).toString()}
      text={label}
      label="Copy a link to this"
      icon={Link2Icon}
      size="sm"
      testId="copy-link"
    />
  );
}

/** What the Calls screen can be narrowed to from its address: the engine's `list_calls` filters, and a window. */
export type CallsFilter = Partial<Record<'view' | 'tool' | 'subject' | 'role' | 'surface' | 'status' | 'range' | 'from' | 'to', string>>;

/**
 * The address of the Calls screen narrowed by `filter` — the one way every
 * screen links into it (`/agent/calls?tool=…`, `?subject=…&tool=…`), each
 * parameter named as the engine's argument and as the screen reads it back
 * (`useUrlFilters` in `agent-journal.tsx`). Parameters keep the order they are
 * given in; empty ones are left out.
 */
export function callsLink(filter: CallsFilter): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(filter)) if (value) search.set(key, value);
  const text = search.toString();
  return text ? `/agent/calls?${text}` : '/agent/calls';
}

/** The Knowledge screen asking the engine what an agent would be given for `question`. */
export function tryLink(question: string): string {
  return `/agent/knowledge?${new URLSearchParams({ try: question }).toString()}`;
}

/**
 * Read-only, said once, directly under a page's header, in the muted note the
 * workspace blocks (workspace-3) use for a state: what this screen cannot
 * change, and where it is changed instead.
 */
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

/* ------------------------------------------------- the screens' furniture */

const SKELETON_COLUMNS: Column<never>[] = ['first', 'second', 'third', 'fourth'].map((key, index) => ({
  key,
  header: <Skeleton className={cn('h-3', index === 0 ? 'w-20' : 'w-12')} />,
  cell: () => null,
  from: index === 3 ? 'lg' : undefined,
}));

/**
 * An agent screen that is still loading: the table block's (table-1) frame
 * with its header kept and skeleton rows under it — the skeleton a `DataTable`
 * draws, said once for a screen that does not yet know its columns.
 */
export function ScreenSkeleton({ rows = 5 }: { rows?: number }): ReactElement {
  return (
    <div role="status" aria-live="polite" className="flex flex-col" data-testid="screen-skeleton">
      <span className="sr-only">Loading…</span>
      <DataTable columns={SKELETON_COLUMNS} rows={undefined} rowKey={() => ''} skeletonRows={rows} />
    </div>
  );
}

/** One view of a screen, as its tab names it. */
export interface ScreenTab<T extends string> {
  value: T;
  label: string;
  /** Beside the label: how many there are, when the screen knows. */
  count?: ReactNode;
}

/**
 * Which view of a screen is open, kept in the URL (`?view=totals`) so a link
 * and a reload show the same one. The first view is the default and is left
 * out of the URL; `clear` names parameters that belong to one view (its open
 * item) and go when the view changes.
 */
export function useScreenView<T extends string>(
  values: readonly T[],
  { param = 'view', clear = [] }: { param?: string; clear?: string[] } = {},
): [T, (next: T) => void] {
  const [search, setSearch] = useSearchParams();
  const fallback = values[0]!;
  const asked = search.get(param);
  const value = asked !== null && (values as readonly string[]).includes(asked) ? (asked as T) : fallback;
  const clearKey = clear.join(',');
  const set = useCallback(
    (next: T) =>
      setSearch(
        (current) => {
          const updated = new URLSearchParams(current);
          if (next === fallback) updated.delete(param);
          else updated.set(param, next);
          for (const name of clearKey ? clearKey.split(',') : []) updated.delete(name);
          return updated;
        },
        { replace: true },
      ),
    [fallback, param, clearKey, setSearch],
  );
  return [value, set];
}

/**
 * A screen's views: section-header-3's line tabs under the page header, which
 * become a Select below `md`, each with its count when it has one.
 */
export function ScreenTabs<T extends string>({
  tabs,
  value,
  onChange,
  label,
  testId,
}: {
  tabs: ScreenTab<T>[];
  value: T;
  onChange: (next: T) => void;
  /** What the views are, for assistive technology: "Views". */
  label: string;
  testId?: string;
}): ReactElement {
  const count = (tab: ScreenTab<T>) =>
    tab.count === undefined || tab.count === null ? null : (
      <span className="text-xs text-muted-foreground tabular-nums">{tab.count}</span>
    );
  return (
    <>
      <div className="md:hidden">
        <Select
          value={value}
          onValueChange={(next) => next && onChange(String(next) as T)}
          items={tabs.map((tab) => ({ value: tab.value, label: tab.label }))}
        >
          <SelectTrigger className="w-full" aria-label={label} data-testid={testId ? `${testId}-select` : undefined}>
            <SelectValue />
          </SelectTrigger>
          <SelectContent>
            {tabs.map((tab) => (
              <SelectItem key={tab.value} value={tab.value}>
                {tab.label}
                {count(tab)}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
      </div>
      <div className="hidden md:block">
        <Tabs value={value} onValueChange={(next) => onChange(String(next) as T)}>
          <TabsList variant="line" className="w-full justify-start" aria-label={label} data-testid={testId}>
            {tabs.map((tab) => (
              <TabsTrigger key={tab.value} value={tab.value} className="flex-none">
                {tab.label}
                {count(tab)}
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
      </div>
    </>
  );
}

/**
 * Whose records a screen shows, said beside its title (section-header-3's
 * badge) in the same words on every screen: only the person's own, or
 * everyone's — the engine's answer, never the panel's choice.
 */
export function ScopeBadge({
  rows,
  tenanted = false,
  testId,
}: {
  rows: 'own' | 'shared';
  /** Everyone's within one tenant, where the deployment has tenants. */
  tenanted?: boolean;
  testId?: string;
}): ReactElement {
  return rows === 'own' ? (
    <Badge variant="outline" data-testid={testId}>
      <LockIcon />
      Only yours
    </Badge>
  ) : (
    <Badge variant="outline" data-testid={testId}>
      <UsersIcon />
      {tenanted ? 'Everyone’s in your tenant' : 'Everyone’s'}
    </Badge>
  );
}

/**
 * Whether this deployment has tenants, as the session the engine issued
 * says: in one that has them every session names its tenant, and the engine
 * refuses a reader whose session does not. `undefined` until the session is
 * read. For a screen whose tools do not say it themselves (Calls reads it
 * from `describe_journal`), so its `ScopeBadge` says what the deployment
 * does rather than what the panel assumes.
 */
export function useSessionTenanted(): boolean | undefined {
  const auth = useAuth();
  const [tenanted, setTenanted] = useState<boolean | undefined>(undefined);
  useEffect(() => {
    let live = true;
    void auth.session().then(
      (session) => live && setTenanted(session.tenant !== null && session.tenant !== undefined),
      () => live && setTenanted(false),
    );
    return () => {
      live = false;
    };
  }, [auth]);
  return tenanted;
}

/** One figure at a glance. */
export interface StatTile {
  key: string;
  label: string;
  /** `null` while it is being counted. */
  value: ReactNode | null;
  /** Under the figure: what it is a share of, what to do about it. */
  note?: ReactNode;
  icon?: LucideIcon;
  /** The note is a warning: drawn in the destructive colour. */
  alert?: boolean;
  /** The screen that says more: the tile is a link to it. */
  to?: string;
}

/**
 * A row of figures: workspace-2's stat tiles (`grid-cols-2 gap-3`, four
 * across from `lg` with `gap-4`). With `onSelect` each tile is a button that
 * filters the list under it, pressed while its filter is on — workspace-1's
 * "Show" on its attention banner, made the tile itself. A tile with `to` is a
 * link to the screen its figure comes from.
 */
export function StatTiles({
  tiles,
  selected,
  onSelect,
  label,
  testId,
  tileTestId,
}: {
  tiles: StatTile[];
  selected?: string | null;
  onSelect?: (key: string) => void;
  /** What the tiles count, for assistive technology. */
  label?: string;
  testId?: string;
  tileTestId?: string;
}): ReactElement {
  return (
    <div
      className="grid grid-cols-2 gap-3 lg:grid-cols-4 lg:gap-4"
      role={label ? 'group' : undefined}
      aria-label={label}
      data-testid={testId}
    >
      {tiles.map((tile) => {
        const Icon = tile.icon;
        const pressed = selected === tile.key;
        const card = (
          <Card
            className={cn(
              'h-full gap-1.5',
              (onSelect || tile.to) && 'transition-colors group-hover/tile:bg-muted/40',
              pressed && 'ring-2 ring-primary',
            )}
          >
            <CardHeader>
              <CardDescription className="flex items-center gap-1.5">
                {Icon ? <Icon className="size-4" aria-hidden="true" /> : null}
                {tile.label}
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-1.5">
              <span className="font-heading text-xl font-semibold tracking-tight tabular-nums sm:text-2xl">
                {tile.value === null ? <Skeleton className="h-7 w-16" /> : tile.value}
              </span>
              {tile.note !== undefined ? (
                <span
                  className={cn(
                    'text-xs text-pretty tabular-nums',
                    tile.alert ? 'text-destructive' : 'text-muted-foreground',
                  )}
                >
                  {tile.note}
                </span>
              ) : null}
            </CardContent>
          </Card>
        );
        if (tile.to) {
          return (
            <Link
              key={tile.key}
              to={tile.to}
              className="group/tile rounded-xl outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
              data-testid={tileTestId}
            >
              {card}
            </Link>
          );
        }
        return onSelect ? (
          <button
            key={tile.key}
            type="button"
            aria-pressed={pressed}
            onClick={() => onSelect(tile.key)}
            className="group/tile rounded-xl text-left outline-none focus-visible:ring-3 focus-visible:ring-ring/50"
            data-testid={tileTestId}
          >
            {card}
          </button>
        ) : (
          <div key={tile.key} data-testid={tileTestId}>
            {card}
          </div>
        );
      })}
    </div>
  );
}

/* ---------------------------------------------------- what waits for you */

/** How many waiting calls the nav and the tab count before they say "20+". */
export const PENDING_PEEK = 20;

// The counts on screen, told when a decision changes what waits.
const pendingListeners = new Set<() => void>();

/** A call was decided: every count of what waits asks again. */
export function announcePendingChange(): void {
  for (const listener of [...pendingListeners]) listener();
}

export interface PendingCount {
  count: number;
  more: boolean;
}

// The last count any asker was answered, per stand and role: what the banner
// on the other agent screens reads, so saying it asks the engine nothing more
// than the sidebar's badge already did.
const lastPending = new Map<string, PendingCount>();
const lastPendingListeners = new Set<() => void>();

function publishPending(key: string, value: PendingCount): void {
  const known = lastPending.get(key);
  if (known && known.count === value.count && known.more === value.more) return;
  lastPending.set(key, value);
  for (const listener of [...lastPendingListeners]) listener();
}

function subscribeLastPending(listener: () => void): () => void {
  lastPendingListeners.add(listener);
  return () => {
    lastPendingListeners.delete(listener);
  };
}

/**
 * How many calls wait for the person's decision: the first page of
 * `list_pending_calls`, at most {@link PENDING_PEEK}, with `more` when the
 * engine has a next page. `null` while unknown, or when `enabled` is false
 * (the role decides nothing, and nothing is asked).
 */
export function usePendingCount(enabled: boolean): PendingCount | null {
  const { stand } = useStand();
  const peek = useToolCall<{ calls: unknown[]; next: string | null }>(
    'list_pending_calls',
    enabled ? { limit: PENDING_PEEK } : null,
  );
  const { refresh } = peek;
  useEffect(() => {
    if (!enabled) return;
    pendingListeners.add(refresh);
    return () => {
      pendingListeners.delete(refresh);
    };
  }, [enabled, refresh]);
  const count = peek.status === 'ready' ? peek.data.calls.length : null;
  const more = peek.status === 'ready' && Boolean(peek.data.next);
  const key = `${stand.id}:${stand.role}`;
  useEffect(() => {
    if (count !== null) publishPending(key, { count, more });
  }, [key, count, more]);
  return count === null ? null : { count, more };
}

/**
 * The count the last asker of {@link usePendingCount} was answered — the
 * sidebar's badge, which is on every screen of the shell — without asking
 * the engine again. `null` until somebody has been answered.
 */
export function useLastPendingCount(): PendingCount | null {
  const { stand } = useStand();
  const key = `${stand.id}:${stand.role}`;
  return useSyncExternalStore(
    subscribeLastPending,
    () => lastPending.get(key) ?? null,
    () => null,
  );
}

/**
 * "N calls wait for your approval": workspace-1's attention bar, in the muted
 * note's colours, with a way to the inbox. Drawn under the header of every
 * agent screen but Approvals (through `AgentGate` and `PageNotice`), for a
 * role that decides calls, while any waits. It reads the sidebar's count and
 * asks the engine nothing of its own.
 */
export function PendingBanner(): ReactElement | null {
  const pending = useLastPendingCount();
  const label = pendingLabel(pending);
  if (!label) return null;
  const one = pending?.count === 1 && !pending.more;
  return (
    <div
      role="status"
      className="flex flex-col gap-3 rounded-xl border bg-muted/50 p-3 pl-4 sm:flex-row sm:items-center"
      data-testid="pending-banner"
    >
      <ClipboardCheckIcon className="size-4 shrink-0 text-muted-foreground max-sm:hidden" aria-hidden="true" />
      <p className="min-w-0 flex-1 text-sm text-pretty">
        <span className="font-medium">
          {label} {one ? 'call waits' : 'calls wait'} for your approval.
        </span>{' '}
        <span className="text-muted-foreground">Each is made once you approve it, as the person who asked.</span>
      </p>
      <ButtonLink to="/agent/approvals" variant="outline" size="sm" className="self-start sm:self-auto">
        Review
      </ButtonLink>
    </div>
  );
}

/** A pending count as a badge says it: "3", "20+"; `null` for none or unknown. */
export function pendingLabel(pending: PendingCount | null): string | null {
  if (!pending || pending.count === 0) return null;
  return pending.more ? `${pending.count}+` : String(pending.count);
}
