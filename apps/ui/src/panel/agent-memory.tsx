import { useState, type ReactElement } from 'react';
import { BookOpenIcon, BotIcon, LightbulbIcon, MessageSquareIcon, SearchIcon, Settings2Icon, XIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Separator } from '@/components/ui/separator';
import { Sheet, SheetContent, SheetHeader, SheetTitle, SheetTrigger } from '@/components/ui/sheet';
import { Skeleton } from '@/components/ui/skeleton';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  AGENT_SOURCE,
  AgentGate,
  ArgumentChips,
  CallDialog,
  ReadOnlyNote,
  ShowCallButton,
  TagList,
  ToolName,
  useToolCall,
  type ToolCall,
  type WorkedExample,
} from './agent';
import { formatNumber } from './format';
import { Page, PageHeader, Section } from './page';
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
 * Below the pairs, the facts the agent remembered for the person through
 * `remember_fact` and reads back through `recall_facts` (ADR api-surfaces/030)
 * — the same block's saved memories list, one row per fact: what it is about,
 * its topic, the sentence and since when it is true.
 *
 * Read-only by design. The engine's write paths into memory are the agent's
 * `store_query` and `remember_fact`, and removing either is the operator's
 * `donat memory forget` on the command line; there is no tool to forget one,
 * so this screen offers no control that would pretend to.
 */

const TITLE = 'Memory';
const DESCRIPTION =
  'What your agent stored after a call answered your question — your words, and the call that answered them — and the facts you told it. Only you are shown these.';

/** One fact as `recall_facts` returns it. */
type RememberedFact = {
  about: string;
  topic: string;
  fact: string;
  since: string;
};

export function MemoryScreen(): ReactElement {
  return (
    <AgentGate screen="memory" title={TITLE} description={DESCRIPTION} testId="agent-memory">
      {(tools) => <Memory facts={tools.has('recall_facts')} />}
    </AgentGate>
  );
}

