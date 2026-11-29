import { useState, type ReactElement } from "react";
import {
  BookOpenIcon,
  BotIcon,
  CodeIcon,
  LightbulbIcon,
  MessageSquareIcon,
  SearchIcon,
  XIcon,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Empty,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@/components/ui/empty";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
} from "@/components/ui/input-group";
import { Separator } from "@/components/ui/separator";
import { Skeleton } from "@/components/ui/skeleton";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import {
  Tooltip,
  TooltipContent,
  TooltipTrigger,
} from "@/components/ui/tooltip";
import {
  AGENT_SOURCE,
  AgentEmpty,
  AgentGate,
  AgentPage,
  ArgumentChips,
  CallDialog,
  ReadOnlyNote,
  ToolName,
  tagsOf,
  useToolCall,
  type ToolCall,
  type WorkedExample,
} from "./agent";
import { PageHeader } from "./page";
import { ErrorState, RetryButton } from "./states";

/**
 * What the signed-in person's own agent stored, and nothing anybody else's
 * did: the memory settings page of the workspace blocks (workspace-3) — the
 * header, a muted note for the state the memory is in, tabs with counts beside
 * a search, the saved memories as a bordered list, and the settings column —
 * here what the engine holds a stored pair to, since none of it is a setting a
 * person can change.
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

const TITLE = "Memory";
const DESCRIPTION =
  "What your agent stored after a call answered your question — your words, and the call that answered them — and the facts you told it. Only you are shown these.";

/** One fact as `recall_facts` returns it. */
type RememberedFact = {
  about: string;
  topic: string;
  fact: string;
  since: string;
};

export function MemoryScreen(): ReactElement {
  return (
    <AgentGate
      screen="memory"
      title={TITLE}
      description={DESCRIPTION}
      testId="agent-memory"
    >
      {(tools) => <Memory facts={tools.has("recall_facts")} />}
    </AgentGate>
  );
}

