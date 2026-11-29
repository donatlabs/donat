import { useState, type ReactElement } from 'react';
import {
  BotIcon,
  BookOpenIcon,
  DatabaseIcon,
  EyeIcon,
  FileTextIcon,
  PenLineIcon,
  RefreshCcwIcon,
  SearchIcon,
  XIcon,
} from 'lucide-react';
import {
  Attachment,
  AttachmentContent,
  AttachmentDescription,
  AttachmentMedia,
  AttachmentTitle,
} from '@/components/ui/attachment';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { CodeBlock, CodeBlockContent } from '@/components/ui/code-block';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { Empty, EmptyDescription, EmptyHeader, EmptyTitle } from '@/components/ui/empty';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import {
  AGENT_SOURCE,
  AgentGate,
  AgentPage,
  CallDialog,
  tagsOf,
  useToolCall,
  type ToolCall,
  type WorkedExample,
} from './agent';
import { Markdown } from './markdown';
import { PageHeader } from './page';
import { ErrorState, RetryButton } from './states';

/**
 * What the deployment tells its agents, as the signed-in role is given it.
 *
 * Follows the knowledge-sources page of the workspace blocks (workspace-1):
 * the header, a strip of counts, a filter of tabs with counts beside a search,
 * and the sources table — here the worked examples, each a question and the
 * tool call that answers it, with where it came from (a file somebody wrote,
 * or the caller's own agent). Beside it, the project page's instructions card
 * (workspace-4): the business rules from `get_instructions`, and what the data
 * is from `describe_schema`.
 *
 * Between them, a skills card of the same pattern: the playbooks the role is
 * served (`list_skills`), each opening in the dialog block (dialog-1) with its
 * SKILL.md from `read_skill_file` and its other files one click away. Shown
 * only when the role is listed `list_skills`.
 *
 * Nothing here writes. A rule or an example is a file beside the deployment's
 * metadata and changes with a deploy; this screen reads what that deploy
 * serves, through the same three tools an agent calls.
 */

const TITLE = 'Knowledge';
const DESCRIPTION =
  'What this deployment tells an agent before it answers: its rules, its data, and worked examples. Your role is shown what its agent is given.';

type Filter = 'all' | 'written' | 'agent';

/**
 * One `## rules/<id>.md` section of the instructions: its id, its first line.
 *
 * Only the engine's own heading starts a rule. A rule's body is the
 * deployment's markdown and may carry `## ` headings of its own; those stay
 * inside the rule they belong to.
 */
