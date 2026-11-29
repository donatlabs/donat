import { describe, expect, it, vi } from 'vitest';
import { McpFailure, McpRefusal, createMcpClient } from './mcp-client';

/**
 * The client the agent screens ask the engine's `/mcp` through.
 *
 * What it sends is the request an MCP client sends (the conformance harness's
 * headers, a JSON-RPC 2.0 body, the session cookie riding along), and what it
 * hands back is a tool's `structuredContent` — or the engine's own sentence
 * when the tool refused.
 */

function answering(...responses: Response[]) {
  const send = vi.fn<typeof fetch>(async () => responses.shift() ?? new Response(null, { status: 500 }));
  const client = createMcpClient({
    authorize: () => ({ headers: { 'X-Donat-Role': 'staff' }, credentials: 'include' }),
    fetch: send,
  });
  return { client, send };
}

const rpc = (result: unknown, init: ResponseInit = {}) =>
  new Response(JSON.stringify({ jsonrpc: '2.0', id: 1, result }), {
    status: 200,
    headers: { 'content-type': 'application/json' },
    ...init,
  });

describe('createMcpClient', () => {
  it('asks tools/list as an MCP client does, with the session and the role the stand picks', async () => {
    const { client, send } = answering(rpc({ tools: [{ name: 'get_instructions' }, { name: 'store_query' }] }));

    const tools = await client.listTools();

    expect(tools.map((tool) => tool.name)).toEqual(['get_instructions', 'store_query']);
    const [path, init] = send.mock.calls[0]!;
    expect(path).toBe('/mcp');
    expect(init?.method).toBe('POST');
    expect(init?.credentials).toBe('include');
    expect(init?.headers).toEqual({
      'X-Donat-Role': 'staff',
      'content-type': 'application/json',
      accept: 'application/json, text/event-stream',
      'mcp-protocol-version': '2025-06-18',
    });
    expect(JSON.parse(String(init?.body))).toEqual({ jsonrpc: '2.0', id: 1, method: 'tools/list' });
  });

  it('calls a tool by name with its arguments and hands back the structured content', async () => {
    const { client, send } = answering(
      rpc({ content: [{ type: 'text', text: '{}' }], structuredContent: { queries: [] }, isError: false }),
    );

    await expect(client.callTool('list_stored_queries', { source: 'agent' })).resolves.toEqual({ queries: [] });
    expect(JSON.parse(String(send.mock.calls[0]![1]?.body))).toEqual({
      jsonrpc: '2.0',
      id: 1,
      method: 'tools/call',
      params: { name: 'list_stored_queries', arguments: { source: 'agent' } },
    });
  });

  it('numbers its requests, so two answers are never mistaken for one another', async () => {
    const { client, send } = answering(rpc({ tools: [] }), rpc({ tools: [] }));
    await client.listTools();
    await client.listTools();
    expect(send.mock.calls.map(([, init]) => JSON.parse(String(init?.body)).id)).toEqual([1, 2]);
  });

  it('raises a refusal with the engine’s own sentence from content[0].text', async () => {
    const { client } = answering(
      rpc({
        content: [{ type: 'text', text: 'no call `x` is waiting for your approval' }],
        structuredContent: { id: 'x', status: 'failed' },
        isError: true,
      }),
    );

    const refused = await client.callTool('approve_call', { id: 'x' }).catch((error: unknown) => error);
    expect(refused).toBeInstanceOf(McpRefusal);
    expect((refused as McpRefusal).message).toBe('no call `x` is waiting for your approval');
    expect((refused as McpRefusal).structured).toEqual({ id: 'x', status: 'failed' });
  });

  it('says a refusal that carries no sentence is a refusal', async () => {
    const { client } = answering(rpc({ content: [], isError: true }));
    await expect(client.callTool('get_instructions')).rejects.toThrow('The engine refused the call.');
  });

  it('turns a JSON-RPC error into a failure, not a result', async () => {
    const { client } = answering(
      new Response(JSON.stringify({ jsonrpc: '2.0', id: null, error: { code: -32602, message: 'missing MCP protocol version header' } }), {
        status: 400,
        headers: { 'content-type': 'application/json' },
      }),
    );
    const failed = await client.listTools().catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(McpFailure);
    expect((failed as McpFailure).message).toMatch(/missing MCP protocol version header/);
  });

  it('says a session that ended is one, by its status', async () => {
    const { client } = answering(new Response(null, { status: 401 }));
    const failed = await client.callTool('list_cubes').catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(McpFailure);
    expect((failed as McpFailure).status).toBe(401);
    expect((failed as McpFailure).message).toMatch(/no longer signed in/);
  });

  it('hands an ended session to sign-in, once, and does not retry the call', async () => {
    const send = vi.fn<typeof fetch>(async () => new Response(null, { status: 401 }));
    const recover = vi.fn(async () => false);
    const client = createMcpClient({
      authorize: () => ({ headers: {}, credentials: 'include' }),
      fetch: send,
      recover,
    });
    const failed = await client.listTools().catch((error: unknown) => error);
    expect(failed).toBeInstanceOf(McpFailure);
    expect(recover).toHaveBeenCalledTimes(1);
    expect(send).toHaveBeenCalledTimes(1);
  });

  it('says an engine that cannot be reached cannot be reached', async () => {
    const client = createMcpClient({
      authorize: () => ({ headers: {}, credentials: 'include' }),
      fetch: vi.fn<typeof fetch>(async () => {
        throw new TypeError('Failed to fetch');
      }),
    });
    await expect(client.listTools()).rejects.toThrow('The engine could not be reached.');
  });

  it('reads an answer sent as one server-sent event', async () => {
    const { client } = answering(
      new Response(`event: message\ndata: ${JSON.stringify({ jsonrpc: '2.0', id: 1, result: { tools: [{ name: 'list_cubes' }] } })}\n\n`, {
        status: 200,
        headers: { 'content-type': 'text/event-stream' },
      }),
    );
    await expect(client.listTools()).resolves.toEqual([{ name: 'list_cubes' }]);
  });

  it('refuses a body that is not a JSON-RPC message', async () => {
    const { client } = answering(new Response('<html>', { status: 502, headers: { 'content-type': 'text/html' } }));
    await expect(client.listTools()).rejects.toThrow('The engine answered 502 with no message.');
  });
});
