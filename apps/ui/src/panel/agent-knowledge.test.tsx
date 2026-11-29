import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { KnowledgeScreen, rulesOf, schemaItemsOf, skillBody } from './agent-knowledge';
import { callsOf, ok, refuse, renderAgent, stubMcp } from '../test-mcp';

/**
 * The Knowledge screen: what `get_instructions`, `describe_schema` and
 * `list_stored_queries` answer the signed-in role, and nothing else.
 */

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

  it('shows the rules, the data and the worked examples the role is given', async () => {
    const { sent } = stubMcp({ tools: [...CONTEXT, 'store_query'], calls: answers });
    renderAgent(<KnowledgeScreen />);

    const rules = await screen.findByTestId('knowledge-rules');
    expect(within(rules).getByText('pet-status')).toBeTruthy();
    expect(within(rules).getByText('A pet can be bought only while its status is available.')).toBeTruthy();
    expect(within(screen.getByTestId('knowledge-schema')).getByText('pet')).toBeTruthy();
    expect(within(screen.getByTestId('knowledge-schema')).getByText('order_lines')).toBeTruthy();

    const table = screen.getByTestId('knowledge-examples');
    expect(within(table).getByText('Which pets have we sold?')).toBeTruthy();
    expect(within(table).getByText('Written')).toBeTruthy();
    expect(within(table).getByText('Your agent')).toBeTruthy();
    expect(screen.getByTestId('knowledge-stat-Rules').textContent).toBe('2');
    expect(screen.getByTestId('knowledge-stat-Examples').textContent).toBe('1');
    expect(screen.getByTestId('knowledge-stat-Stored by your agent').textContent).toBe('1');
    // Every example, hand-written and stored alike: no source narrows it.
    expect(callsOf(sent, 'list_stored_queries')[0]?.arguments).toEqual({});
  });

  it('narrows the examples to what the caller’s own agent stored', async () => {
    stubMcp({ tools: [...CONTEXT, 'store_query'], calls: answers });
    renderAgent(<KnowledgeScreen />);
    const table = await screen.findByTestId('knowledge-examples');

    fireEvent.click(screen.getByRole('tab', { name: /your agent/i }));

    await waitFor(() => expect(within(table).queryByText('Which pets have we sold?')).toBeNull());
    expect(within(table).getByText('Which pets cost more than 100 dollars?')).toBeTruthy();
  });

  it('offers no "your agent" filter to a role whose agent cannot store', async () => {
    stubMcp({ tools: CONTEXT, calls: { ...answers, list_stored_queries: () => ok({ queries: [EXAMPLES[0]] }) } });
    renderAgent(<KnowledgeScreen />);
    await screen.findByTestId('knowledge-examples');
    expect(screen.queryByRole('tab', { name: /your agent/i })).toBeNull();
    expect(screen.queryByTestId('knowledge-stat-Stored by your agent')).toBeNull();
  });

  it('shows the call behind an example', async () => {
    stubMcp({ tools: CONTEXT, calls: answers });
    renderAgent(<KnowledgeScreen />);
    await screen.findByTestId('knowledge-examples');

    fireEvent.click(screen.getAllByRole('button', { name: /show the call for: which pets have we sold/i })[0]!);

    const dialog = await screen.findByTestId('call-dialog');
    expect(dialog.textContent).toContain('"_eq": "sold"');
    expect(dialog.textContent).toContain('knowledge/examples/sold-pets.md');
  });

  it('says so when the engine refuses the examples, and the rest still shows', async () => {
    stubMcp({
      tools: CONTEXT,
      calls: { ...answers, list_stored_queries: () => refuse('tool is not available for this role') },
    });
    renderAgent(<KnowledgeScreen />);

    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('tool is not available for this role');
    expect(await screen.findByTestId('knowledge-rules')).toBeTruthy();
  });

  it('says there is nothing when no example is written', async () => {
    stubMcp({ tools: CONTEXT, calls: { ...answers, list_stored_queries: () => ok({ queries: [] }) } });
    renderAgent(<KnowledgeScreen />);
    expect((await screen.findByTestId('knowledge-examples-empty')).textContent).toMatch(/no worked examples yet/i);
  });
});

