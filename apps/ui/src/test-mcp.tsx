import type { ReactElement } from 'react';
import { render } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { vi } from 'vitest';
import { TooltipProvider } from '@/components/ui/tooltip';
import { AuthProvider } from './auth/auth-context';
import type { AuthTransport, SessionState } from './auth/session';
import { forgetAgentTools } from './panel/agent';
import { StandProvider } from './stands/stand-context';
import type { Stand } from './stands/types';

/**
 * A stand-in for the engine's `/mcp`, for the agent screens.
 *
 * It answers the two JSON-RPC methods the screens send, the way the engine
 * does: `tools/list` with the tools a role is published, and `tools/call`
 * with a result — `structuredContent`, or `isError: true` and a sentence. A
 * tool a case did not script is refused as the engine refuses an unknown
 * tool, so a screen that asks for more than it should fails visibly.
 */

/** What a scripted tool answers: its structured content, a refusal, or a hang. */
export type ToolAnswer = { ok: unknown } | { refuse: string; structured?: unknown } | 'pending';

export interface McpCall {
  readonly method: string;
  readonly name?: string;
  readonly arguments?: Record<string, unknown>;
  readonly headers: Record<string, string>;
  readonly credentials: RequestCredentials | undefined;
}

export const ok = (value: unknown): ToolAnswer => ({ ok: value });
export const refuse = (text: string, structured?: unknown): ToolAnswer => ({ refuse: text, structured });

const rpc = (id: unknown, result: unknown): Response =>
  new Response(JSON.stringify({ jsonrpc: '2.0', id, result }), {
    status: 200,
    headers: { 'content-type': 'application/json' },
  });

export function stubMcp({
  tools,
  calls = {},
  listFailures = 0,
}: {
  /** The tools `tools/list` answers — a name, or a whole definition (an `inputSchema`) — or 'pending' to never answer. */
  tools: (string | { name: string; [key: string]: unknown })[] | 'pending';
  /** How many `tools/list` requests fail (503) before it answers. */
  listFailures?: number;
  calls?: Record<string, (args: Record<string, unknown>) => ToolAnswer>;
}): { sent: McpCall[] } {
  const sent: McpCall[] = [];
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (input, init) => {
      if (String(input) !== '/mcp') return new Response(null, { status: 404 });
      const body = JSON.parse(String(init?.body)) as {
        id: unknown;
        method: string;
        params?: { name: string; arguments?: Record<string, unknown> };
      };
      sent.push({
        method: body.method,
        name: body.params?.name,
        arguments: body.params?.arguments,
        headers: (init?.headers ?? {}) as Record<string, string>,
        credentials: init?.credentials,
      });
      if (body.method === 'tools/list') {
        if (tools === 'pending') return new Promise<Response>(() => {});
        if (listFailures > 0) {
          listFailures -= 1;
          return new Response(null, { status: 503 });
        }
        return rpc(body.id, { tools: tools.map((tool) => (typeof tool === 'string' ? { name: tool } : tool)) });
      }
      const name = body.params?.name ?? '';
      const answer = calls[name]?.(body.params?.arguments ?? {}) ?? refuse(`unknown tool: ${name}`);
      if (answer === 'pending') return new Promise<Response>(() => {});
      if ('ok' in answer) {
        return rpc(body.id, {
          content: [{ type: 'text', text: JSON.stringify(answer.ok) }],
          structuredContent: answer.ok,
          isError: false,
        });
      }
      return rpc(body.id, {
        content: [{ type: 'text', text: answer.refuse }],
        ...(answer.structured ? { structuredContent: answer.structured } : {}),
        isError: true,
      });
    }),
  );
  return { sent };
}

/** The tool calls a case's screen made, by name. */
export const callsOf = (sent: McpCall[], name: string) => sent.filter((call) => call.name === name);

const STAND: Stand = { id: 'test', label: 'test', graphqlUrl: '/v1/graphql', role: '', resources: [] };

const TRANSPORT: AuthTransport = {
  authorize: () => ({ headers: {}, credentials: 'include' }),
  session: async () => ({ authenticated: true, role: 'staff', roles: ['staff'], tenant: null }),
  recover: async () => false,
  signOut: () => {},
};

/**
 * Render an agent screen as a signed-in person would reach it; `session`
 * changes what the engine says about them (a tenant, say).
 */
export function renderAgent(ui: ReactElement, path = '/', session: Partial<SessionState> = {}) {
  forgetAgentTools();
  const transport: AuthTransport = {
    ...TRANSPORT,
    session: async () => ({ ...(await TRANSPORT.session()), ...session }),
  };
  return render(
    <AuthProvider transport={transport}>
      <StandProvider stands={[STAND]}>
        <TooltipProvider>
          <MemoryRouter initialEntries={[path]}>{ui}</MemoryRouter>
        </TooltipProvider>
      </StandProvider>
    </AuthProvider>,
  );
}
