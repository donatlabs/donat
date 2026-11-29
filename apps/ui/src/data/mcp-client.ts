/**
 * The engine's MCP surface, spoken from the browser.
 *
 * The agent screens show what the engine's own MCP tools answer — the rules
 * and worked examples an agent is given, what a person's agent remembered, the
 * declared numbers, the calls that wait for a second person. They ask `/mcp`
 * exactly as an agent's client does, with the signed-in person's session
 * cookie: the same role, the same per-role publication, the same refusals.
 * Nothing here is a panel endpoint, and nothing is answered that the person's
 * own agent would not be answered.
 *
 * Two JSON-RPC methods are used: `tools/list`, which says which tools the role
 * is published (and so which screens it has), and `tools/call`. A tool's
 * answer is its `structuredContent`; a refusal is a result with `isError: true`
 * and the engine's sentence in `content[0].text`, raised as {@link McpRefusal}.
 * Anything else that goes wrong — the engine unreachable, the session ended,
 * a JSON-RPC error — is an {@link McpFailure}.
 *
 * The headers are the ones the conformance harness sends (`crates/conformance`,
 * `Running::post` on `/mcp`): the protocol version the engine speaks, and an
 * `Accept` that admits both answers streamable HTTP allows. The request is
 * same-origin — the panel is served by the engine, or proxied to it — which
 * is what lets the session cookie ride along and what the engine's fetch
 * metadata checks admit.
 */

import type { RequestAuth } from '../auth/session';

/** The MCP protocol revision the engine implements. */
export const MCP_PROTOCOL_VERSION = '2025-06-18';

/** Where the engine serves MCP, on the panel's own origin. */
export const MCP_PATH = '/mcp';

/** One tool as `tools/list` describes it; the screens read only the name. */
export interface McpTool {
  name: string;
  title?: string;
  description?: string;
}

/** The engine said no: the tool ran, or was asked for, and refused. */
export class McpRefusal extends Error {
  /** What the refusal carried besides its sentence, when anything. */
  readonly structured: unknown;

  constructor(message: string, structured?: unknown) {
    super(message);
    this.name = 'McpRefusal';
    this.structured = structured;
  }
}

/** The call did not get an answer: transport, session, or protocol. */
export class McpFailure extends Error {
  readonly status?: number;

  constructor(message: string, status?: number) {
    super(message);
    this.name = 'McpFailure';
    this.status = status;
  }
}

export interface McpClient {
  /** The names of every tool the caller's role is published. */
  listTools(): Promise<McpTool[]>;
  /** The tool's `structuredContent`, or an {@link McpRefusal}. */
  callTool<T = unknown>(name: string, args?: Record<string, unknown>): Promise<T>;
}

export interface McpClientOptions {
  /** The role header and credentials for one request (`AuthState.authorize`). */
  authorize: () => RequestAuth;
  endpoint?: string;
  /** Read at call time, so a test's stubbed global is the one used. */
  fetch?: typeof fetch;
  /**
   * Asked once when the engine answers 401 — an ended session
   * (`AuthState.recover`, which sends the browser to sign in). Without it the
   * screen would offer a Retry that can never work.
   */
  recover?: () => Promise<boolean>;
}

type JsonObject = Record<string, unknown>;

const isObject = (value: unknown): value is JsonObject =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

/**
 * The JSON-RPC message in a response body. The engine answers JSON; a server
 * may answer the same message as one `text/event-stream` event, which the
 * `Accept` header allows, so that is read too.
 */
function messageOf(contentType: string, body: string): unknown {
  if (contentType.includes('text/event-stream')) {
    const data = body
      .split('\n')
      .filter((line) => line.startsWith('data:'))
      .map((line) => line.slice(5).trim())
      .join('\n');
    return JSON.parse(data);
  }
  return JSON.parse(body);
}

/** The sentence a refusal carries: its first text content. */
function refusalText(result: JsonObject): string {
  const content = Array.isArray(result.content) ? result.content : [];
  const first = content.find(
    (item): item is { type: string; text: string } =>
      isObject(item) && item.type === 'text' && typeof item.text === 'string',
  );
  return first?.text || 'The engine refused the call.';
}

export function createMcpClient({ authorize, endpoint = MCP_PATH, fetch: send, recover }: McpClientOptions): McpClient {
  let nextId = 1;

  async function rpc(method: string, params?: JsonObject): Promise<JsonObject> {
    const auth = authorize();
    const id = nextId++;
    let response: Response;
    try {
      response = await (send ?? globalThis.fetch)(endpoint, {
        method: 'POST',
        credentials: auth.credentials,
        headers: {
          ...auth.headers,
          'content-type': 'application/json',
          accept: 'application/json, text/event-stream',
          'mcp-protocol-version': MCP_PROTOCOL_VERSION,
        },
        body: JSON.stringify({ jsonrpc: '2.0', id, method, ...(params ? { params } : {}) }),
      });
    } catch {
      throw new McpFailure('The engine could not be reached.');
    }
    if (response.status === 401) {
      // Nothing here can sign anybody in again; recovery hands the browser to
      // the sign-in screen, and the call is not retried.
      await recover?.();
      throw new McpFailure('You are no longer signed in. Sign in again to see this.', 401);
    }
    const text = await response.text();
    let message: unknown;
    try {
      message = messageOf(response.headers.get('content-type') ?? '', text);
    } catch {
      throw new McpFailure(`The engine answered ${response.status} with no message.`, response.status);
    }
    if (!isObject(message)) {
      throw new McpFailure('The engine answered something that is not a JSON-RPC message.', response.status);
    }
    if (isObject(message.error)) {
      const said = typeof message.error.message === 'string' ? message.error.message : 'unknown error';
      throw new McpFailure(`The engine refused the request: ${said}`, response.status);
    }
    if (!response.ok || !isObject(message.result)) {
      throw new McpFailure(`The engine answered ${response.status}.`, response.status);
    }
    return message.result;
  }

  return {
    async listTools() {
      const result = await rpc('tools/list');
      const tools = Array.isArray(result.tools) ? result.tools : [];
      return tools.filter(
        (tool): tool is McpTool => isObject(tool) && typeof tool.name === 'string',
      );
    },
    async callTool<T>(name: string, args: Record<string, unknown> = {}) {
      const result = await rpc('tools/call', { name, arguments: args });
      if (result.isError === true) {
        throw new McpRefusal(refusalText(result), result.structuredContent);
      }
      return result.structuredContent as T;
    },
  };
}

/** The sentence to show for any failure of a call. */
export function mcpErrorMessage(error: unknown): string {
  if (error instanceof Error && error.message) return error.message;
  return 'Something went wrong.';
}