describe('skills on the Knowledge screen', () => {
  const SKILL_MD = '---\nname: sell-a-pet\ndescription: Sell a pet.\nmetadata:\n  donat-roles: staff\n---\n# Selling a pet\n\n1. Find it with `catalogue_search`.\n';
  const REFERENCE = '# What a sale needs\n\nA listed price.\n';
  const skills = {
    list_skills: () =>
      ok({ skills: [{ uri: 'skill://sell-a-pet/SKILL.md', name: 'sell-a-pet', description: 'Sell a pet.', files: 2, bytes: 120 }] }),
    read_skill_file: (args: Record<string, unknown>) =>
      args.uri === 'skill://sell-a-pet/SKILL.md'
        ? ok({
            uri: args.uri, mimeType: 'text/markdown', size: SKILL_MD.length, text: SKILL_MD,
            files: [
              { uri: 'skill://sell-a-pet/SKILL.md', size: SKILL_MD.length },
              { uri: 'skill://sell-a-pet/references/what-a-sale-needs.md', size: REFERENCE.length },
            ],
          })
        : ok({ uri: args.uri, mimeType: 'text/markdown', size: REFERENCE.length, text: REFERENCE }),
  };

  it('lists the skills the role is served and opens one with its files', async () => {
    const { sent } = stubMcp({ tools: [...CONTEXT, 'list_skills', 'read_skill_file'], calls: { ...answers, ...skills } });
    renderAgent(<KnowledgeScreen />);
    const listed = await screen.findAllByTestId('knowledge-skill');
    expect(listed.map((item) => item.textContent)).toEqual(['sell-a-petSell a pet.']);
    expect((await screen.findByTestId('knowledge-stat-Skills')).textContent).toBe('1');

    fireEvent.click(listed[0]!);
    const dialog = await screen.findByTestId('skill-dialog');
    await waitFor(() => expect(dialog.textContent).toContain('Selling a pet'));
    expect(dialog.textContent).not.toContain('donat-roles');
    fireEvent.click(within(dialog).getByRole('button', { name: 'references/what-a-sale-needs.md' }));
    await waitFor(() => expect(screen.getByTestId('skill-dialog').textContent).toContain('What a sale needs'));
    expect(callsOf(sent, 'read_skill_file').map((call) => call.arguments?.uri)).toContain(
      'skill://sell-a-pet/references/what-a-sale-needs.md',
    );
  });

  it('shows no skills card to a role not listed list_skills', async () => {
    const { sent } = stubMcp({ tools: CONTEXT, calls: answers });
    renderAgent(<KnowledgeScreen />);
    await screen.findByTestId('knowledge-rules');
    expect(screen.queryByTestId('knowledge-skills-card')).toBeNull();
    expect(callsOf(sent, 'list_skills')).toEqual([]);
  });

  it('reads a skill without its front matter', () => {
    expect(skillBody(SKILL_MD)).toBe('# Selling a pet\n\n1. Find it with `catalogue_search`.');
    expect(skillBody('No front matter.')).toBe('No front matter.');
    expect(skillBody('See [what a sale needs](references/what-a-sale-needs.md).')).toBe('See what a sale needs.');
  });
});

describe('the knowledge text', () => {
  it('reads each rule’s id and its first paragraph', () => {
    expect(rulesOf(INSTRUCTIONS)).toEqual([
      { id: 'pet-status', summary: 'A pet can be bought only while its status is available.' },
      { id: 'prices', summary: 'Prices are US dollars with two decimals.' },
    ]);
  });

  it('keeps a rule’s own headings inside that rule', () => {
    const text =
      '## rules/returns.md\n\nA pet may be returned within 14 days.\n\n## Exceptions\n\nNot birds.\n\n' +
      '## rules/prices.md\n\nPrices are US dollars.\n\n## Exceptions\n\nNone.';
    expect(rulesOf(text)).toEqual([
      { id: 'returns', summary: 'A pet may be returned within 14 days.' },
      { id: 'prices', summary: 'Prices are US dollars.' },
    ]);
  });

  it('reads each model and cube the schema text describes', () => {
    expect(schemaItemsOf(SCHEMA)).toEqual([
      { kind: 'Model', name: 'pet', detail: 'A pet the shop sells', members: 2 },
      { kind: 'Cube', name: 'order_lines', detail: 'base: order_item', members: 1 },
    ]);
  });
});
