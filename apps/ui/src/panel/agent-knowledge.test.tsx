import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { useLocation } from 'react-router';
import { KnowledgeScreen, formatBytes, rulesOf, schemaItemsOf, skillBody } from './agent-knowledge';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Knowledge screen: what `get_instructions`, `describe_schema`,
 * `list_stored_queries` and `list_skills` answer the signed-in role, one tab
 * each, and what `recall_queries` and `get_context` would give an agent for a
 * question — and nothing else.
 */

let at = '';
function Location() {
  const location = useLocation();
  at = `${location.pathname}${location.search}`;
  return null;
}

const CONTEXT = ['get_instructions', 'recall_queries', 'list_stored_queries', 'describe_schema', 'get_context'];

const INSTRUCTIONS =
  '## rules/pet-status.md\n\nA pet can be bought only while its status is available.\n\nA pet\'s `status` is one of three values.\n\n## rules/prices.md\n\nPrices are US dollars with two decimals.\n';

const SCHEMA =
  '### Model: pet — A pet the shop sells\n  Primary key: id\n  Columns:\n    - id (int4)\n    - name (text)\n\n### Cube: order_lines (base: order_item)\n  Measures:\n    - revenue (numeric): sum(line_total)\n';

const EXAMPLES = [
  {
    nl_query: 'Which pets have we sold?',
    tool: 'inventory_lookup',
    arguments: { where: { status: { _eq: 'sold' } } },
    tags: 'inventory,sales',
    notes: 'Sold pets only.',
    source: 'analyst',
    path: 'knowledge/examples/sold-pets.md',
  },
  {
    nl_query: 'Which pets cost more than 100 dollars?',
    tool: 'inventory_lookup',
    arguments: { where: { price: { _gt: 100 } } },
    tags: 'prices',
    source: 'agent',
    path: 'stored_queries/1',
  },
];

const answers = {
  get_instructions: () => ok({ instructions: INSTRUCTIONS }),
  describe_schema: () => ok({ schema: SCHEMA }),
  list_stored_queries: () => ok({ queries: EXAMPLES }),
};

afterEach(() => {
  vi.unstubAllGlobals();
});

/** The examples table once the engine has answered; the phone list repeats every row. */
async function examplesTable(): Promise<HTMLElement> {
  const root = await screen.findByTestId('knowledge-examples');
  await waitFor(() => expect(root).not.toHaveAttribute('aria-busy'));
  return within(root).getByRole('table');
}

/** Open one of the screen's tabs by its name. */
async function openTab(name: RegExp): Promise<void> {
  fireEvent.click(await screen.findByRole('tab', { name }));
}

function knowledge(path = '/agent/knowledge') {
  return renderAgent(
    <>
      <KnowledgeScreen />
      <Location />
    </>,
    path,
  );
}