export function rulesOf(instructions: string): { id: string; summary: string }[] {
  return instructions
    .split(/^## (?=rules\/\S+\.md\s*$)/m)
    .slice(1)
    .map((section) => {
      const [heading = '', ...rest] = section.split('\n');
      const id = heading.trim().replace(/^rules\//, '').replace(/\.md$/, '');
      const summary = rest.join('\n').trim().split(/\n\s*\n/)[0]?.replace(/\s+/g, ' ') ?? '';
      return { id, summary };
    });
}

/** The models and cubes the schema text describes, with how many lines each has. */
export function schemaItemsOf(schema: string): { kind: string; name: string; detail: string; members: number }[] {
  return schema
    .split(/^### /m)
    .slice(1)
    .map((section) => {
      const [heading = '', ...rest] = section.split('\n');
      const match = /^(\w[\w ]*):\s*(\S+)\s*(.*)$/.exec(heading.trim());
      const detail = (match?.[3] ?? '').replace(/^—\s*/, '').replace(/^\((.*)\)$/, '$1');
      return {
        kind: match?.[1] ?? 'Item',
        name: match?.[2] ?? heading.trim(),
        detail,
        members: rest.filter((line) => /^\s*- /.test(line)).length,
      };
    });
}

export function KnowledgeScreen(): ReactElement {
  return (
    <AgentGate screen="knowledge" title={TITLE} description={DESCRIPTION} testId="agent-knowledge">
      {(tools) => <Knowledge tools={tools} />}
    </AgentGate>
  );
}

function Knowledge({ tools }: { tools: ReadonlySet<string> }): ReactElement {
  const instructions = useToolCall<{ instructions: string }>(
    'get_instructions',
    tools.has('get_instructions') ? {} : null,
  );
  const schema = useToolCall<{ schema: string }>('describe_schema', tools.has('describe_schema') ? {} : null);
  const examples = useToolCall<{ queries: WorkedExample[] }>(
    'list_stored_queries',
    tools.has('list_stored_queries') ? {} : null,
  );
  const stores = tools.has('store_query');
  const skills = useToolCall<{ skills: SkillEntry[] }>('list_skills', tools.has('list_skills') ? {} : null);

  const rules = instructions.status === 'ready' ? rulesOf(instructions.data.instructions) : [];
  const items = schema.status === 'ready' ? schemaItemsOf(schema.data.schema) : [];
  const queries = examples.status === 'ready' ? examples.data.queries : [];
  const written = queries.filter((query) => query.source !== AGENT_SOURCE);
  const remembered = queries.filter((query) => query.source === AGENT_SOURCE);
  const reload = () => {
    instructions.reload();
    schema.reload();
    examples.reload();
    skills.reload();
  };

  const stats = [
    { label: 'Rules', value: instructions.status === 'ready' ? rules.length : null },
    { label: 'Examples', value: examples.status === 'ready' ? written.length : null },
    ...(stores ? [{ label: 'Stored by your agent', value: examples.status === 'ready' ? remembered.length : null }] : []),
    ...(tools.has('list_skills')
      ? [{ label: 'Skills', value: skills.status === 'ready' ? skills.data.skills.length : null }]
      : []),
    { label: 'Tables and cubes', value: schema.status === 'ready' ? items.length : null },
  ];

  return (
    <AgentPage testId="agent-knowledge">
      <PageHeader
        title={TITLE}
        description={DESCRIPTION}
        actions={
          <Button variant="outline" onClick={reload}>
            <RefreshCcwIcon data-icon="inline-start" />
            Reload
          </Button>
        }
      />

      <div className="rounded-xl border p-4">
        <dl className="grid grid-cols-2 gap-y-3 sm:flex sm:divide-x">
          {stats.map((stat) => (
            <div key={stat.label} className="flex flex-col gap-0.5 sm:px-6 sm:first:pl-0 sm:last:pr-0">
              <dt className="text-xs text-muted-foreground">{stat.label}</dt>
              <dd className="text-lg font-semibold tracking-tight tabular-nums" data-testid={`knowledge-stat-${stat.label}`}>
                {stat.value === null ? <Skeleton className="mt-1 h-5 w-8" /> : stat.value}
              </dd>
            </div>
          ))}
        </dl>
      </div>

      <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_340px] lg:gap-8">
        <Examples state={examples} queries={queries} stores={stores} written={written.length} remembered={remembered.length} />
        <aside className="flex min-w-0 flex-col gap-4">
          <InstructionsCard state={instructions} rules={rules} />
          {tools.has('list_skills') ? <SkillsCard state={skills} /> : null}
          <SchemaCard state={schema} items={items} />
        </aside>
      </div>
    </AgentPage>
  );
}

/* ---------------------------------------------------------------- examples */

function Examples({
  state,
  queries,
  stores,
  written,
  remembered,
}: {
  state: ToolCall<{ queries: WorkedExample[] }>;
  queries: WorkedExample[];
  stores: boolean;
  written: number;
  remembered: number;
}): ReactElement {
  const [filter, setFilter] = useState<Filter>('all');
  const [query, setQuery] = useState('');
  const [open, setOpen] = useState<WorkedExample | null>(null);

  const filters: { value: Filter; label: string; count: number }[] = [
    { value: 'all', label: 'All', count: queries.length },
    { value: 'written', label: 'Written', count: written },
    ...(stores ? [{ value: 'agent' as const, label: 'Your agent', count: remembered }] : []),
  ];
  const needle = query.trim().toLowerCase();
  const visible = queries.filter((example) => {
    if (filter === 'written' && example.source === AGENT_SOURCE) return false;
    if (filter === 'agent' && example.source !== AGENT_SOURCE) return false;
    return !needle || `${example.nl_query} ${example.tool} ${example.tags}`.toLowerCase().includes(needle);
  });

  return (
    <section aria-labelledby="knowledge-examples" className="flex min-w-0 flex-col gap-4">
      <div className="flex items-baseline gap-2">
        <h2 id="knowledge-examples" className="mb-0 heading-sm">
          Worked examples
        </h2>
        {state.status === 'ready' ? (
          <span className="text-sm text-muted-foreground tabular-nums">{queries.length}</span>
        ) : null}
      </div>

      <div className="flex flex-col gap-3 xl:flex-row xl:items-center xl:justify-between">
        <Tabs value={filter} onValueChange={(value) => setFilter(value as Filter)} className="min-w-0">
          <TabsList
            aria-label="Filter examples"
            className="scrollbar-none max-w-full scroll-fade-x justify-start overflow-x-auto"
          >
            {filters.map((entry) => (
              <TabsTrigger key={entry.value} value={entry.value} className="h-full flex-none gap-1.5">
                {entry.label}
                <span className="text-xs text-muted-foreground tabular-nums">{entry.count}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <InputGroup className="xl:max-w-64">
          <InputGroupAddon>
            <SearchIcon />
          </InputGroupAddon>
          <InputGroupInput
            type="search"
            className="[&::-webkit-search-cancel-button]:appearance-none"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="Search examples"
            aria-label="Search examples"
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

      {state.status === 'failed' ? (
        <ErrorState
          title="The examples could not be loaded"
          description={state.message}
          action={<RetryButton onRetry={state.reload} />}
        />
      ) : state.status === 'loading' ? (
        <div className="flex flex-col gap-2 rounded-xl border p-4" aria-busy="true">
          {Array.from({ length: 4 }, (_, index) => (
            <Skeleton key={index} className="h-9 w-full" />
          ))}
        </div>
      ) : state.status === 'idle' ? (
        <Empty className="rounded-xl border py-12">
          <EmptyHeader>
            <EmptyTitle>No examples are published to your role</EmptyTitle>
            <EmptyDescription>list_stored_queries is not one of the tools your role is given.</EmptyDescription>
          </EmptyHeader>
        </Empty>
      ) : visible.length === 0 ? (
        <Empty className="rounded-xl border py-12" data-testid="knowledge-examples-empty">
          <EmptyHeader>
            <EmptyTitle>{queries.length === 0 ? 'No worked examples yet' : 'No examples match'}</EmptyTitle>
            <EmptyDescription>
              {queries.length === 0
                ? 'An example is a file in knowledge/examples beside the metadata, naming the roles it is for.'
                : 'Try another word or clear the filter.'}
            </EmptyDescription>
          </EmptyHeader>
          {queries.length > 0 ? (
            <Button
              variant="outline"
              size="sm"
              onClick={() => {
                setFilter('all');
                setQuery('');
              }}
            >
              Clear filters
            </Button>
          ) : null}
        </Empty>
      ) : (
        <>
          <div className="hidden rounded-xl border md:block">
            <Table data-testid="knowledge-examples">
              <TableHeader>
                <TableRow className="hover:bg-transparent">
                  <TableHead className="pl-4 text-muted-foreground">Question</TableHead>
                  <TableHead className="w-36 text-muted-foreground">Source</TableHead>
                  <TableHead className="w-12 pr-4">
                    <span className="sr-only">Actions</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {visible.map((example) => (
                  <TableRow key={example.path}>
                    <TableCell className="max-w-0 pl-4 whitespace-normal">
                      <ExampleFile example={example} />
                    </TableCell>
                    <TableCell>
                      <SourceBadge source={example.source} />
                    </TableCell>
                    <TableCell className="pr-4 text-right">
                      <ShowCall example={example} onOpen={setOpen} />
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
          <ul className="divide-y rounded-xl border md:hidden" data-testid="knowledge-examples-list">
            {visible.map((example) => (
              <li key={example.path} className="flex items-start gap-3 p-3">
                <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                  <ExampleFile example={example} />
                  <div className="pl-12">
                    <SourceBadge source={example.source} />
                  </div>
                </div>
                <div className="-mt-1 -mr-1">
                  <ShowCall example={example} onOpen={setOpen} />
                </div>
              </li>
            ))}
          </ul>
        </>
      )}

      <div className="flex flex-col items-center gap-3 rounded-xl border border-dashed border-foreground/20 px-6 py-6 text-center">
        <span className="flex size-10 items-center justify-center rounded-lg border bg-muted/40">
          <PenLineIcon className="size-5" />
        </span>
        <div className="flex flex-col gap-1">
          <p className="text-sm font-medium">An example is a file, reviewed like the rest of the deployment</p>
          <p className="text-xs text-pretty text-muted-foreground">
            Add one under knowledge/examples beside the metadata and deploy it. The engine proves its call for every role it
            names before any agent is given it.
          </p>
        </div>
      </div>

      <CallDialog example={open} onClose={() => setOpen(null)} />
    </section>
  );
}

/** The question and the call, as the sources table draws a source: an attachment row. */
function ExampleFile({ example }: { example: WorkedExample }): ReactElement {
  const Icon = example.source === AGENT_SOURCE ? BotIcon : FileTextIcon;
  const tags = tagsOf(example.tags);
  return (
    <Attachment className="w-full min-w-0 border-0 bg-transparent px-0! py-0!">
      <AttachmentMedia>
        <Icon />
      </AttachmentMedia>
      <AttachmentContent className="min-w-0 flex-1">
        <AttachmentTitle className="whitespace-normal">{example.nl_query}</AttachmentTitle>
        <AttachmentDescription className="flex min-w-0 flex-wrap items-center gap-x-1.5">
          <span className="font-mono">{example.tool}</span>
          {tags.length ? <span aria-hidden="true">·</span> : null}
          {tags.length ? <span>{tags.join(', ')}</span> : null}
        </AttachmentDescription>
      </AttachmentContent>
    </Attachment>
  );
}

function SourceBadge({ source }: { source: string }): ReactElement {
  if (source === AGENT_SOURCE) {
    return (
      <Badge variant="secondary">
        <BotIcon />
        Your agent
      </Badge>
    );
  }
  return (
    <Badge variant="outline" className="text-muted-foreground" title={`source: ${source}`}>
      <PenLineIcon />
      Written
    </Badge>
  );
}

function ShowCall({ example, onOpen }: { example: WorkedExample; onOpen: (example: WorkedExample) => void }): ReactElement {
  const label = `Show the call for: ${example.nl_query}`;
  return (
    <Tooltip>
      <TooltipTrigger render={<Button variant="ghost" size="icon-sm" aria-label={label} onClick={() => onOpen(example)} />}>
        <EyeIcon />
      </TooltipTrigger>
      <TooltipContent>Show the call</TooltipContent>
    </Tooltip>
  );
}

/* ------------------------------------------------------------ instructions */

function InstructionsCard({
  state,
  rules,
}: {
  state: ToolCall<{ instructions: string }>;
  rules: { id: string; summary: string }[];
}): ReactElement {
  const [reading, setReading] = useState(false);
  return (
    <section aria-labelledby="knowledge-instructions" className="flex flex-col gap-3 rounded-xl border p-4">
      <div className="flex items-center gap-2">
        <h2 id="knowledge-instructions" className="mb-0 text-sm font-medium">
          Instructions
        </h2>
        {state.status === 'ready' ? (
          <span className="text-xs text-muted-foreground tabular-nums">{rules.length}</span>
        ) : null}
        {state.status === 'ready' && rules.length > 0 ? (
          <Button variant="ghost" size="xs" className="-mr-1.5 ml-auto" onClick={() => setReading(true)}>
            <BookOpenIcon data-icon="inline-start" />
            Read all
          </Button>
        ) : null}
      </div>
      {state.status === 'loading' ? (
        <div className="flex flex-col gap-2" aria-busy="true">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-full" />
          <Skeleton className="h-4 w-5/6" />
        </div>
      ) : state.status === 'failed' ? (
        <p role="alert" className="text-sm text-destructive">
          {state.message}
        </p>
      ) : state.status === 'idle' ? (
        <p className="text-sm text-pretty text-muted-foreground">get_instructions is not published to your role.</p>
      ) : rules.length === 0 ? (
        <p className="text-sm text-pretty text-muted-foreground" data-testid="knowledge-rules-empty">
          No rule is written for your role. A rule is a file under knowledge/rules beside the metadata.
        </p>
      ) : (
        <ul className="flex flex-col gap-3" data-testid="knowledge-rules">
          {rules.map((rule) => (
            <li key={rule.id} className="flex flex-col gap-0.5">
              <span className="font-mono text-xs text-muted-foreground">{rule.id}</span>
              <p className="line-clamp-3 text-sm text-pretty">{rule.summary}</p>
            </li>
          ))}
        </ul>
      )}
      <Dialog open={reading} onOpenChange={setReading}>
        <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl" data-testid="instructions-dialog">
          <DialogHeader className="gap-2">
            <DialogTitle className="mb-0 pr-8 leading-none heading-xs">Instructions</DialogTitle>
            <DialogDescription>Every rule your role is given, as get_instructions hands them to an agent.</DialogDescription>
          </DialogHeader>
          {state.status === 'ready' ? <Markdown source={state.data.instructions} /> : null}
        </DialogContent>
      </Dialog>
    </section>
  );
}

/* ------------------------------------------------------------------ skills */

/** One skill as `list_skills` lists it. */
export interface SkillEntry {
  uri: string;
  name: string;
  description: string;
  files: number;
  bytes: number;
}

/** One file as `read_skill_file` answers it. */
interface SkillFileRead {
  uri: string;
  mimeType: string;
  size: number;
  text: string;
  files?: { uri: string; size: number }[];
}

/**
 * A skill file's text as a person reads it: without its front matter, and a
 * Markdown link as its words. The panel's Markdown makes no link of anything
 * (it renders deployment text, never a URL); the skill's files are the
 * buttons above it.
 */
export function skillBody(text: string): string {
  const match = /^\uFEFF?---\r?\n[\s\S]*?\r?\n---[ \t]*(\r?\n|$)/.exec(text);
  return (match ? text.slice(match[0].length) : text).trim().replace(/\[([^\]\n]+)\]\([^)\s]+\)/g, '$1');
}

/** The path of a file within its skill: `references/x.md`. */
function fileLabel(uri: string): string {
  return uri.replace(/^skill:\/\/[^/]+\//, '');
}

function SkillsCard({ state }: { state: ToolCall<{ skills: SkillEntry[] }> }): ReactElement {
  const [open, setOpen] = useState<SkillEntry | null>(null);
  const skills = state.status === 'ready' ? state.data.skills : [];
  return (
    <section aria-labelledby="knowledge-skills" className="flex flex-col gap-3 rounded-xl border p-4" data-testid="knowledge-skills-card">
      <div className="flex items-center gap-2">
        <h2 id="knowledge-skills" className="mb-0 text-sm font-medium">
          Skills
        </h2>
        {state.status === 'ready' ? <span className="text-xs text-muted-foreground tabular-nums">{skills.length}</span> : null}
      </div>
      {state.status === 'loading' ? (
        <div className="flex flex-col gap-2" aria-busy="true">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-full" />
        </div>
      ) : state.status === 'failed' ? (
        <p role="alert" className="text-sm text-destructive">
          {state.message}
        </p>
      ) : skills.length === 0 ? (
        <p className="text-sm text-pretty text-muted-foreground">
          No skill is written for your role. A skill is a directory under knowledge/skills beside the metadata.
        </p>
      ) : (
        <ul className="-mx-2 flex flex-col" data-testid="knowledge-skills">
          {skills.map((skill) => (
            <li key={skill.uri}>
              <button
                type="button"
                className="flex w-full flex-col gap-0.5 rounded-md px-2 py-1.5 text-left hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none"
                onClick={() => setOpen(skill)}
                data-testid="knowledge-skill"
              >
                <span className="font-mono text-xs text-muted-foreground">{skill.name}</span>
                <span className="line-clamp-2 text-sm text-pretty">{skill.description}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      <SkillDialog skill={open} onClose={() => setOpen(null)} />
    </section>
  );
}

function SkillDialog({ skill, onClose }: { skill: SkillEntry | null; onClose: () => void }): ReactElement {
  const [uri, setUri] = useState<string | null>(null);
  const reading = uri ?? skill?.uri ?? null;
  const file = useToolCall<SkillFileRead>('read_skill_file', reading ? { uri: reading } : null);
  const main = useToolCall<SkillFileRead>('read_skill_file', skill ? { uri: skill.uri } : null);
  const files = main.status === 'ready' ? (main.data.files ?? []) : [];
  const close = () => {
    setUri(null);
    onClose();
  };
  return (
    <Dialog open={skill !== null} onOpenChange={(next) => !next && close()}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl" data-testid="skill-dialog">
        <DialogHeader className="gap-2">
          <DialogTitle className="mb-0 pr-8 font-mono leading-none heading-xs">{skill?.name}</DialogTitle>
          <DialogDescription>{skill?.description}</DialogDescription>
        </DialogHeader>
        {files.length > 1 ? (
          <div className="flex flex-wrap gap-1.5" data-testid="skill-files">
            {files.map((entry) => (
              <Button
                key={entry.uri}
                size="xs"
                variant={entry.uri === reading ? 'secondary' : 'outline'}
                className="font-mono"
                onClick={() => setUri(entry.uri)}
              >
                {fileLabel(entry.uri)}
              </Button>
            ))}
          </div>
        ) : null}
        {file.status === 'ready' ? (
          file.data.mimeType === 'text/markdown' ? (
            <Markdown source={skillBody(file.data.text)} />
          ) : (
            <CodeBlock>
              <CodeBlockContent>{file.data.text}</CodeBlockContent>
            </CodeBlock>
          )
        ) : file.status === 'failed' ? (
          <p role="alert" className="text-sm text-destructive">
            {file.message}
          </p>
        ) : (
          <Skeleton className="h-24 w-full" />
        )}
      </DialogContent>
    </Dialog>
  );
}

/* ------------------------------------------------------------------ schema */

function SchemaCard({
  state,
  items,
}: {
  state: ToolCall<{ schema: string }>;
  items: { kind: string; name: string; detail: string; members: number }[];
}): ReactElement {
  const [reading, setReading] = useState(false);
  return (
    <section aria-labelledby="knowledge-schema" className="flex flex-col gap-3 rounded-xl border p-4">
      <div className="flex items-center gap-2">
        <h2 id="knowledge-schema" className="mb-0 text-sm font-medium">
          Data
        </h2>
        {state.status === 'ready' ? (
          <span className="text-xs text-muted-foreground tabular-nums">{items.length}</span>
        ) : null}
        {state.status === 'ready' && items.length > 0 ? (
          <Button variant="ghost" size="xs" className="-mr-1.5 ml-auto" onClick={() => setReading(true)}>
            <DatabaseIcon data-icon="inline-start" />
            Read all
          </Button>
        ) : null}
      </div>
      {state.status === 'loading' ? (
        <Skeleton className="h-10 w-full" />
      ) : state.status === 'failed' ? (
        <p role="alert" className="text-sm text-destructive">
          {state.message}
        </p>
      ) : state.status === 'idle' ? (
        <p className="text-sm text-pretty text-muted-foreground">describe_schema is not published to your role.</p>
      ) : items.length === 0 ? (
        <p className="text-sm text-pretty text-muted-foreground">No published tool reaches a table for your role.</p>
      ) : (
        <ul className="flex flex-col gap-2" data-testid="knowledge-schema">
          {items.map((item) => (
            <li key={`${item.kind}:${item.name}`}>
              <Attachment size="sm" className="w-full">
                <AttachmentMedia>
                  <DatabaseIcon />
                </AttachmentMedia>
                <AttachmentContent className="min-w-0 flex-1">
                  <AttachmentTitle>
                    <span className="font-mono">{item.name}</span>
                  </AttachmentTitle>
                  <AttachmentDescription className="truncate">
                    {item.kind} · {item.members} {item.kind === 'Model' ? 'columns' : 'members'}
                    {item.detail ? ` · ${item.detail}` : ''}
                  </AttachmentDescription>
                </AttachmentContent>
              </Attachment>
            </li>
          ))}
        </ul>
      )}
      <p className="text-xs text-pretty text-muted-foreground">
        Only what the tools published to your role reach, described from the comments in the metadata.
      </p>
      <Dialog open={reading} onOpenChange={setReading}>
        <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl" data-testid="schema-dialog">
          <DialogHeader className="gap-2">
            <DialogTitle className="mb-0 pr-8 leading-none heading-xs">Data</DialogTitle>
            <DialogDescription>The description describe_schema gives an agent of your role.</DialogDescription>
          </DialogHeader>
          {state.status === 'ready' ? (
            <CodeBlock size="sm">
              <CodeBlockContent wrap>{state.data.schema}</CodeBlockContent>
            </CodeBlock>
          ) : null}
        </DialogContent>
      </Dialog>
    </section>
  );
}
