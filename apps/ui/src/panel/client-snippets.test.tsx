import { describe, expect, it } from 'vitest';
import { CLIENTS, SERVER_NAME, clientName, clientSnippets } from './client-snippets';

/**
 * One module says which AI clients are offered and what each is given, for a
 * client that signs in (Settings › Assistants) and for one handed an access
 * key (the new-key dialog), so the two lists and their formats cannot drift.
 */

const MCP = 'https://d.example/mcp';
const SIGN_IN = clientSnippets({ mode: 'sign-in', mcp: MCP });
const KEYED = clientSnippets({ mode: 'key', mcp: MCP, graphql: 'https://d.example/v1/graphql', key: 'eyJ.k', keyName: 'Nightly report' });
const of = (list: typeof SIGN_IN, id: string) => list.find((entry) => entry.id === id)!;

describe('client snippets', () => {
  it('offers the same clients, in the same order, in both modes; a key adds curl after them', () => {
    const ids = CLIENTS.map((client) => client.id);
    expect(SIGN_IN.map((entry) => entry.id)).toEqual(ids);
    expect(KEYED.map((entry) => entry.id)).toEqual([...ids, 'curl']);
    const labels = CLIENTS.map((client) => client.label);
    expect(SIGN_IN.map((entry) => entry.label)).toEqual(labels);
    expect(KEYED.slice(0, ids.length).map((entry) => entry.label)).toEqual(labels);
    // Each code snippet goes to the same place, whichever way the client acts.
    for (const id of ['claude-code', 'claude-desktop', 'cursor']) expect(of(KEYED, id).title).toBe(of(SIGN_IN, id).title);
  });

  it('gives a client that signs in the address only, under the deployment’s name', () => {
    expect(of(SIGN_IN, 'claude-code').text).toBe(`claude mcp add --transport http ${SERVER_NAME} ${MCP}`);
    expect(JSON.parse(of(SIGN_IN, 'claude-desktop').text)).toEqual({
      mcpServers: { [SERVER_NAME]: { command: 'npx', args: ['-y', 'mcp-remote', MCP] } },
    });
    expect(JSON.parse(of(SIGN_IN, 'cursor').text)).toEqual({ mcpServers: { [SERVER_NAME]: { url: MCP } } });
    expect(of(SIGN_IN, 'other').text).toBe(MCP);
    expect(SIGN_IN.some((entry) => entry.text.includes('Authorization'))).toBe(false);
  });

  it('gives every client of a key the same shape, the key as a bearer header, under the key’s name', () => {
    for (const entry of KEYED) expect(entry.text).toContain('Bearer eyJ.k');
    expect(of(KEYED, 'claude-code').text).toBe(
      `claude mcp add --transport http nightly-report ${MCP} --header "Authorization: Bearer eyJ.k"`,
    );
    expect(JSON.parse(of(KEYED, 'claude-desktop').text)).toEqual({
      mcpServers: {
        'nightly-report': {
          command: 'npx',
          args: ['-y', 'mcp-remote', MCP, '--header', 'Authorization:${AUTH_HEADER}'],
          env: { AUTH_HEADER: 'Bearer eyJ.k' },
        },
      },
    });
    expect(JSON.parse(of(KEYED, 'cursor').text)).toEqual({
      mcpServers: { 'nightly-report': { url: MCP, headers: { Authorization: 'Bearer eyJ.k' } } },
    });
  });

  it('names a server after a key, and falls back to the deployment’s name', () => {
    expect(clientName('Nightly report')).toBe('nightly-report');
    expect(clientName('🙂')).toBe(SERVER_NAME);
  });
});
