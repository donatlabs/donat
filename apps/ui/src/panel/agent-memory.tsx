import { useState, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import {
  BookOpenIcon,
  BotIcon,
  BrainIcon,
  LightbulbIcon,
  MessageSquareIcon,
  ScrollTextIcon,
  SearchIcon,
  Settings2Icon,
  SparklesIcon,
  XIcon,
} from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select';
import { Separator } from '@/components/ui/separator';
import { Sheet, SheetContent, SheetHeader, SheetTitle, SheetTrigger } from '@/components/ui/sheet';
import { Skeleton } from '@/components/ui/skeleton';
import {
  AGENT_SCREENS,
  AGENT_SOURCE,
  AgentGate,
  ArgumentChips,
  ArgumentsCode,
  ReadOnlyNote,
  ScreenTabs,
  ShowCallButton,
  TagList,
  ToolName,
  callsLink,
  offers,
  tryLink,
  useScreenView,
  useToolCall,
  type ToolCall,
  type WorkedExample,
} from './agent';
import { formatCount, formatNumber } from './format';
import { IdValue } from './ids';
import { FactList, Inspector, InspectorLayout, useInspectorItem } from './inspector';
import { ButtonLink } from './link';
import { Page, PageHeader } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { When } from './when';

/**
 * What the signed-in person's own agent stored, and nothing anybody else's
 * did: the memory settings page of the workspace blocks (workspace-3) — the
 * header, a muted note for the state the memory is in, tabs with counts beside
 * a search, the saved memories as a bordered list, and the settings column —
 * here what the engine holds a stored pair to, since none of it is a setting a
 * person can change. Below `lg` the column is not stacked under the lists: as
 * in the block, it opens from a header button in a bottom Sheet.
 *
 * One list, two kinds, a tab each (`?view=facts`) with one search over both:
 * the questions the agent stored with the call that answered them, narrowed
 * by tool with a select, and the facts it remembered for the person through
 * `remember_fact` (ADR api-surfaces/030), grouped by what they are about —
 * chips over the list choose one subject, which `recall_facts` is asked for
 * by itself. A stored question opens in agent-8's inspector beside the list
 * (`?memory=<id>`), with the ways on from it: whether Knowledge would recall
 * it for the same words, and the calls of its tool.
 *
 * Read-only by design. The engine's write paths into memory are the agent's
 * `store_query` and `remember_fact`, and removing either is the operator's
 * `donat memory forget` on the command line; there is no tool to forget one,
 * so this screen offers no control that would pretend to.
 */

const TITLE = 'Memory';
const DESCRIPTION =
  'What your agent stored after a call answered your question — your words, and the call that answered them — and the facts you told it. Only you are shown these.';

/** How many facts are asked for: the engine's ceiling. */
const FACTS_LIMIT = 100;
const ALL = '__all__';

/** One fact as `recall_facts` returns it. */
type RememberedFact = {
  about: string;
  topic: string;
  fact: string;
  since: string;
};

type View = 'questions' | 'facts';

export function MemoryScreen(): ReactElement {
  return (
    <AgentGate screen="memory" title={TITLE} description={DESCRIPTION} testId="agent-memory">
      {(tools) => <Memory tools={tools} />}
    </AgentGate>
  );
}

/** Facts in groups by what they are about, in the order the engine gave them. */
export function factsByAbout(facts: RememberedFact[]): { about: string; facts: RememberedFact[] }[] {
  const groups: { about: string; facts: RememberedFact[] }[] = [];
  for (const fact of facts) {
    const group = groups.find((entry) => entry.about === fact.about);
    if (group) group.facts.push(fact);
    else groups.push({ about: fact.about, facts: [fact] });
  }
  return groups;
}

function Memory({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const offered = tools.has('recall_facts');
  const knowledge = AGENT_SCREENS.find((screen) => screen.key === 'knowledge')!;
  const tries = offers(knowledge, tools) && (tools.has('recall_queries') || tools.has('get_context'));
  const readsCalls = tools.has('list_calls');
  const stored = useToolCall<{ queries: WorkedExample[] }>('list_stored_queries', { source: AGENT_SOURCE });
  const recalled = useToolCall<{ facts: RememberedFact[] }>('recall_facts', offered ? { limit: FACTS_LIMIT } : null);
  const [search, setSearch] = useSearchParams();
  const about = search.get('about');
  // One subject is asked of the engine by itself, so a subject past the
  // hundred facts loaded is still found whole.
  const aboutOne = useToolCall<{ facts: RememberedFact[] }>(
    'recall_facts',
    offered && about ? { about, limit: FACTS_LIMIT } : null,
  );
  const facts = recalled.status === 'ready' ? recalled.data.facts : [];
  const [tool, setTool] = useState(ALL);
  const [query, setQuery] = useState('');
  const open = useInspectorItem('memory');

  // The engine already narrows to `agent`; a row of another source is not
  // this screen's to show, whatever an engine answers.
  const pairs = stored.status === 'ready' ? stored.data.queries.filter((pair) => pair.source === AGENT_SOURCE) : [];
  const views: { value: View; label: string; count?: string }[] = [
    { value: 'questions', label: 'Questions', count: stored.status === 'ready' ? formatNumber(pairs.length) : undefined },
    ...(offered
      ? [{ value: 'facts' as const, label: 'Facts', count: recalled.status === 'ready' ? formatCount(facts.length, FACTS_LIMIT) : undefined }]
      : []),
  ];
  const [view, setView] = useScreenView(
    views.map((entry) => entry.value),
    { clear: ['memory', 'about'] },
  );
  const setAbout = (next: string | null) =>
    setSearch(
      (current) => {
        const updated = new URLSearchParams(current);
        if (next === null) updated.delete('about');
        else updated.set('about', next);
        return updated;
      },
      { replace: true },
    );

  const settings = (id: string) => (
    <HowItIsKept
      id={id}
      stored={stored.status === 'ready' ? pairs.length : null}
      facts={offered ? (recalled.status === 'ready' ? facts.length : null) : undefined}
    />
  );
  const selected = open.item ? (pairs.find((pair) => pair.path === open.item) ?? null) : null;
  const inspecting = view === 'questions' && Boolean(open.item);

  const toolbar = (
    <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
      {view === 'questions' ? (
        <ToolSelect tools={[...new Set(pairs.map((pair) => pair.tool))].sort()} pairs={pairs} value={tool} onChange={setTool} />
      ) : (
        <span />
      )}
      <InputGroup className="sm:w-64">
        <InputGroupAddon>
          <SearchIcon />
        </InputGroupAddon>
        <InputGroupInput
          type="search"
          className="[&::-webkit-search-cancel-button]:appearance-none"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
          placeholder="Search memory"
          aria-label="Search memory"
        />
        {query ? (
          <InputGroupAddon align="inline-end">
            <InputGroupButton size="icon-xs" aria-label="Clear search" onClick={() => setQuery('')}>
              <XIcon />
            </InputGroupButton>
          </InputGroupAddon>
        ) : null}
      </InputGroup>
    </div>
  );

  const list =
    view === 'questions' ? (
      <Questions
        state={stored}
        pairs={pairs}
        factsKnown={facts.length > 0}
        tool={tool}
        query={query}
        open={open.item}
        onOpen={open.open}
        onClear={() => {
          setQuery('');
          setTool(ALL);
        }}
      />
    ) : (
      <Facts
        state={about ? aboutOne : recalled}
        all={facts}
        about={about}
        onAbout={setAbout}
        query={query}
        onClear={() => {
          setQuery('');
          setAbout(null);
        }}
      />
    );

  return (
    <Page testId="agent-memory">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        actions={
          <Sheet>
            <SheetTrigger
              render={<Button variant="outline" className={inspecting ? undefined : 'lg:hidden'} data-testid="memory-settings-open" />}
            >
              <Settings2Icon data-icon="inline-start" />
              How it is kept
            </SheetTrigger>
            <SheetContent side="bottom" className="max-h-[85%] overflow-y-auto" data-testid="memory-settings-sheet">
              <SheetHeader>
                <SheetTitle>How your memory is kept</SheetTitle>
              </SheetHeader>
              <div className="flex flex-col gap-4 px-4 pb-6">{settings('memory-sheet')}</div>
            </SheetContent>
          </Sheet>
        }
      />

      <ReadOnlyNote title="Forgetting is done from the command line">
        This screen only reads. A stored pair is removed by whoever operates this deployment, with{' '}
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">donat memory forget</code>; on its
        own it is gone once the time this deployment keeps memory for has passed since your agent last stored it.
      </ReadOnlyNote>

      {views.length > 1 ? <ScreenTabs label="Memory" tabs={views} value={view} onChange={setView} testId="memory-views" /> : null}

      {inspecting ? (
        <InspectorLayout
          inspector={
            <MemoryInspector
              pair={selected}
              loading={stored.status !== 'ready'}
              onClose={open.close}
              tries={tries}
              readsCalls={readsCalls}
            />
          }
        >
          {toolbar}
          {list}
        </InspectorLayout>
      ) : (
        <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_300px] lg:gap-8">
          <div className="flex min-w-0 flex-col gap-4">
            {toolbar}
            {list}
          </div>
          <aside className="flex flex-col gap-4 max-lg:hidden" data-testid="memory-settings">
            <section aria-labelledby="memory-rules" className="flex flex-col gap-4 rounded-xl border p-4">
              <h2 id="memory-rules" className="mb-0 text-sm font-medium">
                How your memory is kept
              </h2>
              {settings('memory-aside')}
            </section>
          </aside>
        </div>
      )}
    </Page>
  );
}

/** "Tool: All": the stored questions narrowed to one tool's, each tool with how many. */
function ToolSelect({
  tools,
  pairs,
  value,
  onChange,
}: {
  tools: string[];
  pairs: WorkedExample[];
  value: string;
  onChange: (next: string) => void;
}): ReactElement {
  // A tool no stored pair has any more (after a refresh) shows them all.
  const shown = value === ALL || tools.includes(value) ? value : ALL;
  const items = [
    { value: ALL, label: `All tools` },
    ...tools.map((name) => ({ value: name, label: name })),
  ];
  return (
    <Select value={shown} onValueChange={(next) => next && onChange(String(next))} items={items}>
      <SelectTrigger aria-label="Tool" className="w-full sm:w-64" data-testid="memory-tool">
        <span className="text-muted-foreground">Tool</span>
        <SelectValue className="flex-1 font-mono" />
      </SelectTrigger>
      <SelectContent>
        <SelectItem value={ALL}>
          All tools
          <span className="text-xs text-muted-foreground tabular-nums">{pairs.length}</span>
        </SelectItem>
        {tools.map((name) => (
          <SelectItem key={name} value={name} className="font-mono">
            {name}
            <span className="font-sans text-xs text-muted-foreground tabular-nums">
              {pairs.filter((pair) => pair.tool === name).length}
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  );
}

function Questions({
  state,
  pairs,
  factsKnown,
  tool,
  query,
  open,
  onOpen,
  onClear,
}: {
  state: ToolCall<{ queries: WorkedExample[] }>;
  pairs: WorkedExample[];
  /** The agent remembered facts: an empty list of questions is not an empty memory. */
  factsKnown: boolean;
  tool: string;
  query: string;
  open: string | null;
  onOpen: (path: string) => void;
  onClear: () => void;
}): ReactElement {
  if (state.status === 'failed') {
    return (
      <ErrorState title="Your memory could not be loaded" description={state.message} action={<RetryButton onRetry={state.reload} />} />
    );
  }
  if (state.status !== 'ready') return <ListSkeleton rows={3} />;
  if (pairs.length === 0 && factsKnown) {
    return (
      <EmptyState
        testId="memory-no-pairs"
        title="No question stored yet"
        description="Once a call has answered a question of yours, your agent may store the two together."
      />
    );
  }
  if (pairs.length === 0) {
    return (
      <EmptyState
        testId="memory-empty"
        title="Your agent has stored nothing yet"
        description="Once a call has answered a question of yours, your agent may store the two together, so it can answer the same question the same way next time."
        items={[
          {
            icon: MessageSquareIcon,
            title: 'Ask your agent a question',
            description: 'Through any MCP client connected to this deployment as you.',
          },
          {
            icon: BookOpenIcon,
            title: 'See what it is given first',
            description: 'The rules and worked examples every agent of your role reads.',
            to: '/agent/knowledge',
          },
        ]}
      />
    );
  }
  const tools = new Set(pairs.map((pair) => pair.tool));
  const shown = tool === ALL || tools.has(tool) ? tool : ALL;
  const needle = query.trim().toLowerCase();
  const visible = pairs.filter(
    (pair) => (shown === ALL || pair.tool === shown) && (!needle || `${pair.nl_query} ${pair.tags}`.toLowerCase().includes(needle)),
  );
  if (visible.length === 0) {
    return (
      <EmptyState
        testId="memory-no-match"
        filtered
        title="Nothing stored matches"
        description="Try another word, or clear the search and the tool."
        onClear={onClear}
      />
    );
  }
  return (
    <ul className="divide-y rounded-xl border" data-testid="memory-list">
      {visible.map((pair) => (
        <li
          key={pair.path}
          className="flex flex-col gap-2 p-4 data-[state=selected]:bg-muted/50"
          data-state={open === pair.path ? 'selected' : undefined}
        >
          <div className="flex items-start gap-3">
            <button
              type="button"
              className="min-w-0 flex-1 rounded-sm pt-1 text-left text-sm text-pretty outline-none hover:underline focus-visible:ring-2 focus-visible:ring-ring"
              onClick={() => onOpen(pair.path)}
              aria-current={open === pair.path ? 'true' : undefined}
            >
              {pair.nl_query}
            </button>
            <div className="-mt-0.5 -mr-1.5 flex shrink-0">
              <ShowCallButton question={pair.nl_query} onOpen={() => onOpen(pair.path)} />
            </div>
          </div>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-xs text-muted-foreground">
            <ToolName name={pair.tool} />
            <TagList tags={pair.tags} />
          </div>
          <ArgumentChips args={pair.arguments} />
        </li>
      ))}
    </ul>
  );
}

/**
 * One stored question, whole: agent-8's inspector — the words, the tool, its
 * arguments as code to copy, the tags and notes, its id — and the ways on
 * from it in the footer.
 */
function MemoryInspector({
  pair,
  loading,
  onClose,
  tries,
  readsCalls,
}: {
  pair: WorkedExample | null;
  loading: boolean;
  onClose: () => void;
  tries: boolean;
  readsCalls: boolean;
}): ReactElement {
  if (!pair) {
    return (
      <Inspector open onClose={onClose} title="Stored question" icon={BrainIcon} testId="memory-inspector">
        {loading ? (
          <Skeleton className="h-24 w-full" />
        ) : (
          <p className="text-sm text-pretty text-muted-foreground">
            Your agent no longer keeps this question: it was forgotten, or stored again with other words.
          </p>
        )}
      </Inspector>
    );
  }
  const ways =
    tries || readsCalls ? (
      <div className="flex flex-wrap gap-2">
        {tries ? (
          <ButtonLink to={tryLink(pair.nl_query)} variant="outline" size="sm" data-testid="memory-try">
            <SparklesIcon data-icon="inline-start" />
            Try it in Knowledge
          </ButtonLink>
        ) : null}
        {readsCalls ? (
          <ButtonLink to={callsLink({ tool: pair.tool })} variant="outline" size="sm" data-testid="memory-calls">
            <ScrollTextIcon data-icon="inline-start" />
            Calls of this tool
          </ButtonLink>
        ) : null}
      </div>
    ) : undefined;
  return (
    <Inspector
      open
      onClose={onClose}
      title="Stored question"
      description="Stored by your agent after this call answered you"
      icon={BrainIcon}
      footer={ways}
      testId="memory-inspector"
    >
      <p className="text-base font-medium text-pretty" data-testid="memory-question">
        {pair.nl_query}
      </p>
      <span>
        <ToolName name={pair.tool} />
      </span>
      <ArgumentsCode args={pair.arguments} />
      <FactList
        facts={[
          ...(pair.tags ? [{ label: 'Tags', value: <TagList tags={pair.tags} /> }] : []),
          ...(pair.notes ? [{ label: 'Notes', value: <span className="text-pretty">{pair.notes}</span> }] : []),
          { label: 'Id', value: <IdValue value={pair.path} label="memory id" max={32} /> },
        ]}
      />
    </Inspector>
  );
}

/**
 * The facts, grouped by what they are about: workspace-3's saved-memories
 * list, one bordered list a subject, its rows the topic, the fact and since
 * when it holds. Over them, a chip a subject with how many facts it has.
 */
function Facts({
  state,
  all,
  about,
  onAbout,
  query,
  onClear,
}: {
  state: ToolCall<{ facts: RememberedFact[] }>;
  /** Every fact loaded, for the chips. */
  all: RememberedFact[];
  about: string | null;
  onAbout: (about: string | null) => void;
  query: string;
  onClear: () => void;
}): ReactElement {
  const chips = factsByAbout(all);
  const needle = query.trim().toLowerCase();
  const facts = state.status === 'ready' ? state.data.facts : [];
  const visible = facts.filter((fact) => !needle || `${fact.about} ${fact.topic} ${fact.fact}`.toLowerCase().includes(needle));
  const groups = factsByAbout(visible);

  return (
    <div className="flex flex-col gap-4">
      {chips.length > 1 || about ? (
        <div role="group" aria-label="About" className="flex flex-wrap gap-1.5" data-testid="memory-about">
          <Button size="xs" variant={about === null ? 'secondary' : 'outline'} aria-pressed={about === null} onClick={() => onAbout(null)}>
            Everything
            <span className="text-muted-foreground tabular-nums">{all.length}</span>
          </Button>
          {chips.map((chip) => (
            <Button
              key={chip.about}
              size="xs"
              variant={about === chip.about ? 'secondary' : 'outline'}
              aria-pressed={about === chip.about}
              onClick={() => onAbout(about === chip.about ? null : chip.about)}
            >
              {chip.about}
              <span className="text-muted-foreground tabular-nums">{chip.facts.length}</span>
            </Button>
          ))}
        </div>
      ) : null}
      {state.status === 'failed' ? (
        <ErrorState title="The facts could not be loaded" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <ListSkeleton rows={2} />
      ) : facts.length === 0 && !about ? (
        <EmptyState
          testId="memory-facts-empty"
          title="No fact remembered yet"
          description="Tell your agent something to keep — “customer 42 pays by bank transfer” — and it will remember it for you."
        />
      ) : visible.length === 0 ? (
        <EmptyState
          testId="memory-facts-no-match"
          filtered
          title="No fact matches"
          description="Try another word, or show every subject."
          onClear={onClear}
        />
      ) : (
        <div className="flex flex-col gap-6" data-testid="memory-facts">
          {groups.map((group) => (
            <section key={group.about} aria-label={group.about} className="flex flex-col gap-2" data-testid="memory-fact-group">
              <h3 className="mb-0 flex items-baseline gap-2 text-sm font-medium">
                {group.about}
                <span className="text-xs font-normal text-muted-foreground tabular-nums">{group.facts.length}</span>
              </h3>
              <ul className="divide-y rounded-xl border">
                {group.facts.map((fact) => (
                  <li key={`${fact.about}\u0000${fact.topic}`} className="flex flex-col gap-1.5 p-4 sm:flex-row sm:items-baseline sm:gap-4">
                    <Badge variant="outline" className="shrink-0 font-normal sm:w-32 sm:justify-start">
                      <span className="truncate">{fact.topic}</span>
                    </Badge>
                    <p className="min-w-0 flex-1 text-sm text-pretty">{fact.fact}</p>
                    <span className="shrink-0 text-xs text-muted-foreground">
                      since <When value={fact.since} style="date" />
                    </span>
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * What the engine holds a stored pair to: workspace-3's settings column,
 * read-only. Drawn beside the lists from `lg` up, and in the header's Sheet
 * below it; the counts carry their test ids only in the column.
 */
function HowItIsKept({
  id,
  stored,
  facts,
}: {
  id: string;
  stored: number | null;
  /** `undefined` when the role is not given facts. */
  facts: number | null | undefined;
}): ReactElement {
  const aside = id === 'memory-aside';
  return (
    <>
      <Rule label="Yours alone" hint="No other person, role or tenant is shown what your agent stored." />
      <Rule
        label="Proven on every read"
        hint="A pair whose tool or arguments your role could no longer use is left out until it could again."
      />
      <Rule label="Only calls that read" hint="A call that inserts, updates or deletes is never stored." />
      <Separator />
      <div className="flex items-baseline justify-between gap-2 text-sm">
        <span className="flex items-center gap-1.5 font-medium">
          <BotIcon className="size-4 text-muted-foreground" aria-hidden="true" />
          Stored
        </span>
        <span className="text-muted-foreground tabular-nums" data-testid={aside ? 'memory-count' : undefined}>
          {stored === null ? '–' : formatNumber(stored)}
        </span>
      </div>
      {facts !== undefined ? (
        <div className="flex items-baseline justify-between gap-2 text-sm">
          <span className="flex items-center gap-1.5 font-medium">
            <LightbulbIcon className="size-4 text-muted-foreground" aria-hidden="true" />
            Facts
          </span>
          <span className="text-muted-foreground tabular-nums" data-testid={aside ? 'memory-fact-count' : undefined}>
            {facts === null ? '–' : formatCount(facts, FACTS_LIMIT)}
          </span>
        </div>
      ) : null}
      <p className="text-xs text-pretty text-muted-foreground">
        Each is forgotten once the time this deployment keeps memory for has passed since it was last stored. Storing the same question again replaces its call; a newer
        fact on the same topic replaces the older one.
      </p>
    </>
  );
}

function Rule({ label, hint }: { label: string; hint: string }): ReactElement {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="text-sm font-medium">{label}</span>
      <span className="text-xs text-pretty text-muted-foreground">{hint}</span>
    </div>
  );
}

/** workspace-3's saved-memories list while it loads: rows of the list's own shape. */
function ListSkeleton({ rows }: { rows: number }): ReactElement {
  return (
    <ul className="divide-y rounded-xl border" aria-busy="true">
      {Array.from({ length: rows }, (_, index) => (
        <li key={index} className="flex flex-col gap-2 p-4">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-3 w-1/3" />
        </li>
      ))}
    </ul>
  );
}