describe('KnowledgeScreen', () => {
  it('waits for tools/list before it asks for anything', () => {
    const { sent } = stubMcp({ tools: 'pending' });
    renderAgent(<KnowledgeScreen />);
    expect(screen.getAllByRole('status')[0]!.textContent).toMatch(/loading/i);
    expect(sent.filter((call) => call.method === 'tools/call')).toEqual([]);
  });

  it('tells a role it is not given the screen, and calls no context tool for it', async () => {
    const { sent } = stubMcp({ tools: ['list_pending_calls', 'approve_call', 'reject_call'] });
    renderAgent(<KnowledgeScreen />);
    await screen.findByText('Your role is not given this screen');
    expect(sent.filter((call) => call.method === 'tools/call')).toEqual([]);
  });

  it('gives each kind of knowledge a full-width tab, with its count', async () => {
    const { sent } = stubMcp({ tools: [...CONTEXT, 'store_query'], calls: answers });
    knowledge();
    const table = await examplesTable();
    expect(within(table).getByText('Which pets have we sold?')).toBeTruthy();
    expect(within(table).getByText('Written')).toBeTruthy();
    expect(within(table).getByText('Your agent')).toBeTruthy();
    await waitFor(() =>
      expect(screen.getAllByRole('tab').slice(0, 5).map((tab) => tab.textContent)).toEqual([
        'Examples2',
        'Rules2',
        'Data2',
        'Try a question',
        // The examples' own filter, under the screen's tabs.
        'All2',
      ]),
    );
    // Every example, hand-written and stored alike: no source narrows it.
    expect(callsOf(sent, 'list_stored_queries')[0]?.arguments).toEqual({});
    // No narrow side cards and no strip of counts any more.
    expect(screen.queryByTestId('knowledge-stat-Rules')).toBeNull();
  });

  it('has no Data view for a deployment that describes no table to its agents', async () => {
    // `context.data: false` (a hosted console): describe_schema answers an empty schema.
    stubMcp({ tools: [...CONTEXT, 'store_query'], calls: { ...answers, describe_schema: () => ok({ schema: '' }) } });
    knowledge();
    await examplesTable();
    await waitFor(() =>
      expect(screen.getAllByRole('tab').slice(0, 3).map((tab) => tab.textContent)).toEqual(['Examples2', 'Rules2', 'Try a question']),
    );
  });

  it('shows every rule as a row, its id beside it, cut until shown whole', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    knowledge();
    await openTab(/^Rules/);
    await waitFor(() => expect(at).toBe('/agent/knowledge?view=rules'));
    const rules = await screen.findByTestId('knowledge-rules');
    const rows = within(rules).getAllByTestId('knowledge-rule');
    expect(rows.map((row) => row.querySelector('dt')?.textContent)).toEqual(['pet-status', 'prices']);
    expect(rows[0]!.textContent).toContain('A pet can be bought only while its status is available.');
    expect(rows[0]!.textContent).not.toContain('one of three values');
    fireEvent.click(within(rows[0]!).getByRole('button', { name: 'Show all' }));
    expect(rows[0]!.textContent).toContain('one of three values');
    // A rule that is one paragraph has nothing more to show.
    expect(within(rows[1]!).queryByRole('button', { name: 'Show all' })).toBeNull();
  });

  it('lists the data as a table, a cube linking to Numbers for a role that has it', async () => {
    stubMcp({ tools: [...CONTEXT, 'list_cubes', 'describe_cube', 'query_cube'], calls: answers });
    knowledge('/agent/knowledge?view=data');
    const table = within(await screen.findByTestId('knowledge-schema')).getByRole('table');
    await waitFor(() => expect(within(table).getByText('pet')).toBeTruthy());
    expect(within(table).getByRole('link', { name: 'order_lines' }).getAttribute('href')).toBe('/agent/numbers?cube=order_lines');
    expect(table.textContent).toContain('2 columns');
    expect(table.textContent).toContain('A pet the shop sells');
  });

  it('names a cube without a link for a role that has no Numbers', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    knowledge('/agent/knowledge?view=data');
    const table = within(await screen.findByTestId('knowledge-schema')).getByRole('table');
    await waitFor(() => expect(within(table).getByText('order_lines')).toBeTruthy());
    expect(within(table).queryByRole('link')).toBeNull();
  });

  it('narrows the examples to what the caller’s own agent stored', async () => {
    stubMcp({ tools: [...CONTEXT, 'store_query'], calls: answers });
    renderAgent(<KnowledgeScreen />);
    const table = await examplesTable();

    fireEvent.click(screen.getByRole('tab', { name: /your agent/i }));

    await waitFor(() => expect(within(table).queryByText('Which pets have we sold?')).toBeNull());
    expect(within(table).getByText('Which pets cost more than 100 dollars?')).toBeTruthy();
  });

  it('offers no "your agent" filter to a role whose agent cannot store', async () => {
    stubMcp({ tools: CONTEXT, calls: { ...answers, list_stored_queries: () => ok({ queries: [EXAMPLES[0]] }) } });
    renderAgent(<KnowledgeScreen />);
    await examplesTable();
    expect(screen.queryByRole('tab', { name: /your agent/i })).toBeNull();
  });

  it('opens an example at an address of its own, with where it came from and a link to copy', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    knowledge();
    await examplesTable();

    fireEvent.click(screen.getAllByRole('button', { name: /show the call for: which pets have we sold/i })[0]!);

    const dialog = await screen.findByTestId('call-dialog');
    expect(at).toBe('/agent/knowledge?example=knowledge%2Fexamples%2Fsold-pets.md');
    expect(dialog.textContent).toContain('"_eq": "sold"');
    expect(dialog.textContent).toContain('Sold pets only.');
    expect(within(dialog).getByTestId('call-dialog-path').textContent).toBe('knowledge/examples/sold-pets.md');
    expect(within(dialog).getByTestId('call-dialog-source').textContent).toBe('analyst');
    expect(within(dialog).getByTestId('copy-link')).toBeTruthy();
    // No journal for this role: no way to its calls.
    expect(within(dialog).queryByRole('link', { name: /calls of this tool/i })).toBeNull();
  });

  it('opens a linked example directly, with a way to the calls of its tool', async () => {
    stubMcp({ tools: [...CONTEXT, 'list_calls'], calls: answers });
    knowledge('/agent/knowledge?example=knowledge%2Fexamples%2Fsold-pets.md');
    const dialog = await screen.findByTestId('call-dialog');
    expect(dialog.textContent).toContain('Which pets have we sold?');
    expect(within(dialog).getByRole('link', { name: /calls of this tool/i }).getAttribute('href')).toBe(
      '/agent/calls?tool=inventory_lookup',
    );
    fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => expect(at).toBe('/agent/knowledge'));
  });

  it('says how often each example’s tool was called in the last 30 days, for a role that counts calls', async () => {
    const { sent } = stubMcp({
      tools: [...CONTEXT, 'call_totals'],
      calls: { ...answers, call_totals: () => ok({ totals: [{ tool: 'inventory_lookup', calls: 42 }], next: null }) },
    });
    knowledge();
    const table = await examplesTable();
    expect(within(table).getByRole('columnheader', { name: /tool calls, 30 days/i })).toBeTruthy();
    await waitFor(() => expect(within(table).getAllByTestId('knowledge-called').map((cell) => cell.textContent)).toEqual(['42', '42']));
    const asked = callsOf(sent, 'call_totals')[0]!.arguments!;
    expect(asked.by).toEqual(['tool']);
    expect(new Date(asked.to as string).getTime() - new Date(asked.from as string).getTime()).toBe(30 * 86_400_000);
  });

  it('asks nothing about calls of a role that does not count them', async () => {
    const { sent } = stubMcp({ tools: CONTEXT, calls: answers });
    knowledge();
    const table = await examplesTable();
    expect(within(table).queryByRole('columnheader', { name: /tool calls/i })).toBeNull();
    expect(callsOf(sent, 'call_totals')).toEqual([]);
  });

  it('says so when the engine refuses the examples, and the rest still shows', async () => {
    stubMcp({
      tools: CONTEXT,
      calls: { ...answers, list_stored_queries: () => refuse('tool is not available for this role') },
    });
    renderAgent(<KnowledgeScreen />);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('tool is not available for this role');
    await openTab(/^Rules/);
    expect(await screen.findByTestId('knowledge-rules')).toBeTruthy();
  });

  it('says, once under its header, that knowledge is written in files, and draws no drop zone', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    renderAgent(<KnowledgeScreen />);
    await examplesTable();
    const notes = screen.getAllByRole('note');
    expect(notes).toHaveLength(1);
    expect(notes[0]!.textContent).toContain('Knowledge is written in files');
  });

  it('draws no tab for a tool the role is not given, and names no tool to its reader', async () => {
    const { sent } = stubMcp({ tools: ['describe_schema'], calls: answers });
    renderAgent(<KnowledgeScreen />);
    await screen.findByTestId('knowledge-schema');
    // One kind of knowledge: no tabs at all.
    expect(screen.queryByTestId('knowledge-views')).toBeNull();
    expect(screen.queryByTestId('knowledge-examples')).toBeNull();
    expect(document.body.textContent).not.toMatch(/get_instructions|list_stored_queries|describe_schema/);
    expect(callsOf(sent, 'get_instructions')).toEqual([]);
  });

  it('offers a way out when the search matches nothing', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    renderAgent(<KnowledgeScreen />);
    await examplesTable();
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search examples' }), { target: { value: 'zebra' } });
    const table = within(screen.getByTestId('knowledge-examples')).getByRole('table');
    expect(within(table).getByText('No examples match')).toBeTruthy();
    fireEvent.click(within(table).getByRole('button', { name: 'Clear filters' }));
    await waitFor(() => expect(within(table).getByText('Which pets have we sold?')).toBeTruthy());
  });

  it('opens an example’s call from its row too, with its tags as one tag list', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    renderAgent(<KnowledgeScreen />);
    const table = await examplesTable();
    expect(within(table).getAllByTestId('tag-list')[0]!.textContent).toBe('inventorysales');
    fireEvent.click(table.querySelector('tbody tr')!);
    expect((await screen.findByTestId('call-dialog')).textContent).toContain('Which pets have we sold?');
  });

  it('lets the description of the data be copied', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    knowledge('/agent/knowledge?view=data');
    await screen.findByTestId('knowledge-schema');
    fireEvent.click(await screen.findByRole('button', { name: /read all/i }));
    const dialog = await screen.findByTestId('schema-dialog');
    expect(within(dialog).getByRole('button', { name: 'Copy the description' })).toBeTruthy();
    expect(dialog.textContent).not.toContain('describe_schema');
  });

  it('says there is nothing when no example is written', async () => {
    stubMcp({ tools: CONTEXT, calls: { ...answers, list_stored_queries: () => ok({ queries: [] }) } });
    renderAgent(<KnowledgeScreen />);
    expect((await screen.findByTestId('knowledge-examples-empty')).textContent).toMatch(/no worked examples yet/i);
  });
});