function Memory({ facts: offered }: { facts: boolean }): ReactElement {
  const stored = useToolCall<{ queries: WorkedExample[] }>(
    "list_stored_queries",
    { source: AGENT_SOURCE },
  );
  const recalled = useToolCall<{ facts: RememberedFact[] }>(
    "recall_facts",
    offered ? { limit: 100 } : null,
  );
  const facts = recalled.status === "ready" ? recalled.data.facts : [];
  const [tool, setTool] = useState("all");
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState<WorkedExample | null>(null);

  // The engine already narrows to `agent`; a row of another source is not
  // this screen's to show, whatever an engine answers.
  const pairs =
    stored.status === "ready"
      ? stored.data.queries.filter((pair) => pair.source === AGENT_SOURCE)
      : [];
  const tools = [...new Set(pairs.map((pair) => pair.tool))].sort();
  const needle = query.trim().toLowerCase();
  const visible = pairs.filter(
    (pair) =>
      (tool === "all" || pair.tool === tool) &&
      (!needle ||
        `${pair.nl_query} ${pair.tags}`.toLowerCase().includes(needle)),
  );

  return (
    <AgentPage testId="agent-memory">
      <PageHeader title={TITLE} description={DESCRIPTION} />

      <ReadOnlyNote title="Forgetting is done from the command line">
        This screen only reads. A stored pair is removed by whoever operates
        this deployment, with{" "}
        <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">
          donat memory forget
        </code>
        ; on its own it is gone 90 days after your agent last stored it.
      </ReadOnlyNote>

      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_300px] lg:gap-8">
        <div className="flex min-w-0 flex-col gap-4">
          {stored.status === "failed" ? (
            <ErrorState
              title="Your memory could not be loaded"
              description={stored.message}
              action={<RetryButton onRetry={stored.reload} />}
            />
          ) : stored.status !== "ready" ? (
            <div
              className="flex flex-col gap-2 rounded-xl border p-4"
              aria-busy="true"
            >
              {Array.from({ length: 3 }, (_, index) => (
                <Skeleton key={index} className="h-12 w-full" />
              ))}
            </div>
          ) : pairs.length === 0 && facts.length > 0 ? (
            <Empty
              className="rounded-xl border py-8"
              data-testid="memory-no-pairs"
            >
              <EmptyHeader>
                <EmptyTitle>No question stored yet</EmptyTitle>
                <EmptyDescription>
                  Once a call has answered a question of yours, your agent may
                  store the two together.
                </EmptyDescription>
              </EmptyHeader>
            </Empty>
          ) : pairs.length === 0 ? (
            <AgentEmpty
              testId="memory-empty"
              title="Your agent has stored nothing yet"
              description="Once a call has answered a question of yours, your agent may store the two together, so it can answer the same question the same way next time."
              items={[
                {
                  icon: MessageSquareIcon,
                  title: "Ask your agent a question",
                  description:
                    "Through any MCP client connected to this deployment as you.",
                },
                {
                  icon: BookOpenIcon,
                  title: "See what it is given first",
                  description:
                    "The rules and worked examples every agent of your role reads.",
                  to: "/agent/knowledge",
                },
              ]}
            />
          ) : (
            <>
              <div className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
                <Tabs
                  value={tool}
                  onValueChange={(value) => setTool(String(value))}
                >
                  <TabsList
                    aria-label="Filter by tool"
                    className="scrollbar-none max-w-full scroll-fade-x justify-start overflow-x-auto max-sm:w-full"
                  >
                    <TabsTrigger
                      value="all"
                      className="h-full flex-none gap-1.5"
                    >
                      All
                      <span className="text-xs text-muted-foreground tabular-nums">
                        {pairs.length}
                      </span>
                    </TabsTrigger>
                    {tools.map((name) => (
                      <TabsTrigger
                        key={name}
                        value={name}
                        className="h-full flex-none gap-1.5 font-mono"
                      >
                        {name}
                        <span className="font-sans text-xs text-muted-foreground tabular-nums">
                          {pairs.filter((pair) => pair.tool === name).length}
                        </span>
                      </TabsTrigger>
                    ))}
                  </TabsList>
                </Tabs>
                <InputGroup className="sm:max-w-56">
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
                      <InputGroupButton
                        size="icon-xs"
                        aria-label="Clear search"
                        onClick={() => setQuery("")}
                      >
                        <XIcon />
                      </InputGroupButton>
                    </InputGroupAddon>
                  ) : null}
                </InputGroup>
              </div>

              {visible.length === 0 ? (
                <Empty className="rounded-xl border py-12">
                  <EmptyHeader>
                    <EmptyTitle>Nothing stored matches</EmptyTitle>
                    <EmptyDescription>
                      Try another word or clear the search.
                    </EmptyDescription>
                  </EmptyHeader>
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      setQuery("");
                      setTool("all");
                    }}
                  >
                    Clear search
                  </Button>
                </Empty>
              ) : (
                <ul
                  className="divide-y rounded-xl border"
                  data-testid="memory-list"
                >
                  {visible.map((pair) => (
                    <li key={pair.path} className="flex flex-col gap-2 p-4">
                      <div className="flex items-start gap-3">
                        <p className="min-w-0 flex-1 pt-1 text-sm text-pretty">
                          {pair.nl_query}
                        </p>
                        <div className="-mt-0.5 -mr-1.5 flex shrink-0">
                          <Tooltip>
                            <TooltipTrigger
                              render={
                                <Button
                                  variant="ghost"
                                  size="icon-sm"
                                  aria-label={`Show the call for: ${pair.nl_query}`}
                                  onClick={() => setOpen(pair)}
                                />
                              }
                            >
                              <CodeIcon />
                            </TooltipTrigger>
                            <TooltipContent>Show the call</TooltipContent>
                          </Tooltip>
                        </div>
                      </div>
                      <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-xs text-muted-foreground">
                        <ToolName name={pair.tool} />
                        {tagsOf(pair.tags).map((tag) => (
                          <Badge
                            key={tag}
                            variant="secondary"
                            className="font-normal"
                          >
                            {tag}
                          </Badge>
                        ))}
                      </div>
                      <ArgumentChips args={pair.arguments} />
                    </li>
                  ))}
                </ul>
              )}
            </>
          )}

          {offered ? <FactList state={recalled} facts={facts} /> : null}
        </div>

        <aside className="flex flex-col gap-4">
          <section
            aria-labelledby="memory-rules"
            className="flex flex-col gap-4 rounded-xl border p-4"
          >
            <h2 id="memory-rules" className="mb-0 text-sm font-medium">
              How your memory is kept
            </h2>
            <Fact
              label="Yours alone"
              hint="No other person, role or tenant is shown what your agent stored."
            />
            <Fact
              label="Proven on every read"
              hint="A pair whose tool or arguments your role could no longer use is left out until it could again."
            />
            <Fact
              label="Only calls that read"
              hint="A call that inserts, updates or deletes is never stored."
            />
            <Separator />
            <div className="flex items-baseline justify-between gap-2 text-sm">
              <span className="flex items-center gap-1.5 font-medium">
                <BotIcon
                  className="size-4 text-muted-foreground"
                  aria-hidden="true"
                />
                Stored
              </span>
              <span
                className="text-muted-foreground tabular-nums"
                data-testid="memory-count"
              >
                {stored.status === "ready" ? pairs.length : "–"}
              </span>
            </div>
            {offered ? (
              <div className="flex items-baseline justify-between gap-2 text-sm">
                <span className="flex items-center gap-1.5 font-medium">
                  <LightbulbIcon
                    className="size-4 text-muted-foreground"
                    aria-hidden="true"
                  />
                  Facts
                </span>
                <span
                  className="text-muted-foreground tabular-nums"
                  data-testid="memory-fact-count"
                >
                  {recalled.status === "ready" ? facts.length : "–"}
                </span>
              </div>
            ) : null}
            <p className="text-xs text-pretty text-muted-foreground">
              Each is forgotten 90 days after it was last stored. Storing the
              same question again replaces its call; a newer fact on the same
              topic replaces the older one.
            </p>
          </section>
        </aside>
      </div>

      <CallDialog example={open} onClose={() => setOpen(null)} />
    </AgentPage>
  );
}

