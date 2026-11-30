import { useState, type ReactElement, type ReactNode } from 'react';
import { BotIcon, BookOpenIcon, DatabaseIcon, FileTextIcon, PenLineIcon, SearchIcon, ShieldCheckIcon, XIcon } from 'lucide-react';
import {
  Attachment,
  AttachmentContent,
  AttachmentDescription,
  AttachmentMedia,
  AttachmentTitle,
} from '@/components/ui/attachment';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { CodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton } from '@/components/ui/code-block';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { Skeleton } from '@/components/ui/skeleton';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  AGENT_SOURCE,
  AgentGate,
  CallDialog,
  ReadOnlyNote,
  ShowCallButton,
  TagList,
  useToolCall,
  type ToolCall,
  type WorkedExample,
} from './agent';
import { formatNumber } from './format';
import { Markdown } from './markdown';
import { Page, PageHeader, Section, SectionCard } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { DataTable, type Column } from './table';

/**
 * What the deployment tells its agents, as the signed-in role is given it.
 *
 * Follows the knowledge-sources page of the workspace blocks (workspace-1):
 * the header, the read-only note in place of the block's upload area (a
 * source here is a file in the deployment, never an upload), a strip of
 * counts (`grid-cols-3 divide-x`), a filter of tabs with counts beside a
 * search, and the sources table on the table block's frame (table-1) — here
 * the worked examples, each a question and the tool call that answers it,
 * with where it came from (a file somebody wrote, or the caller's own agent).
 * Beside it, the project page's instructions card (workspace-4), drawn as the
 * panel's section card (settings-11): the business rules the role is given,
 * and what the data is.
 *
 * Between them, a skills card of the same pattern: the playbooks the role is
 * served, each opening in the dialog block (dialog-1) with its SKILL.md and
 * its other files one click away.
 *
 * A card is drawn only for what the role is published: a tool the role is not
 * given has no card, and the screen never names a tool to its reader. Nothing
 * here writes. A rule or an example is a file beside the deployment's
 * metadata and changes with a deploy; this screen reads what that deploy
 * serves, through the same tools an agent calls.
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
  const offers = {
    instructions: tools.has('get_instructions'),
    schema: tools.has('describe_schema'),
    examples: tools.has('list_stored_queries'),
    skills: tools.has('list_skills'),
  };
  const instructions = useToolCall<{ instructions: string }>('get_instructions', offers.instructions ? {} : null);
  const schema = useToolCall<{ schema: string }>('describe_schema', offers.schema ? {} : null);
  const examples = useToolCall<{ queries: WorkedExample[] }>('list_stored_queries', offers.examples ? {} : null);
  const stores = tools.has('store_query');
  const skills = useToolCall<{ skills: SkillEntry[] }>('list_skills', offers.skills ? {} : null);

  const rules = instructions.status === 'ready' ? rulesOf(instructions.data.instructions) : [];
  const items = schema.status === 'ready' ? schemaItemsOf(schema.data.schema) : [];
  const queries = examples.status === 'ready' ? examples.data.queries : [];
  const written = queries.filter((query) => query.source !== AGENT_SOURCE);
  const remembered = queries.filter((query) => query.source === AGENT_SOURCE);
  const stats = [
    ...(offers.instructions ? [{ label: 'Rules', value: instructions.status === 'ready' ? rules.length : null }] : []),
    ...(offers.examples ? [{ label: 'Examples', value: examples.status === 'ready' ? written.length : null }] : []),
    ...(offers.examples && stores
      ? [{ label: 'Stored by your agent', value: examples.status === 'ready' ? remembered.length : null }]
      : []),
    ...(offers.skills ? [{ label: 'Skills', value: skills.status === 'ready' ? skills.data.skills.length : null }] : []),
    ...(offers.schema ? [{ label: 'Tables and cubes', value: schema.status === 'ready' ? items.length : null }] : []),
  ];
  const cards = (
    <>
      {offers.instructions ? <InstructionsCard state={instructions} rules={rules} /> : null}
      {offers.skills ? <SkillsCard state={skills} /> : null}
      {offers.schema ? <SchemaCard state={schema} items={items} /> : null}
    </>
  );

  return (
    <Page testId="agent-knowledge">
      <PageHeader title={TITLE} description={DESCRIPTION} />

      <ReadOnlyNote title="Knowledge is written in files">
        A rule, a worked example or a skill is a file under knowledge/ beside this deployment’s metadata, reviewed like the
        rest of it. It changes with a deploy; the engine proves an example’s call for every role it names before any agent is
        given it.
      </ReadOnlyNote>

      <div className="rounded-xl border p-4">
        <dl className="grid grid-cols-3 gap-y-3 divide-x sm:flex max-sm:[&>*:nth-child(3n)]:border-e-0">
          {stats.map((stat) => (
            <div
              key={stat.label}
              className="flex min-w-0 flex-col gap-0.5 px-4 first:pl-0 last:pr-0 max-sm:[&:nth-child(3n)]:pr-0 max-sm:[&:nth-child(3n+1)]:pl-0 sm:px-6"
            >
              <dt className="text-xs text-muted-foreground">{stat.label}</dt>
              <dd className="text-lg font-semibold tracking-tight tabular-nums" data-testid={`knowledge-stat-${stat.label}`}>
                {stat.value === null ? <Skeleton className="mt-1 h-5 w-8" /> : formatNumber(stat.value)}
              </dd>
            </div>
          ))}
        </dl>
      </div>

      {offers.examples ? (
        <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_340px] lg:gap-8">
          <Examples
            state={examples}
            queries={queries}
            stores={stores}
            written={written.length}
            remembered={remembered.length}
          />
          <aside className="flex min-w-0 flex-col gap-4">{cards}</aside>
        </div>
      ) : (
        <div className="grid items-start gap-4 md:grid-cols-2 lg:grid-cols-3">{cards}</div>
      )}
    </Page>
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
  const clear = () => {
    setFilter('all');
    setQuery('');
  };
  const columns: Column<WorkedExample>[] = [
    { key: 'question', header: 'Question', cell: (example) => <ExampleFile example={example} />, className: 'max-w-0 whitespace-normal', phone: 'title' },
    { key: 'source', header: 'Source', cell: (example) => <SourceBadge source={example.source} />, className: 'w-36', phone: 'meta' },
    {
      key: 'show',
      header: <span className="sr-only">Actions</span>,
      cell: (example) => <ShowCallButton question={example.nl_query} onOpen={() => setOpen(example)} />,
      align: 'end',
      className: 'w-12',
      phone: 'trailing',
    },
  ];

  return (
    <Section
      id="knowledge-examples"
      className="min-w-0"
      title={
        <span className="flex items-baseline gap-2">
          Worked examples
          {state.status === 'ready' ? (
            <span className="text-sm font-normal text-muted-foreground tabular-nums">{queries.length}</span>
          ) : null}
        </span>
      }
    >
      {state.status === 'failed' ? (
        <ErrorState
          title="The examples could not be loaded"
          description={state.message}
          action={<RetryButton onRetry={state.reload} />}
        />
      ) : state.status === 'ready' && queries.length === 0 ? (
        <EmptyState
          testId="knowledge-examples-empty"
          title="No worked examples yet"
          description="A worked example shows an agent how a question is answered: the words, and the call that answers them."
          items={[
            {
              icon: FileTextIcon,
              title: 'A file beside the metadata',
              description: 'Each example is a file under knowledge/examples, naming the roles it is for.',
            },
            {
              icon: ShieldCheckIcon,
              title: 'Proven before it is given',
              description: 'The engine runs its call for every role it names before any agent reads it.',
            },
          ]}
        />
      ) : (
        <>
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
            <InputGroup className="xl:w-64">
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
          <DataTable
            testId="knowledge-examples"
            label="Worked examples"
            columns={columns}
            rows={state.status === 'ready' ? visible : undefined}
            rowKey={(example) => example.path}
            skeletonRows={4}
            onRowClick={setOpen}
            empty={{
              title: 'No examples match',
              description: 'Try another word, or clear the search and the filter.',
              action: (
                <Button variant="outline" size="sm" onClick={clear}>
                  <XIcon data-icon="inline-start" />
                  Clear filters
                </Button>
              ),
            }}
          />
        </>
      )}

      <CallDialog example={open} onClose={() => setOpen(null)} />
    </Section>
  );
}

/** The question and the call, as the sources table draws a source: an attachment row. */
function ExampleFile({ example }: { example: WorkedExample }): ReactElement {
  const Icon = example.source === AGENT_SOURCE ? BotIcon : FileTextIcon;
  return (
    <Attachment className="w-full min-w-0 items-start border-0 bg-transparent px-0! py-0!">
      <AttachmentMedia>
        <Icon />
      </AttachmentMedia>
      <AttachmentContent className="min-w-0 flex-1 gap-1.5">
        <AttachmentTitle className="font-medium whitespace-normal">{example.nl_query}</AttachmentTitle>
        <AttachmentDescription className="font-mono">{example.tool}</AttachmentDescription>
        <TagList tags={example.tags} />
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

/** How many a card lists, beside its title. */
function CardCount({ children }: { children: ReactNode }): ReactElement {
  return <span className="text-xs font-normal text-muted-foreground tabular-nums">{children}</span>;
}

/** "Read all": the one way a card opens its whole text. */
function ReadAll({ icon: Icon, onClick }: { icon: typeof BookOpenIcon; onClick: () => void }): ReactElement {
  return (
    <Button variant="ghost" size="xs" onClick={onClick}>
      <Icon data-icon="inline-start" />
      Read all
    </Button>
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
    <SectionCard
      id="knowledge-instructions"
      title="Instructions"
      badge={state.status === 'ready' ? <CardCount>{rules.length}</CardCount> : null}
      action={state.status === 'ready' && rules.length > 0 ? <ReadAll icon={BookOpenIcon} onClick={() => setReading(true)} /> : null}
    >
      {state.status === 'failed' ? (
        <ErrorState title="The rules could not be read" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <div className="flex flex-col gap-2" aria-busy="true">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-full" />
          <Skeleton className="h-4 w-5/6" />
        </div>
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
            <DialogDescription>Every rule your role is given, as an agent of your role reads them.</DialogDescription>
          </DialogHeader>
          {state.status === 'ready' ? <Markdown source={state.data.instructions} /> : null}
        </DialogContent>
      </Dialog>
    </SectionCard>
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
  const match = /^﻿?---\r?\n[\s\S]*?\r?\n---[ \t]*(\r?\n|$)/.exec(text);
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
    <SectionCard
      id="knowledge-skills"
      title="Skills"
      badge={state.status === 'ready' ? <CardCount>{skills.length}</CardCount> : null}
      testId="knowledge-skills-card"
    >
      {state.status === 'failed' ? (
        <ErrorState title="The skills could not be listed" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <div className="flex flex-col gap-2" aria-busy="true">
          <Skeleton className="h-4 w-2/3" />
          <Skeleton className="h-4 w-full" />
        </div>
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
    </SectionCard>
  );
}

function SkillDialog({ skill, onClose }: { skill: SkillEntry | null; onClose: () => void }): ReactElement {
  const [uri, setUri] = useState<string | null>(null);
  const reading = uri ?? skill?.uri ?? null;
  // The skill's own file is read once: it is both what is shown first and
  // the list of the skill's other files. Another file is asked only when
  // one is chosen.
  const main = useToolCall<SkillFileRead>('read_skill_file', skill ? { uri: skill.uri } : null);
  const other = reading !== null && reading !== skill?.uri ? reading : null;
  const chosen = useToolCall<SkillFileRead>('read_skill_file', other ? { uri: other } : null);
  const file = other ? chosen : main;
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
              <CodeBlockActions>
                <CodeBlockCopyButton value={file.data.text} aria-label="Copy the file" />
              </CodeBlockActions>
              <CodeBlockContent>{file.data.text}</CodeBlockContent>
            </CodeBlock>
          )
        ) : file.status === 'failed' ? (
          <ErrorState title="The file could not be read" description={file.message} action={<RetryButton onRetry={file.reload} />} />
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
    <SectionCard
      id="knowledge-schema"
      title="Data"
      description="Only what the tools published to your role reach, described from the comments in the metadata."
      badge={state.status === 'ready' ? <CardCount>{items.length}</CardCount> : null}
      action={state.status === 'ready' && items.length > 0 ? <ReadAll icon={DatabaseIcon} onClick={() => setReading(true)} /> : null}
    >
      {state.status === 'failed' ? (
        <ErrorState title="The data could not be described" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <Skeleton className="h-10 w-full" />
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
      <Dialog open={reading} onOpenChange={setReading}>
        <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl" data-testid="schema-dialog">
          <DialogHeader className="gap-2">
            <DialogTitle className="mb-0 pr-8 leading-none heading-xs">Data</DialogTitle>
            <DialogDescription>The description an agent of your role is given of the data it can reach.</DialogDescription>
          </DialogHeader>
          {state.status === 'ready' ? (
            <CodeBlock size="sm">
              <CodeBlockActions>
                <CodeBlockCopyButton value={state.data.schema} aria-label="Copy the description" />
              </CodeBlockActions>
              <CodeBlockContent wrap>{state.data.schema}</CodeBlockContent>
            </CodeBlock>
          ) : null}
        </DialogContent>
      </Dialog>
    </SectionCard>
  );
}
