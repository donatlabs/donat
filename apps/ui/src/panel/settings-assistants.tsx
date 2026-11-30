import type { ReactElement } from 'react';
import { LinkIcon } from 'lucide-react';
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockTitle,
} from '@/components/ui/code-block';
import { Skeleton } from '@/components/ui/skeleton';
import { MCP_PATH } from '../data/mcp-client';
import { ScreenTabs, useScreenView } from './agent';
import { DeclaredIn } from './declared';
import { CopyField, CopyableValue } from './ids';
import { ButtonLink } from './link';
import { Page, PageHeader, SectionCard } from './page';
import { StatusBadge } from './presentation';
import { Steps, usePublicDocument, type SetupStep } from './settings-parts';
import { ErrorState, RetryButton } from './states';

/**
 * Assistants: how to point an AI assistant at this deployment. Built from
 * the settings blocks — settings-11's right-hand cards (a ruled head with the
 * state and the "Declared in" badge), the MCP address as dialog-1's copy
 * field (`CopyField`), and settings-1's sections switched by line tabs, one
 * per client, each a numbered setup with its ready-to-paste snippet.
 *
 * It reads the deployment's protected-resource metadata
 * (`/.well-known/oauth-protected-resource/mcp`), the document an assistant's
 * client reads first: served, it names the MCP address and says the
 * deployment signs people in for it; not served, no assistant can sign in
 * here, and the screen says so instead of offering snippets that would not
 * work. Nothing is configured from here: which tools a role is given is
 * `mcp.yaml`, and an assistant acts as the person who approved it, with
 * their role, and nothing more.
 */

const TITLE = 'Assistants';
const DESCRIPTION =
  'Connect Claude, Cursor or any MCP client to this deployment. It signs in as you, and can do what your role can do and nothing else.';

const DECLARED_HOW =
  'What an assistant is given is declared in mcp.yaml, per role. It changes with a deploy, never here.';

/** Where an assistant's client learns where MCP is and who signs people in for it. */
export const PROTECTED_RESOURCE_PATH = '/.well-known/oauth-protected-resource/mcp';

/** The parts of the protected-resource metadata (RFC 9728) this screen reads. */
interface ProtectedResource {
  resource?: string;
  authorization_servers?: string[];
}

/** The name an assistant lists this deployment under. */
export const SERVER_NAME = 'donat';

export type Client = 'claude-code' | 'claude-desktop' | 'cursor' | 'other';
const CLIENTS: readonly Client[] = ['claude-code', 'claude-desktop', 'cursor', 'other'];
const CLIENT_LABELS: Record<Client, string> = {
  'claude-code': 'Claude Code',
  'claude-desktop': 'Claude Desktop',
  cursor: 'Cursor',
  other: 'Other clients',
};

/** The public address the MCP address is on: where a client looks for how to sign in. */
function originOf(url: string): string {
  try {
    return new URL(url, window.location.origin).origin;
  } catch {
    return window.location.origin;
  }
}

/** The snippet each client is given, for the MCP address `url`. */
export function snippets(url: string): {
  claudeCode: string;
  claudeDesktop: string;
  cursor: string;
} {
  return {
    claudeCode: `claude mcp add --transport http ${SERVER_NAME} ${url}`,
    claudeDesktop: JSON.stringify(
      { mcpServers: { [SERVER_NAME]: { command: 'npx', args: ['-y', 'mcp-remote', url] } } },
      null,
      2,
    ),
    cursor: JSON.stringify({ mcpServers: { [SERVER_NAME]: { url } } }, null, 2),
  };
}

