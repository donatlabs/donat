import { useEffect, useState, type FormEvent, type KeyboardEvent, type ReactElement } from 'react';
import { useSearchParams } from 'react-router';
import {
  BotIcon,
  ChartColumnIcon,
  DatabaseIcon,
  FileTextIcon,
  HistoryIcon,
  MessageSquareIcon,
  PenLineIcon,
  ScrollTextIcon,
  SearchIcon,
  ShieldCheckIcon,
  SparklesIcon,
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
import { CodeBlock, CodeBlockActions, CodeBlockContent, CodeBlockCopyButton } from '@/components/ui/code-block';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
  InputGroupTextarea,
} from '@/components/ui/input-group';
import { Skeleton } from '@/components/ui/skeleton';
import { Tabs, TabsList, TabsTrigger } from '@/components/ui/tabs';
import {
  AGENT_SCREENS,
  AGENT_SOURCE,
  AgentGate,
  ArgumentChips,
  CallDialog,
  CopyLinkButton,
  ReadOnlyNote,
  ScreenTabs,
  ShowCallButton,
  TagList,
  ToolName,
  callsLink,
  offers as screenOffered,
  rulesOf,
  useScreenView,
  useToolCall,
  type Rule,
  type ToolCall,
  type WorkedExample,
} from './agent';
import { formatNumber } from './format';
import { CopyableValue } from './ids';
import { useInspectorItem } from './inspector';
import { ButtonLink, TextLink } from './link';
import { Markdown } from './markdown';
import { Page, PageHeader, Section } from './page';
import { EmptyState, ErrorState, RetryButton } from './states';
import { DataTable, type Column } from './table';
import { useTimeWindow } from './time-window';

export { rulesOf };

/**
 * What the deployment tells its agents, as the signed-in role is given it.
 *
 * Follows the knowledge-sources page of the workspace blocks (workspace-1):
 * the header, the read-only note in place of the block's upload area (a
 * source here is a file in the deployment, never an upload), then one line
 * tab per kind of knowledge (section-header-3's tabs, the view in the URL),
 * each with its count, each given the page's whole width:
 *
 * - **Examples** — the block's filter tabs beside a search over the sources
 *   table (table-1): each a question and the tool call that answers it, where
 *   it came from, and how often its tool was called;
 * - **Rules** — every rule as a row of the description-list block
 *   (description-list-1): its id, and its text, cut at three lines until
 *   shown whole;
 * - **Skills** — the playbooks the role is served, a table (table-1) whose
 *   row opens the skill in the dialog block (dialog-1), its files as line
 *   tabs;
 * - **Data** — the tables and cubes the role's tools reach, a table (table-1);
 * - **Try a question** — what an agent of the role would be given for a
 *   question: agent-3's composer, and its "looked up / searched" results as
 *   attachments — the examples `recall_queries` recalls, with their scores,
 *   and the data `get_context` hands over. The questions tried in this visit
 *   are listed beside them, newest first, and kept nowhere.
 *
 * An example and a skill open from an address of their own
 * (`?example=<path>`, `?skill=<uri>`), so either can be linked to from a chat
 * or another screen; `?try=<question>` opens Try with the question asked.
 *
 * A tab is drawn only for what the role is published: a tool the role is not
 * given has no tab, and the screen never names a tool to its reader. Nothing
 * here writes. A rule or an example is a file beside the deployment's
 * metadata and changes with a deploy; this screen reads what that deploy
 * serves, through the same tools an agent calls.
 */

const TITLE = 'Knowledge';
const DESCRIPTION =
  'What this deployment tells an agent before it answers: its rules, its data, and worked examples. Your role is shown what its agent is given.';

type Filter = 'all' | 'written' | 'agent';
type View = 'examples' | 'rules' | 'skills' | 'data' | 'try';

/** The most groups `call_totals` answers in one call: every tool the role's examples use. */
const MAX_GROUPS = 1000;
/** How many examples Try asks to be recalled. */
const RECALLED = 5;