function Memory({ facts: offered }: { facts: boolean }): ReactElement {
  const stored = useToolCall<{ queries: WorkedExample[] }>('list_stored_queries', { source: AGENT_SOURCE });
  const recalled = useToolCall<{ facts: RememberedFact[] }>('recall_facts', offered ? { limit: 100 } : null);
  const facts = recalled.status === 'ready' ? recalled.data.facts : [];
  const [tool, setTool] = useState('all');
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState<WorkedExample | null>(null);

  // The engine already narrows to `agent`; a row of another source is not
  // this screen's to show, whatever an engine answers.
  const pairs = stored.status === 'ready' ? stored.data.queries.filter((pair) => pair.source === AGENT_SOURCE) : [];
  const tools = [...new Set(pairs.map((pair) => pair.tool))].sort();
  // A tool no stored pair has any more (after a refresh) shows them all, never
  // an empty list with no tab chosen — the way Approvals keeps its filter.
  const shown = tool === 'all' || tools.includes(tool) ? tool : 'all';
  const needle = query.trim().toLowerCase();
  const visible = pairs.filter(
    (pair) =>
      (shown === 'all' || pair.tool === shown) &&
      (!needle || `${pair.nl_query} ${pair.tags}`.toLowerCase().includes(needle)),
  );
  const settings = (id: string) => (
    <HowItIsKept id={id} stored={stored.status === 'ready' ? pairs.length : null} facts={offered ? (recalled.status === 'ready' ? facts.length : null) : undefined} />
  );

  return (
    <Page testId="agent-memory">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        actions={
          <Sheet>
            <SheetTrigger render={<Button variant="outline" className="lg:hidden" data-testid="memory-settings-open" />}>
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
        own it is gone 90 days after your agent last stored it.
      </ReadOnlyNote>

      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_300px] lg:gap-8">
        <div className="flex min-w-0 flex-col gap-8">
          <Section id="memory-pairs" title="Stored questions" description="Newest first: your words, and the call your agent will make for them.">
            {stored.status === 'failed' ? (
              <ErrorState
                title="Your memory could not be loaded"
                description={stored.message}
                action={<RetryButton onRetry={stored.reload} />}
              />
            ) : stored.status !== 'ready' ? (
              <ListSkeleton rows={3} />
            ) : pairs.length === 0 && facts.length > 0 ? (
              <EmptyState
                testId="memory-no-pairs"
                title="No question stored yet"
                description="Once a call has answered a question of yours, your agent may store the two together."
              />
            ) : pairs.length === 0 ? (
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
            ) : (
              <>
                <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                  <Tabs value={shown} onValueChange={(value) => setTool(String(value))}>
                    <TabsList
                      aria-label="Filter by tool"
                      className="scrollbar-none max-w-full scroll-fade-x justify-start overflow-x-auto max-sm:w-full"
                    >
                      <TabsTrigger value="all" className="h-full flex-none gap-1.5">
                        All
                        <span className="text-xs text-muted-foreground tabular-nums">{pairs.length}</span>
                      </TabsTrigger>
                      {tools.map((name) => (
                        <TabsTrigger key={name} value={name} className="h-full flex-none gap-1.5 font-mono">
                          {name}
                          <span className="font-sans text-xs text-muted-foreground tabular-nums">
                            {pairs.filter((pair) => pair.tool === name).length}
                          </span>
                        </TabsTrigger>
                      ))}
                    </TabsList>
                  </Tabs>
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

                {visible.length === 0 ? (
                  <EmptyState
                    testId="memory-no-match"
                    filtered
                    title="Nothing stored matches"
                    description="Try another word, or clear the search and the filter."
                    onClear={() => {
                      setQuery('');
                      setTool('all');
                    }}
                  />
                ) : (
                  <ul className="divide-y rounded-xl border" data-testid="memory-list">
                    {visible.map((pair) => (
                      <li key={pair.path} className="flex flex-col gap-2 p-4">
                        <div className="flex items-start gap-3">
                          <p className="min-w-0 flex-1 pt-1 text-sm text-pretty">{pair.nl_query}</p>
                          <div className="-mt-0.5 -mr-1.5 flex shrink-0">
                            <ShowCallButton question={pair.nl_query} onOpen={() => setOpen(pair)} />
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
                )}
              </>
            )}
          </Section>

          {offered ? <FactList state={recalled} facts={facts} /> : null}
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

      <CallDialog example={open} onClose={() => setOpen(null)} />
    </Page>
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
            {facts === null ? '–' : formatNumber(facts)}
          </span>
        </div>
      ) : null}
      <p className="text-xs text-pretty text-muted-foreground">
        Each is forgotten 90 days after it was last stored. Storing the same question again replaces its call; a newer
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

/** The facts list: the workspace-3 block's saved memories, one row a fact. */
function FactList({
  state,
  facts,
}: {
  state: ToolCall<{ facts: RememberedFact[] }>;
  facts: RememberedFact[];
}): ReactElement {
  return (
    <Section id="memory-facts-section" title="Facts your agent remembers" description="What is true now, newest first.">
      {state.status === 'failed' ? (
        <ErrorState
          title="The facts could not be loaded"
          description={state.message}
          action={<RetryButton onRetry={state.reload} />}
        />
      ) : state.status !== 'ready' ? (
        <ListSkeleton rows={1} />
      ) : facts.length === 0 ? (
        <EmptyState
          testId="memory-facts-empty"
          title="No fact remembered yet"
          description="Tell your agent something to keep — “customer 42 pays by bank transfer” — and it will remember it for you."
        />
      ) : (
        <ul className="divide-y rounded-xl border" data-testid="memory-facts">
          {facts.map((fact) => (
            <li key={`${fact.about}\u0000${fact.topic}`} className="flex flex-col gap-1.5 p-4">
              <p className="text-sm text-pretty">{fact.fact}</p>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-muted-foreground">
                <span className="font-medium text-foreground">{fact.about}</span>
                <Badge variant="outline" className="font-normal">
                  {fact.topic}
                </Badge>
                <span>
                  since <When value={fact.since} style="date" />
                </span>
              </div>
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}