export function AssistantsSettingsScreen(): ReactElement {
  const resource = usePublicDocument<ProtectedResource>(PROTECTED_RESOURCE_PATH);
  return (
    <Page testId="settings-assistants">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      {resource.status === 'failed' ? (
        <ErrorState
          title="Whether assistants can connect could not be read"
          description={resource.message}
          action={<RetryButton onRetry={resource.reload} />}
        />
      ) : resource.status === 'loading' ? (
        <div className="flex flex-col gap-3 rounded-xl border p-4" aria-busy="true">
          <Skeleton className="h-6 w-48" />
          <Skeleton className="h-4 w-72" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : resource.status === 'absent' ? (
        <SectionCard
          title="MCP endpoint"
          badge={
            <>
              <StatusBadge label="Off" tone="neutral" />
              <DeclaredIn file="mcp.yaml" how={DECLARED_HOW} />
            </>
          }
          description={
            <span data-testid="assistants-off">
              No assistant can sign in to this deployment: it serves no MCP, or it does not sign people in itself.
              Whoever runs it turns both on at deploy time.
            </span>
          }
          testId="assistants-endpoint"
        />
      ) : (
        <Connect url={resource.data.resource || new URL(MCP_PATH, window.location.origin).href} />
      )}
    </Page>
  );
}

function Connect({ url }: { url: string }): ReactElement {
  const [client, setClient] = useScreenView(CLIENTS, { param: 'client' });
  const code = snippets(url);
  const steps: Record<Client, SetupStep[]> = {
    'claude-code': [
      {
        key: 'add',
        title: 'Add the server',
        description: 'In a terminal, once. Add --scope user to have it in every project.',
        children: <Snippet title="Terminal" value={code.claudeCode} />,
      },
      {
        key: 'sign-in',
        title: 'Sign in',
        description: `In Claude Code, run /mcp and choose ${SERVER_NAME}. Your browser opens this deployment’s sign-in; approve the connection there.`,
      },
    ],
    'claude-desktop': [
      {
        key: 'add',
        title: 'Add it to the configuration',
        description:
          'Settings → Developer → Edit Config opens claude_desktop_config.json. Merge this into it; mcp-remote, run by npx, bridges to this address.',
        children: <Snippet title="claude_desktop_config.json" value={code.claudeDesktop} />,
      },
      {
        key: 'sign-in',
        title: 'Restart Claude Desktop and sign in',
        description:
          'Your browser opens this deployment’s sign-in; approve the connection there. Where your plan offers custom connectors, adding the address under Settings → Connectors does the same.',
      },
    ],
    cursor: [
      {
        key: 'add',
        title: 'Add the server',
        description: 'In ~/.cursor/mcp.json for every project, or .cursor/mcp.json in one.',
        children: <Snippet title="mcp.json" value={code.cursor} />,
      },
      {
        key: 'sign-in',
        title: 'Sign in',
        description: `In Cursor’s MCP settings, sign in to ${SERVER_NAME} when it asks. Your browser opens this deployment’s sign-in; approve the connection there.`,
      },
    ],
    other: [
      {
        key: 'add',
        title: 'Give it the address',
        description: 'Any client that speaks MCP over Streamable HTTP connects to this one address.',
        children: <CopyField id="assistants-other-url" label="MCP address" value={url} copyLabel="Copy the MCP address" />,
      },
      {
        key: 'sign-in',
        title: 'Let it find how to sign in',
        description:
          'It reads this document, registers itself and sends you here to approve it (OAuth 2.1 with PKCE). A client with no browser shows you a code to enter instead.',
        children: (
          <CopyableValue
            value={`${originOf(url)}${PROTECTED_RESOURCE_PATH}`}
            label="discovery address"
            testId="assistants-discovery"
          />
        ),
      },
    ],
  };
  return (
    <div className="flex flex-col gap-6">
      <SectionCard
        title="MCP endpoint"
        badge={
          <>
            <StatusBadge label="On" tone="positive" />
            <DeclaredIn file="mcp.yaml" how={DECLARED_HOW} />
          </>
        }
        description="Your assistant signs in as you, through this deployment’s own sign-in. It is given the tools your role is given, and the data your role may read."
        testId="assistants-endpoint"
      >
        <CopyField
          id="assistants-url"
          label="MCP address"
          value={url}
          copyLabel="Copy the MCP address"
          icon={LinkIcon}
          testId="assistants-url"
        />
      </SectionCard>
      <SectionCard
        title="Set up your assistant"
        badge={<DeclaredIn file="mcp.yaml" how={DECLARED_HOW} />}
        description="Pick the client you use. Each setup ends with you approving it in the browser, once."
        testId="assistants-setup"
      >
        <div className="flex flex-col gap-6">
          <ScreenTabs
            tabs={CLIENTS.map((value) => ({ value, label: CLIENT_LABELS[value] }))}
            value={client}
            onChange={setClient}
            label="Clients"
            testId="assistants-clients"
          />
          <Steps steps={steps[client]} testId={`assistants-steps-${client}`} />
        </div>
      </SectionCard>
      <SectionCard
        title="Assistants you connected"
        description="Each assistant you approve is listed in your account, with when it was last used. Ending one there signs it out on its next request."
        action={
          <ButtonLink to="/account#applications" variant="outline" size="sm" data-testid="assistants-applications">
            Open your account
          </ButtonLink>
        }
        testId="assistants-applications-card"
      />
    </div>
  );
}

/** A snippet to paste, with its title and a copy button. */
function Snippet({ title, value }: { title: string; value: string }): ReactElement {
  return (
    <CodeBlock>
      <CodeBlockHeader>
        <CodeBlockTitle>{title}</CodeBlockTitle>
        <CodeBlockActions>
          <CodeBlockCopyButton value={value} aria-label={`Copy ${title}`} />
        </CodeBlockActions>
      </CodeBlockHeader>
      <CodeBlockContent>{value}</CodeBlockContent>
    </CodeBlock>
  );
}