function Fact({ label, hint }: { label: string; hint: string }): ReactElement {
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="text-sm font-medium">{label}</span>
      <span className="text-xs text-pretty text-muted-foreground">{hint}</span>
    </div>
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
    <section aria-labelledby="memory-facts" className="flex flex-col gap-3">
      <div className="flex items-baseline justify-between gap-2">
        <h2 id="memory-facts" className="mb-0 text-sm font-medium">
          Facts your agent remembers
        </h2>
        <span className="text-xs text-muted-foreground max-sm:hidden">
          What is true now, newest first
        </span>
      </div>
      {state.status === "failed" ? (
        <ErrorState
          title="The facts could not be loaded"
          description={state.message}
          action={<RetryButton onRetry={state.reload} />}
        />
      ) : state.status !== "ready" ? (
        <div
          className="flex flex-col gap-2 rounded-xl border p-4"
          aria-busy="true"
        >
          <Skeleton className="h-10 w-full" />
        </div>
      ) : facts.length === 0 ? (
        <Empty
          className="rounded-xl border py-8"
          data-testid="memory-facts-empty"
        >
          <EmptyHeader>
            <EmptyTitle>No fact remembered yet</EmptyTitle>
            <EmptyDescription>
              Tell your agent something to keep — “customer 42 pays by bank
              transfer” — and it will remember it for you.
            </EmptyDescription>
          </EmptyHeader>
        </Empty>
      ) : (
        <ul className="divide-y rounded-xl border" data-testid="memory-facts">
          {facts.map((fact) => (
            <li
              key={`${fact.about}\u0000${fact.topic}`}
              className="flex flex-col gap-1.5 p-4"
            >
              <p className="text-sm text-pretty">{fact.fact}</p>
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-xs text-muted-foreground">
                <span className="font-medium text-foreground">
                  {fact.about}
                </span>
                <Badge variant="secondary" className="font-normal">
                  {fact.topic}
                </Badge>
                <time dateTime={fact.since}>
                  since {fact.since.slice(0, 10)}
                </time>
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