describe('trying a question on the Knowledge screen', () => {
  const MATCHES = [{ ...EXAMPLES[0], score: 7 }];
  const tries = {
    ...answers,
    recall_queries: () => ok({ matches: MATCHES }),
    get_context: () =>
      ok({
        strategy: 'search',
        results: [
          { text: 'whether the pet is sold', item_type: 'column', model_name: 'pet', item_name: 'status', data_type: 'text', expression: '', is_calculated: false },
        ],
      }),
  };

  it('shows what an agent of the role would be given for a question in the address', async () => {
    const { sent } = stubMcp({ tools: CONTEXT, calls: tries });
    knowledge('/agent/knowledge?try=Which+pets+were+sold%3F');
    expect(await screen.findByRole('tab', { name: 'Try a question', selected: true })).toBeTruthy();
    expect((screen.getByTestId('knowledge-try-input') as HTMLTextAreaElement).value).toBe('Which pets were sold?');
    const examples = await screen.findByTestId('knowledge-try-examples');
    expect(examples.textContent).toContain('Which pets have we sold?');
    expect(within(examples).getByTestId('knowledge-try-score').textContent).toBe('Score 7');
    const data = await screen.findByTestId('knowledge-try-data');
    expect(data.textContent).toContain('pet.status');
    expect(data.textContent).toContain('whether the pet is sold');
    expect(callsOf(sent, 'recall_queries')[0]?.arguments).toEqual({ question: 'Which pets were sold?', limit: 5 });
    expect(callsOf(sent, 'get_context')[0]?.arguments).toEqual({ question: 'Which pets were sold?' });

    // A recalled example opens its call where it is.
    fireEvent.click(within(examples).getByRole('button', { name: /show the call for/i }));
    expect((await screen.findByTestId('call-dialog')).textContent).toContain('"_eq": "sold"');
  });

  it('asks on Enter, keeps the question in the address, and lists what was tried, newest first', async () => {
    const { sent } = stubMcp({ tools: CONTEXT, calls: tries });
    knowledge();
    await openTab(/^Try a question/);
    expect(await screen.findByTestId('knowledge-try-empty')).toBeTruthy();
    expect(callsOf(sent, 'recall_queries')).toEqual([]);

    const input = screen.getByTestId('knowledge-try-input');
    fireEvent.change(input, { target: { value: 'sold pets' } });
    fireEvent.keyDown(input, { key: 'Enter' });
    await waitFor(() => expect(at).toBe('/agent/knowledge?view=try&try=sold+pets'));
    await screen.findByTestId('knowledge-try-examples');

    fireEvent.change(input, { target: { value: 'prices' } });
    fireEvent.click(screen.getByRole('button', { name: 'Try' }));
    await waitFor(() => expect(at).toBe('/agent/knowledge?view=try&try=prices'));
    const history = await screen.findByTestId('knowledge-try-history');
    expect(within(history).getAllByRole('listitem').map((item) => item.textContent)).toEqual(['prices', 'sold pets']);

    // An earlier question asks again.
    fireEvent.click(within(history).getByRole('button', { name: 'sold pets' }));
    await waitFor(() => expect(at).toBe('/agent/knowledge?view=try&try=sold+pets'));
    fireEvent.click(within(history).getByRole('button', { name: 'Clear' }));
    expect(screen.queryByTestId('knowledge-try-history')).toBeNull();
  });

  it('says when the whole description is given whatever the question', async () => {
    stubMcp({ tools: CONTEXT, calls: { ...tries, get_context: () => ok({ strategy: 'full', schema: SCHEMA }) } });
    knowledge('/agent/knowledge?try=pets');
    const full = await screen.findByTestId('knowledge-try-full');
    expect(full.textContent).toMatch(/small enough to be given in full/);
    expect(full.textContent).toContain('Model: pet');
  });

  it('says when no example is recalled for the question', async () => {
    stubMcp({ tools: CONTEXT, calls: { ...tries, recall_queries: () => ok({ matches: [] }) } });
    knowledge('/agent/knowledge?try=zebras');
    expect((await screen.findByTestId('knowledge-try-no-examples')).textContent).toMatch(/no example shares a word/i);
  });

  it('asks only the tool the role has: data without examples', async () => {
    const { sent } = stubMcp({ tools: ['describe_schema', 'get_context'], calls: tries });
    knowledge('/agent/knowledge?try=pets');
    await screen.findByTestId('knowledge-try-data');
    expect(screen.queryByTestId('knowledge-try-examples')).toBeNull();
    expect(callsOf(sent, 'recall_queries')).toEqual([]);
  });

  it('is not offered to a role with neither tool', async () => {
    stubMcp({ tools: ['get_instructions', 'list_stored_queries'], calls: answers });
    knowledge('/agent/knowledge?try=pets');
    await examplesTable();
    expect(screen.queryByRole('tab', { name: 'Try a question' })).toBeNull();
    expect(screen.queryByTestId('knowledge-try')).toBeNull();
  });
});