/** The models and cubes the schema text describes, with how many lines each has. */
export function schemaItemsOf(schema: string): SchemaItem[] {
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

interface SchemaItem {
  kind: string;
  name: string;
  detail: string;
  members: number;
}

/** A size in bytes as a person reads it. */
export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${formatNumber(bytes)} B`;
  if (bytes < 1024 * 1024) return `${formatNumber(bytes / 1024, { maximumFractionDigits: 1 })} KB`;
  return `${formatNumber(bytes / (1024 * 1024), { maximumFractionDigits: 1 })} MB`;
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
    recall: tools.has('recall_queries'),
    context: tools.has('get_context'),
  };
  const tries = offers.recall || offers.context;
  const numbers = screenOffered(AGENT_SCREENS.find((screen) => screen.key === 'numbers')!, tools);
  const readsCalls = tools.has('list_calls');
  const instructions = useToolCall<{ instructions: string }>('get_instructions', offers.instructions ? {} : null);
  const schema = useToolCall<{ schema: string }>('describe_schema', offers.schema ? {} : null);
  const examples = useToolCall<{ queries: WorkedExample[] }>('list_stored_queries', offers.examples ? {} : null);
  const skills = useToolCall<{ skills: SkillEntry[] }>('list_skills', offers.skills ? {} : null);
  // How often each example's tool was called in the last 30 days — the
  // journal does not say which example led to a call, only which tool.
  const usage = useTimeWindow({ defaultRange: '30d', param: 'usage-range' });
  const called = useToolCall<{ totals: { tool: string; calls: number }[] }>(
    'call_totals',
    offers.examples && tools.has('call_totals') ? { by: ['tool'], limit: MAX_GROUPS, ...usage.args } : null,
  );
  const stores = tools.has('store_query');

  const rules = instructions.status === 'ready' ? rulesOf(instructions.data.instructions) : [];
  const items = schema.status === 'ready' ? schemaItemsOf(schema.data.schema) : [];
  const queries = examples.status === 'ready' ? examples.data.queries : [];
  const skillList = skills.status === 'ready' ? skills.data.skills : [];
  const count = (state: ToolCall<unknown>, n: number) => (state.status === 'ready' ? formatNumber(n) : undefined);

  const views: { value: View; label: string; count?: string }[] = [
    ...(offers.examples ? [{ value: 'examples' as const, label: 'Examples', count: count(examples, queries.length) }] : []),
    ...(offers.instructions ? [{ value: 'rules' as const, label: 'Rules', count: count(instructions, rules.length) }] : []),
    ...(offers.skills ? [{ value: 'skills' as const, label: 'Skills', count: count(skills, skillList.length) }] : []),
    // A deployment that describes no table to its agents (`context.data:
    // false`, a hosted console) has no Data view at all, not an empty one.
    ...(offers.schema && !(schema.status === 'ready' && schema.data.schema.trim() === '')
      ? [{ value: 'data' as const, label: 'Data', count: count(schema, items.length) }]
      : []),
    ...(tries ? [{ value: 'try' as const, label: 'Try a question' }] : []),
  ];
  const [search, setSearch] = useSearchParams();
  const asked = search.get('try');
  const [chosen, setView] = useScreenView(
    views.map((entry) => entry.value),
    { clear: ['example', 'skill', 'try'] },
  );
  // A link that asks a question opens Try, whatever view it names.
  const view: View | undefined = asked !== null && tries ? 'try' : views.length ? chosen : undefined;

  // What was tried in this visit, newest first: never kept anywhere.
  const [history, setHistory] = useState<string[]>([]);
  const question = asked?.trim() ?? '';
  useEffect(() => {
    if (!question) return;
    setHistory((current) => [question, ...current.filter((entry) => entry !== question)]);
  }, [question]);
  const ask = (next: string) =>
    setSearch((current) => {
      const updated = new URLSearchParams(current);
      updated.set('try', next);
      updated.set('view', 'try');
      return updated;
    });

  // The example and the skill open from the address, so a link opens them.
  const exampleParam = useInspectorItem('example');
  const skillParam = useInspectorItem('skill');
  const linked = exampleParam.item ? (queries.find((example) => example.path === exampleParam.item) ?? null) : null;
  const linkedSkill = skillParam.item ? (skillList.find((skill) => skill.uri === skillParam.item) ?? null) : null;
  // A match Try recalled is opened in place: the role may recall what it may not list.
  const [recalled, setRecalled] = useState<WorkedExample | null>(null);
  const shownExample = recalled ?? linked;

  return (
    <Page testId="agent-knowledge">
      <PageHeader title={TITLE} description={DESCRIPTION} />

      <ReadOnlyNote title="Knowledge is written in files">
        A rule, a worked example or a skill is a file under knowledge/ beside this deployment’s metadata, reviewed like the
        rest of it. It changes with a deploy; the engine proves an example’s call for every role it names before any agent is
        given it.
      </ReadOnlyNote>

      {views.length > 1 && view ? (
        <ScreenTabs label="Knowledge" tabs={views} value={view} onChange={setView} testId="knowledge-views" />
      ) : null}

      {view === 'examples' ? (
        <Examples
          state={examples}
          queries={queries}
          stores={stores}
          usage={called.status === 'idle' ? undefined : called}
          onOpen={(example) => exampleParam.open(example.path)}
        />
      ) : null}
      {view === 'rules' ? <Rules state={instructions} rules={rules} /> : null}
      {view === 'skills' ? <Skills state={skills} onOpen={(skill) => skillParam.open(skill.uri)} /> : null}
      {view === 'data' ? <Data state={schema} items={items} numbers={numbers} /> : null}
      {view === 'try' ? (
        <TryQuestion
          question={question}
          recall={offers.recall}
          context={offers.context}
          history={history}
          onAsk={ask}
          onClear={() => setHistory([])}
          onOpen={setRecalled}
        />
      ) : null}

      <CallDialog
        example={shownExample}
        onClose={() => (recalled ? setRecalled(null) : exampleParam.close())}
        link={shownExample && !recalled ? `/agent/knowledge?${new URLSearchParams({ example: shownExample.path }).toString()}` : undefined}
        actions={
          shownExample && readsCalls ? (
            <ButtonLink to={callsLink({ tool: shownExample.tool })} variant="outline" size="sm">
              <ScrollTextIcon data-icon="inline-start" />
              Calls of this tool
            </ButtonLink>
          ) : undefined
        }
      />
      <SkillDialog skill={linkedSkill} onClose={skillParam.close} />
    </Page>
  );
}

