import type { ReactElement } from 'react';
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockTitle,
} from '@/components/ui/code-block';
import { cn } from '@/lib/utils';

/**
 * How an AI client is pointed at this deployment — the one source of the
 * clients offered and of what each is given to paste, in the two ways a
 * client can act as a person here:
 *
 * - `sign-in` — Settings › Assistants: the client signs in through this
 *   deployment's own login (OAuth 2.1, the person approves it in the
 *   browser), so the snippet holds only the MCP address;
 * - `key` — the access key a person has just issued on their account page:
 *   the snippet carries the key as a bearer header, and a shell's `curl` is
 *   offered beside the clients, because a key is also how a program calls.
 *
 * Both draw a snippet with {@link ClientSnippetBlock}: settings-11's code
 * block, its title the file or place it goes, and its copy button.
 */

/** The clients offered, in this order, in both modes. */
export const CLIENTS = [
  { id: 'claude-code', label: 'Claude Code' },
  { id: 'claude-desktop', label: 'Claude Desktop' },
  { id: 'cursor', label: 'Cursor' },
  { id: 'other', label: 'Other clients' },
] as const;

export type ClientId = (typeof CLIENTS)[number]['id'];

/** The name a client lists this deployment under when it signs in. */
export const SERVER_NAME = 'donat';

/** A key's name as a client names a server: "Nightly report" → `nightly-report`. */
export function clientName(name: string): string {
  const slug = name
    .normalize('NFKD')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '');
  return slug || SERVER_NAME;
}

/** Who the client acts as, and the addresses it reaches. */
export type Connection =
  | { mode: 'sign-in'; mcp: string }
  | { mode: 'key'; mcp: string; graphql: string; key: string; keyName: string };

export interface ClientSnippet {
  /** A client's id, or `curl` (with a key only). */
  id: ClientId | 'curl';
  label: string;
  /** Where it goes: "Terminal", "claude_desktop_config.json". */
  title: string;
  text: string;
}

const json = (value: unknown) => JSON.stringify(value, null, 2);

/** What each client is given to paste, for one connection. */
export function clientSnippets(connection: Connection): ClientSnippet[] {
  const { mcp } = connection;
  const keyed = connection.mode === 'key';
  const name = keyed ? clientName(connection.keyName) : SERVER_NAME;
  const bearer = keyed ? `Bearer ${connection.key}` : '';
  const text: Record<ClientId, { title: string; text: string }> = {
    'claude-code': {
      title: 'Terminal',
      text: keyed
        ? `claude mcp add --transport http ${name} ${mcp} --header "Authorization: ${bearer}"`
        : `claude mcp add --transport http ${name} ${mcp}`,
    },
    // Claude Desktop reaches a remote server through mcp-remote; the header
    // goes through the environment, as mcp-remote documents it, because an
    // argument with a space in it is split on some systems.
    'claude-desktop': {
      title: 'claude_desktop_config.json',
      text: json({
        mcpServers: {
          [name]: keyed
            ? { command: 'npx', args: ['-y', 'mcp-remote', mcp, '--header', 'Authorization:${AUTH_HEADER}'], env: { AUTH_HEADER: bearer } }
            : { command: 'npx', args: ['-y', 'mcp-remote', mcp] },
        },
      }),
    },
    cursor: {
      title: 'mcp.json',
      text: json({ mcpServers: { [name]: keyed ? { url: mcp, headers: { Authorization: bearer } } : { url: mcp } } }),
    },
    // Any client that speaks MCP over Streamable HTTP: the address, and with
    // a key the usual configuration that sends it.
    other: keyed
      ? { title: 'Streamable HTTP configuration', text: json({ mcpServers: { [name]: { type: 'http', url: mcp, headers: { Authorization: bearer } } } }) }
      : { title: 'MCP address', text: mcp },
  };
  const clients: ClientSnippet[] = CLIENTS.map((client) => ({ id: client.id, label: client.label, ...text[client.id] }));
  if (connection.mode !== 'key') return clients;
  return [
    ...clients,
    {
      id: 'curl',
      label: 'curl',
      title: 'One GraphQL request',
      text: `curl ${connection.graphql} -H "Authorization: ${bearer}" -H "Content-Type: application/json" -d '{"query":"{ __typename }"}'`,
    },
  ];
}

/** One snippet to paste: settings-11's code block, its title, and its copy button. */
export function ClientSnippetBlock({
  snippet,
  size = 'default',
  wrap = false,
  onCopied,
  className,
  copyTestId,
  testId,
}: {
  snippet: Pick<ClientSnippet, 'title' | 'text'>;
  size?: 'default' | 'sm';
  /** Wrap long lines (a key in a header) rather than scroll them. */
  wrap?: boolean;
  /** Told when it is copied: a snippet holding a key counts as keeping the key. */
  onCopied?: () => void;
  className?: string;
  copyTestId?: string;
  testId?: string;
}): ReactElement {
  return (
    <CodeBlock size={size} className={cn(className)}>
      <CodeBlockHeader>
        <CodeBlockTitle>{snippet.title}</CodeBlockTitle>
        <CodeBlockActions>
          <CodeBlockCopyButton value={snippet.text} onClick={onCopied} aria-label={`Copy ${snippet.title}`} data-testid={copyTestId} />
        </CodeBlockActions>
      </CodeBlockHeader>
      {/* `break-word` keeps a long address at its full width on a phone; `anywhere` lets it wrap. */}
      <CodeBlockContent wrap={wrap} className={cn(wrap && '[overflow-wrap:anywhere]!')} data-testid={testId}>
        {snippet.text}
      </CodeBlockContent>
    </CodeBlock>
  );
}