describe('skills on the Knowledge screen', () => {
  const SKILL_MD = '---\nname: sell-a-pet\ndescription: Sell a pet.\nmetadata:\n  donat-roles: staff\n---\n# Selling a pet\n\n1. Find it with `catalogue_search`.\n';
  const REFERENCE = '# What a sale needs\n\nA listed price.\n';
  const skills = {
    list_skills: () =>
      ok({
        skills: [
          { uri: 'skill://sell-a-pet/SKILL.md', name: 'sell-a-pet', description: 'Sell a pet.', files: 2, bytes: 2048 },
          { uri: 'skill://refund/SKILL.md', name: 'refund', description: 'Give money back.', files: 1, bytes: 100 },
        ],
      }),
    read_skill_file: (args: Record<string, unknown>) =>
      args.uri === 'skill://sell-a-pet/SKILL.md'
        ? ok({
            uri: args.uri, mimeType: 'text/markdown', size: SKILL_MD.length, text: SKILL_MD,
            files: [
              { uri: 'skill://sell-a-pet/references/what-a-sale-needs.md', size: REFERENCE.length },
              { uri: 'skill://sell-a-pet/SKILL.md', size: SKILL_MD.length },
            ],
          })
        : ok({ uri: args.uri, mimeType: 'text/markdown', size: REFERENCE.length, text: REFERENCE }),
  };

  it('lists the skills the role is served as a table and opens one with its files as tabs', async () => {
    const { sent } = stubMcp({ tools: [...CONTEXT, 'list_skills', 'read_skill_file'], calls: { ...answers, ...skills } });
    knowledge();
    await openTab(/^Skills/);
    const table = within(await screen.findByTestId('knowledge-skills')).getByRole('table');
    await waitFor(() => expect(within(table).getByText('sell-a-pet')).toBeTruthy());
    expect(table.querySelector('tbody tr')!.textContent).toBe('sell-a-petSell a pet.22 KB');
    expect(screen.getByRole('tab', { name: /^Skills/ }).textContent).toBe('Skills2');

    fireEvent.click(table.querySelector('tbody tr')!);
    await waitFor(() => expect(at).toBe('/agent/knowledge?view=skills&skill=skill%3A%2F%2Fsell-a-pet%2FSKILL.md'));
    const dialog = await screen.findByTestId('skill-dialog');
    await waitFor(() => expect(dialog.textContent).toContain('Selling a pet'));
    expect(dialog.textContent).not.toContain('donat-roles');
    expect(within(dialog).getByTestId('skill-size').textContent).toBe('2 files · 2 KB');
    expect(within(dialog).getByTestId('skill-uri').textContent).toBe('skill://sell-a-pet/SKILL.md');
    expect(within(dialog).getByRole('button', { name: 'Copy skill URI' })).toBeTruthy();
    // SKILL.md first, whatever order the engine listed the files in.
    const files = within(dialog).getByTestId('skill-files');
    expect(within(files).getAllByRole('tab').map((tab) => tab.textContent)).toEqual(['SKILL.md', 'references/what-a-sale-needs.md']);
    // Regression: opening a skill read its own file twice.
    expect(callsOf(sent, 'read_skill_file').map((call) => call.arguments?.uri)).toEqual(['skill://sell-a-pet/SKILL.md']);
    fireEvent.click(within(files).getByRole('tab', { name: 'references/what-a-sale-needs.md' }));
    await waitFor(() => expect(screen.getByTestId('skill-dialog').textContent).toContain('What a sale needs'));
    expect(callsOf(sent, 'read_skill_file').map((call) => call.arguments?.uri)).toEqual([
      'skill://sell-a-pet/SKILL.md',
      'skill://sell-a-pet/references/what-a-sale-needs.md',
    ]);
  });

  it('opens a linked skill directly', async () => {
    stubMcp({ tools: [...CONTEXT, 'list_skills', 'read_skill_file'], calls: { ...answers, ...skills } });
    knowledge('/agent/knowledge?view=skills&skill=skill%3A%2F%2Fsell-a-pet%2FSKILL.md');
    const dialog = await screen.findByTestId('skill-dialog');
    await waitFor(() => expect(dialog.textContent).toContain('Selling a pet'));
  });

  it('searches the skills by name and description', async () => {
    stubMcp({ tools: [...CONTEXT, 'list_skills', 'read_skill_file'], calls: { ...answers, ...skills } });
    knowledge('/agent/knowledge?view=skills');
    const table = within(await screen.findByTestId('knowledge-skills')).getByRole('table');
    await waitFor(() => expect(within(table).getByText('refund')).toBeTruthy());
    fireEvent.change(screen.getByRole('searchbox', { name: 'Search skills' }), { target: { value: 'money' } });
    await waitFor(() => expect(within(table).queryByText('sell-a-pet')).toBeNull());
    expect(within(table).getByText('refund')).toBeTruthy();
  });

  it('shows no skills tab to a role not listed list_skills', async () => {
    const { sent } = stubMcp({ tools: CONTEXT, calls: answers });
    renderAgent(<KnowledgeScreen />);
    await examplesTable();
    expect(screen.queryByRole('tab', { name: /^Skills/ })).toBeNull();
    expect(callsOf(sent, 'list_skills')).toEqual([]);
  });

  it('reads a skill without its front matter', () => {
    expect(skillBody(SKILL_MD)).toBe('# Selling a pet\n\n1. Find it with `catalogue_search`.');
    expect(skillBody('No front matter.')).toBe('No front matter.');
    expect(skillBody('See [what a sale needs](references/what-a-sale-needs.md).')).toBe('See what a sale needs.');
  });
});