/* ---------------------------------------------------------------- examples */

function Examples({
  state,
  queries,
  stores,
  usage,
  onOpen,
}: {
  state: ToolCall<{ queries: WorkedExample[] }>;
  queries: WorkedExample[];
  stores: boolean;
  /** The calls of each tool over the last 30 days, when the role counts calls. */
  usage: ToolCall<{ totals: { tool: string; calls: number }[] }> | undefined;
  onOpen: (example: WorkedExample) => void;
}): ReactElement {
  const [filter, setFilter] = useState<Filter>('all');
  const [query, setQuery] = useState('');

  const written = queries.filter((example) => example.source !== AGENT_SOURCE).length;
  const filters: { value: Filter; label: string; count: number }[] = [
    { value: 'all', label: 'All', count: queries.length },
    { value: 'written', label: 'Written', count: written },
    ...(stores ? [{ value: 'agent' as const, label: 'Your agent', count: queries.length - written }] : []),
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
  const callsOf = new Map((usage?.status === 'ready' ? usage.data.totals : []).map((total) => [total.tool, total.calls]));
  const columns: Column<WorkedExample>[] = [
    { key: 'question', header: 'Question', cell: (example) => <ExampleFile example={example} />, className: 'max-w-0 whitespace-normal', phone: 'title' },
    { key: 'source', header: 'Source', cell: (example) => <SourceBadge source={example.source} />, className: 'w-36', phone: 'meta' },
    ...(usage
      ? [
          {
            key: 'called',
            header: <span title="How often the example's tool was called in the last 30 days">Tool calls, 30 days</span>,
            cell: (example: WorkedExample) =>
              usage.status === 'ready' ? (
                <span className="tabular-nums" data-testid="knowledge-called">
                  {formatNumber(callsOf.get(example.tool) ?? 0)}
                </span>
              ) : usage.status === 'failed' ? (
                <span className="text-muted-foreground">–</span>
              ) : (
                <Skeleton className="ml-auto h-4 w-8" />
              ),
            align: 'end' as const,
            className: 'w-36',
            from: 'md' as const,
          },
        ]
      : []),
    {
      key: 'show',
      header: <span className="sr-only">Actions</span>,
      cell: (example) => <ShowCallButton question={example.nl_query} onOpen={() => onOpen(example)} />,
      align: 'end',
      className: 'w-12',
      phone: 'trailing',
    },
  ];

  if (state.status === 'failed') {
    return (
      <ErrorState title="The examples could not be loaded" description={state.message} action={<RetryButton onRetry={state.reload} />} />
    );
  }
  if (state.status === 'ready' && queries.length === 0) {
    return (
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
    );
  }
  return (
    <section className="flex flex-col gap-4" aria-label="Worked examples">
      <div className="flex flex-col gap-3 lg:flex-row lg:items-center lg:justify-between">
        <Tabs value={filter} onValueChange={(value) => setFilter(value as Filter)} className="min-w-0">
          <TabsList aria-label="Filter examples" className="scrollbar-none max-w-full scroll-fade-x justify-start overflow-x-auto">
            {filters.map((entry) => (
              <TabsTrigger key={entry.value} value={entry.value} className="h-full flex-none gap-1.5">
                {entry.label}
                <span className="text-xs text-muted-foreground tabular-nums">{entry.count}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        </Tabs>
        <SearchBox value={query} onChange={setQuery} label="Search examples" />
      </div>
      <DataTable
        testId="knowledge-examples"
        label="Worked examples"
        columns={columns}
        rows={state.status === 'ready' ? visible : undefined}
        rowKey={(example) => example.path}
        skeletonRows={4}
        onRowClick={onOpen}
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
    </section>
  );
}

/** A search over one tab's list: table-1's toolbar input, with its clear button. */
function SearchBox({ value, onChange, label }: { value: string; onChange: (next: string) => void; label: string }): ReactElement {
  return (
    <InputGroup className="lg:w-64">
      <InputGroupAddon>
        <SearchIcon />
      </InputGroupAddon>
      <InputGroupInput
        type="search"
        className="[&::-webkit-search-cancel-button]:appearance-none"
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder={label}
        aria-label={label}
      />
      {value ? (
        <InputGroupAddon align="inline-end">
          <InputGroupButton size="icon-xs" aria-label="Clear search" onClick={() => onChange('')}>
            <XIcon />
          </InputGroupButton>
        </InputGroupAddon>
      ) : null}
    </InputGroup>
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

/* ------------------------------------------------------------------- rules */

/** Every rule, one description-list-1 row each: the id, and the rule cut at three lines until shown whole. */
function Rules({ state, rules }: { state: ToolCall<{ instructions: string }>; rules: Rule[] }): ReactElement {
  if (state.status === 'failed') {
    return <ErrorState title="The rules could not be read" description={state.message} action={<RetryButton onRetry={state.reload} />} />;
  }
  if (state.status !== 'ready') {
    return (
      <div className="flex flex-col gap-2" aria-busy="true">
        <Skeleton className="h-4 w-2/3" />
        <Skeleton className="h-4 w-full" />
        <Skeleton className="h-4 w-5/6" />
      </div>
    );
  }
  if (rules.length === 0) {
    return (
      <EmptyState
        testId="knowledge-rules-empty"
        title="No rule is written for your role"
        description="A rule is a file under knowledge/rules beside the metadata: how this deployment wants its data read and its questions answered."
      />
    );
  }
  return (
    <Section id="knowledge-rules-section" title="Rules" description="Every rule an agent of your role is given, as it reads them.">
      <dl className="flex flex-col" data-testid="knowledge-rules">
        {rules.map((rule) => (
          <RuleRow key={rule.id} rule={rule} />
        ))}
      </dl>
    </Section>
  );
}

function RuleRow({ rule }: { rule: Rule }): ReactElement {
  const [whole, setWhole] = useState(false);
  // A rule that is its one paragraph has nothing more to show.
  const more = rule.body.replace(/\s+/g, ' ').trim() !== rule.summary;
  return (
    <div className="grid grid-cols-1 gap-x-6 gap-y-2 border-t py-5 md:grid-cols-12 md:py-6" data-testid="knowledge-rule">
      <dt className="col-span-4 min-w-0 font-mono text-sm font-semibold break-words text-foreground">{rule.id}</dt>
      <dd className="col-span-8 flex min-w-0 flex-col items-start gap-2">
        {whole ? <Markdown source={rule.body} /> : <p className="line-clamp-3 text-sm text-pretty text-muted-foreground">{rule.summary}</p>}
        {more ? (
          <Button variant="link" size="sm" className="h-auto px-0" onClick={() => setWhole(!whole)} aria-expanded={whole}>
            {whole ? 'Show less' : 'Show all'}
          </Button>
        ) : null}
      </dd>
    </div>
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
 * tabs above it.
 */
export function skillBody(text: string): string {
  const match = /^﻿?---\r?\n[\s\S]*?\r?\n---[ \t]*(\r?\n|$)/.exec(text);
  return (match ? text.slice(match[0].length) : text).trim().replace(/\[([^\]\n]+)\]\([^)\s]+\)/g, '$1');
}

/** The path of a file within its skill: `references/x.md`. */
function fileLabel(uri: string): string {
  return uri.replace(/^skill:\/\/[^/]+\//, '');
}

function Skills({ state, onOpen }: { state: ToolCall<{ skills: SkillEntry[] }>; onOpen: (skill: SkillEntry) => void }): ReactElement {
  const [query, setQuery] = useState('');
  if (state.status === 'failed') {
    return <ErrorState title="The skills could not be listed" description={state.message} action={<RetryButton onRetry={state.reload} />} />;
  }
  const skills = state.status === 'ready' ? state.data.skills : undefined;
  if (skills && skills.length === 0) {
    return (
      <EmptyState
        testId="knowledge-skills-empty"
        title="No skill is written for your role"
        description="A skill is a playbook an agent follows: a directory under knowledge/skills beside the metadata."
      />
    );
  }
  const needle = query.trim().toLowerCase();
  const visible = skills?.filter((skill) => !needle || `${skill.name} ${skill.description}`.toLowerCase().includes(needle));
  const columns: Column<SkillEntry>[] = [
    {
      key: 'name',
      header: 'Name',
      cell: (skill) => <span className="font-mono text-sm">{skill.name}</span>,
      className: 'w-56',
      phone: 'title',
    },
    {
      key: 'description',
      header: 'Description',
      cell: (skill) => <span className="line-clamp-2 text-muted-foreground">{skill.description}</span>,
      className: 'max-w-0 whitespace-normal',
      phone: 'line',
    },
    {
      key: 'files',
      header: 'Files',
      cell: (skill) => <span className="tabular-nums">{formatNumber(skill.files)}</span>,
      align: 'end',
      className: 'w-20',
      phone: 'meta',
    },
    {
      key: 'size',
      header: 'Size',
      cell: (skill) => <span className="text-muted-foreground tabular-nums">{formatBytes(skill.bytes)}</span>,
      align: 'end',
      className: 'w-24',
      from: 'sm',
      phone: 'meta',
    },
  ];
  return (
    <section className="flex flex-col gap-4" aria-label="Skills">
      <div className="flex justify-end">
        <SearchBox value={query} onChange={setQuery} label="Search skills" />
      </div>
      <DataTable
        testId="knowledge-skills"
        label="Skills"
        columns={columns}
        rows={visible}
        rowKey={(skill) => skill.uri}
        skeletonRows={3}
        onRowClick={onOpen}
        empty={{
          title: 'No skills match',
          description: 'Try another word, or clear the search.',
          action: (
            <Button variant="outline" size="sm" onClick={() => setQuery('')}>
              <XIcon data-icon="inline-start" />
              Clear search
            </Button>
          ),
        }}
      />
    </section>
  );
}

/**
 * A skill, whole: the dialog block (dialog-1) as a small page — its name, what
 * it is for, how many files and how large, its address to hand an agent, its
 * files as line tabs (SKILL.md first), and the open file as Markdown or as
 * code to copy.
 */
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
  const listed = main.status === 'ready' ? (main.data.files ?? []) : [];
  // SKILL.md first, then the rest as the engine lists them.
  const files = [...listed.filter((entry) => entry.uri === skill?.uri), ...listed.filter((entry) => entry.uri !== skill?.uri)];
  const close = () => {
    setUri(null);
    onClose();
  };
  return (
    <Dialog open={skill !== null} onOpenChange={(next) => !next && close()}>
      <DialogContent className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-2xl" data-testid="skill-dialog">
        <DialogHeader className="gap-2">
          <DialogTitle className="mb-0 pr-8 font-mono leading-none heading-xs">{skill?.name}</DialogTitle>
          <DialogDescription className="text-pretty">{skill?.description}</DialogDescription>
          {skill ? (
            <p className="text-xs text-muted-foreground tabular-nums" data-testid="skill-size">
              {formatNumber(skill.files)} {skill.files === 1 ? 'file' : 'files'} · {formatBytes(skill.bytes)}
            </p>
          ) : null}
        </DialogHeader>
        {skill ? (
          <div className="flex flex-wrap items-center gap-2">
            <CopyableValue value={skill.uri} label="skill URI" className="min-w-0 flex-1" testId="skill-uri" />
            <CopyLinkButton link={`/agent/knowledge?${new URLSearchParams({ view: 'skills', skill: skill.uri }).toString()}`} />
          </div>
        ) : null}
        {files.length > 1 ? (
          <Tabs value={reading ?? undefined} onValueChange={(next) => setUri(String(next))}>
            <TabsList
              variant="line"
              className="scrollbar-none w-full scroll-fade-x justify-start overflow-x-auto"
              aria-label="Files"
              data-testid="skill-files"
            >
              {files.map((entry) => (
                <TabsTrigger key={entry.uri} value={entry.uri} className="flex-none font-mono">
                  {fileLabel(entry.uri)}
                </TabsTrigger>
              ))}
            </TabsList>
          </Tabs>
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

/* -------------------------------------------------------------------- data */

function Data({ state, items, numbers }: { state: ToolCall<{ schema: string }>; items: SchemaItem[]; numbers: boolean }): ReactElement {
  const [reading, setReading] = useState(false);
  if (state.status === 'failed') {
    return <ErrorState title="The data could not be described" description={state.message} action={<RetryButton onRetry={state.reload} />} />;
  }
  if (state.status === 'ready' && items.length === 0) {
    return (
      <EmptyState
        testId="knowledge-schema-empty"
        title="No published tool reaches a table for your role"
        description="The data an agent is told about is what the tools published to its role read."
      />
    );
  }
  const columns: Column<SchemaItem>[] = [
    {
      key: 'kind',
      header: 'Kind',
      cell: (item) => (
        <Badge variant="outline" className="font-normal">
          {item.kind === 'Cube' ? <ChartColumnIcon /> : <DatabaseIcon />}
          {item.kind}
        </Badge>
      ),
      className: 'w-28',
      phone: 'trailing',
    },
    {
      key: 'name',
      header: 'Name',
      cell: (item) =>
        item.kind === 'Cube' && numbers ? (
          <TextLink to={`/agent/numbers?${new URLSearchParams({ cube: item.name }).toString()}`} className="font-mono">
            {item.name}
          </TextLink>
        ) : (
          <span className="font-mono">{item.name}</span>
        ),
      className: 'w-56',
      phone: 'title',
    },
    {
      key: 'members',
      header: 'Members',
      cell: (item) => (
        <span className="text-muted-foreground tabular-nums">
          {formatNumber(item.members)} {item.kind === 'Model' ? (item.members === 1 ? 'column' : 'columns') : item.members === 1 ? 'member' : 'members'}
        </span>
      ),
      className: 'w-32',
      phone: 'meta',
    },
    {
      key: 'detail',
      header: 'Detail',
      cell: (item) => <span className="line-clamp-2 text-muted-foreground">{item.detail || '–'}</span>,
      className: 'max-w-0 whitespace-normal',
      from: 'md',
    },
  ];
  return (
    <Section
      id="knowledge-schema-section"
      title="Data"
      description="Only what the tools published to your role reach, described from the comments in the metadata."
      actions={
        state.status === 'ready' ? (
          <Button variant="outline" size="sm" onClick={() => setReading(true)}>
            <DatabaseIcon data-icon="inline-start" />
            Read all
          </Button>
        ) : null
      }
    >
      <DataTable
        testId="knowledge-schema"
        label="Data"
        columns={columns}
        rows={state.status === 'ready' ? items : undefined}
        rowKey={(item) => `${item.kind}:${item.name}`}
        skeletonRows={3}
      />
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
    </Section>
  );
}

/* ------------------------------------------------------------ try a question */

/** One example `recall_queries` recalled, with how well it matched. */
interface Recalled extends WorkedExample {
  score: number;
}

/** One piece of the schema `get_context` found for a question. */
interface ContextItem {
  text: string;
  item_type: string;
  model_name: string;
  item_name: string;
  data_type: string;
}

type Context = { strategy: 'full'; schema: string } | { strategy: 'search'; results: ContextItem[] };

/**
 * What an agent of the role is given for a question: agent-3's composer to
 * ask it, and under it what the engine answers the two tools an agent calls
 * first — the examples it recalls, best first with their scores, and the data
 * it is handed. Beside them, the questions tried in this visit.
 */
function TryQuestion({
  question,
  recall,
  context,
  history,
  onAsk,
  onClear,
  onOpen,
}: {
  question: string;
  recall: boolean;
  context: boolean;
  history: string[];
  onAsk: (question: string) => void;
  onClear: () => void;
  onOpen: (example: WorkedExample) => void;
}): ReactElement {
  const [draft, setDraft] = useState(question);
  useEffect(() => setDraft(question), [question]);
  const recalled = useToolCall<{ matches: Recalled[] }>('recall_queries', recall && question ? { question, limit: RECALLED } : null);
  const given = useToolCall<Context>('get_context', context && question ? { question } : null);
  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    const asked = draft.trim();
    if (asked) onAsk(asked);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      submit();
    }
  };

  return (
    <div className="grid items-start gap-6 lg:grid-cols-[minmax(0,1fr)_280px] lg:gap-8" data-testid="knowledge-try">
      <div className="flex min-w-0 flex-col gap-6">
        <form onSubmit={submit}>
          <InputGroup>
            <InputGroupTextarea
              aria-label="A question, as a person would ask it"
              placeholder="Which pets have we sold this week?"
              value={draft}
              onChange={(event) => setDraft(event.target.value)}
              onKeyDown={onKeyDown}
              rows={2}
              maxLength={512}
              className="min-h-0"
              data-testid="knowledge-try-input"
            />
            <InputGroupAddon align="block-end">
              <span className="text-xs text-muted-foreground">Enter to try · Shift+Enter for a new line</span>
              <InputGroupButton type="submit" variant="default" size="sm" className="ml-auto" disabled={!draft.trim()}>
                <SparklesIcon data-icon="inline-start" />
                Try
              </InputGroupButton>
            </InputGroupAddon>
          </InputGroup>
        </form>

        {!question ? (
          <EmptyState
            testId="knowledge-try-empty"
            title="Try a question"
            description="Type a question the way a person would ask it, to see which examples and data an agent of your role is given for it."
          />
        ) : (
          <>
            {recall ? <RecalledExamples state={recalled} onOpen={onOpen} /> : null}
            {context ? <GivenData state={given} /> : null}
          </>
        )}
      </div>

      {history.length > 0 ? (
        <aside className="flex flex-col gap-3 rounded-xl border p-4" aria-labelledby="knowledge-try-history" data-testid="knowledge-try-history">
          <div className="flex items-center justify-between gap-2">
            <h2 id="knowledge-try-history" className="mb-0 flex items-center gap-1.5 text-sm font-medium">
              <HistoryIcon className="size-4 text-muted-foreground" aria-hidden="true" />
              Tried in this visit
            </h2>
            <Button variant="ghost" size="xs" onClick={onClear}>
              Clear
            </Button>
          </div>
          <ol className="-mx-2 flex flex-col">
            {history.map((entry) => (
              <li key={entry}>
                <button
                  type="button"
                  className="flex w-full items-start gap-2 rounded-md px-2 py-1.5 text-left text-sm text-pretty hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none aria-[current=true]:bg-muted"
                  aria-current={entry === question ? 'true' : undefined}
                  onClick={() => onAsk(entry)}
                >
                  <MessageSquareIcon className="mt-0.5 size-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                  <span className="line-clamp-2">{entry}</span>
                </button>
              </li>
            ))}
          </ol>
          <p className="text-xs text-pretty text-muted-foreground">Kept only until you leave or reload this page.</p>
        </aside>
      ) : null}
    </div>
  );
}

function RecalledExamples({
  state,
  onOpen,
}: {
  state: ToolCall<{ matches: Recalled[] }>;
  onOpen: (example: WorkedExample) => void;
}): ReactElement {
  return (
    <Section
      id="knowledge-try-examples"
      title="Examples it would recall"
      description="The worked examples that share the most words with the question, best first. The score counts the words in common, and more when an example holds the whole question."
    >
      {state.status === 'failed' ? (
        <ErrorState title="The examples could not be recalled" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <Skeleton className="h-16 w-full" />
      ) : state.data.matches.length === 0 ? (
        <p className="rounded-lg border border-dashed px-4 py-6 text-center text-sm text-pretty text-muted-foreground" data-testid="knowledge-try-no-examples">
          No example shares a word with this question: an agent is given none, and works the call out from the rules and the data.
        </p>
      ) : (
        <ul className="flex flex-col gap-2" data-testid="knowledge-try-examples">
          {state.data.matches.map((match) => (
            <li key={match.path}>
              <Attachment className="w-full items-start">
                <AttachmentMedia>{match.source === AGENT_SOURCE ? <BotIcon /> : <FileTextIcon />}</AttachmentMedia>
                <AttachmentContent className="min-w-0 flex-1 gap-1.5">
                  <AttachmentTitle className="font-medium whitespace-normal">{match.nl_query}</AttachmentTitle>
                  <span className="flex flex-wrap items-center gap-2">
                    <ToolName name={match.tool} />
                    <SourceBadge source={match.source} />
                  </span>
                  <ArgumentChips args={match.arguments} />
                </AttachmentContent>
                <div className="flex shrink-0 flex-col items-end gap-1">
                  <span className="text-xs text-muted-foreground tabular-nums" data-testid="knowledge-try-score">
                    Score {formatNumber(match.score)}
                  </span>
                  <ShowCallButton question={match.nl_query} onOpen={() => onOpen(match)} />
                </div>
              </Attachment>
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}

function GivenData({ state }: { state: ToolCall<Context> }): ReactElement {
  return (
    <Section id="knowledge-try-data" title="Data it would read" description="The part of the data description an agent is handed for this question.">
      {state.status === 'failed' ? (
        <ErrorState title="The data could not be found" description={state.message} action={<RetryButton onRetry={state.reload} />} />
      ) : state.status !== 'ready' ? (
        <Skeleton className="h-16 w-full" />
      ) : state.data.strategy === 'full' ? (
        <div className="flex flex-col gap-3" data-testid="knowledge-try-full">
          <p className="text-sm text-pretty text-muted-foreground">
            The whole description is small enough to be given in full, whatever the question.
          </p>
          <CodeBlock size="sm">
            <CodeBlockActions>
              <CodeBlockCopyButton value={state.data.schema} aria-label="Copy the description" />
            </CodeBlockActions>
            <CodeBlockContent wrap className="max-h-72 overflow-y-auto">
              {state.data.schema}
            </CodeBlockContent>
          </CodeBlock>
        </div>
      ) : state.data.results.length === 0 ? (
        <p className="rounded-lg border border-dashed px-4 py-6 text-center text-sm text-pretty text-muted-foreground">
          No table or column shares a word with this question.
        </p>
      ) : (
        <ul className="grid gap-2 sm:grid-cols-2" data-testid="knowledge-try-data">
          {state.data.results.map((item) => (
            <li key={`${item.item_type}:${item.model_name}:${item.item_name}`} className="min-w-0">
              <Attachment className="w-full">
                <AttachmentMedia>
                  <DatabaseIcon />
                </AttachmentMedia>
                <AttachmentContent className="min-w-0 flex-1">
                  <AttachmentTitle className="font-mono">
                    {item.item_name && item.item_name !== item.model_name ? `${item.model_name}.${item.item_name}` : item.model_name}
                  </AttachmentTitle>
                  <AttachmentDescription className="truncate">
                    {[item.item_type, item.data_type].filter(Boolean).join(' · ')}
                    {item.text ? ` — ${item.text}` : ''}
                  </AttachmentDescription>
                </AttachmentContent>
              </Attachment>
            </li>
          ))}
        </ul>
      )}
    </Section>
  );
}