describe('the knowledge text', () => {
  it('reads each rule’s id, its first paragraph and the whole of it', () => {
    expect(rulesOf(INSTRUCTIONS)).toEqual([
      {
        id: 'pet-status',
        summary: 'A pet can be bought only while its status is available.',
        body: 'A pet can be bought only while its status is available.\n\nA pet\'s `status` is one of three values.',
      },
      { id: 'prices', summary: 'Prices are US dollars with two decimals.', body: 'Prices are US dollars with two decimals.' },
    ]);
  });

  it('keeps a rule’s own headings inside that rule', () => {
    const text =
      '## rules/returns.md\n\nA pet may be returned within 14 days.\n\n## Exceptions\n\nNot birds.\n\n' +
      '## rules/prices.md\n\nPrices are US dollars.\n\n## Exceptions\n\nNone.';
    expect(rulesOf(text).map(({ id, summary }) => ({ id, summary }))).toEqual([
      { id: 'returns', summary: 'A pet may be returned within 14 days.' },
      { id: 'prices', summary: 'Prices are US dollars.' },
    ]);
    expect(rulesOf(text)[0]!.body).toContain('Not birds.');
  });

  it('reads each model and cube the schema text describes', () => {
    expect(schemaItemsOf(SCHEMA)).toEqual([
      { kind: 'Model', name: 'pet', detail: 'A pet the shop sells', members: 2 },
      { kind: 'Cube', name: 'order_lines', detail: 'base: order_item', members: 1 },
    ]);
  });

  it('says a size in bytes as a person reads it', () => {
    expect(formatBytes(120)).toBe('120 B');
    expect(formatBytes(2048)).toBe('2 KB');
    expect(formatBytes(1536)).toBe('1.5 KB');
    expect(formatBytes(3 * 1024 * 1024)).toBe('3 MB');
  });
});
