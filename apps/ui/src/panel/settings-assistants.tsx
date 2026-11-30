import { useEffect, useRef, type ReactElement } from 'react';
import { ExternalLinkIcon, LinkIcon } from 'lucide-react';
import { useLocation } from 'react-router';
import { buttonVariants } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import { Skeleton } from '@/components/ui/skeleton';
import { MCP_PATH } from '../data/mcp-client';
import { ScreenTabs, useScreenView } from './agent';
import { CLIENTS, ClientSnippetBlock, SERVER_NAME, clientSnippets, type ClientId } from './client-snippets';
import { DeclaredIn } from './declared';
import { CopyField, CopyableValue } from './ids';
import { ButtonLink } from './link';
import { Page, PageHeader, SectionCard } from './page';
import { StatusBadge } from './presentation';
import { GUIDE_URL, OPEN_IN, STARTER_PROMPTS } from './starter-prompts';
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
 *
 * Below the setup, "Start with a prompt": the sentences to paste into any
 * assistant, connected or not, that send it to the onboarding instruction first
 * (`starter-prompts.ts`), each in the same settings-11 code block as a
 * client's snippet, with "Open in Claude" and "Open in ChatGPT" beside its
 * copy button, as documentation sites offer them.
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

/** The public address the MCP address is on: where a client looks for how to sign in. */
function originOf(url: string): string {
  try {
    return new URL(url, window.location.origin).origin;
  } catch {
    return window.location.origin;
  }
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
      <StartWithAPrompt />
    </Page>
  );
}

/**
 * The sentences that start an assistant on donat. They need no connection:
 * a chat in a browser reads the onboarding instruction and works from what the person pastes
 * back, and a connected one also reads this deployment over MCP.
 */
function StartWithAPrompt(): ReactElement {
  const { hash } = useLocation();
  const card = useRef<HTMLDivElement>(null);
  // The sidebar's "Ask your assistant something" opens this card.
  useEffect(() => {
    if (hash === '#prompts') card.current?.scrollIntoView({ block: 'start' });
  }, [hash]);
  return (
    <div ref={card} id="prompts" className="scroll-mt-6">
    
    <SectionCard
      title="Start with a prompt"
      description={
        <>
          Open one in Claude or ChatGPT, or copy it into any assistant. It reads the onboarding instruction first
          ({GUIDE_URL}): how the work is done and checked, and where the documentation is. Fill in the part in angle
          brackets.
        </>
      }
      testId="assistants-prompts"
    >
      <div className="flex flex-col gap-4">
        {STARTER_PROMPTS.map((prompt) => (
          <div key={prompt.id} className="flex flex-col gap-2">
            <ClientSnippetBlock
              snippet={prompt}
              wrap
              copyTestId={`assistants-prompt-copy-${prompt.id}`}
              testId={`assistants-prompt-${prompt.id}`}
            />
            <div className="flex flex-wrap gap-2">
              {OPEN_IN.map((assistant) => (
                <a
                  key={assistant.id}
                  href={assistant.href(prompt.text)}
                  target="_blank"
                  rel="noreferrer"
                  className={cn(buttonVariants({ variant: 'outline', size: 'sm' }))}
                  data-testid={`assistants-prompt-open-${assistant.id}-${prompt.id}`}
                >
                  {assistant.label}
                  <ExternalLinkIcon aria-hidden />
                </a>
              ))}
            </div>
          </div>
        ))}
      </div>
    </SectionCard>
    </div>
  );
}

/** The client ids, in the shared order: the tabs and the `?client=` values. */
const CLIENT_IDS: readonly ClientId[] = CLIENTS.map((entry) => entry.id);

function Connect({ url }: { url: string }): ReactElement {
  const [client, setClient] = useScreenView(CLIENT_IDS, { param: 'client' });
  // The snippets every client is given to sign in, from the module the
  // new-key dialog draws its own (with a key) from.
  const code = Object.fromEntries(clientSnippets({ mode: 'sign-in', mcp: url }).map((entry) => [entry.id, entry])) as Record<
    ClientId,
    ReturnType<typeof clientSnippets>[number]
  >;
  const steps: Record<ClientId, SetupStep[]> = {
    'claude-code': [
      {
        key: 'add',
        title: 'Add the server',
        description: 'In a terminal, once. Add --scope user to have it in every project.',
        children: <ClientSnippetBlock snippet={code['claude-code']} />,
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
        children: <ClientSnippetBlock snippet={code['claude-desktop']} />,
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
        children: <ClientSnippetBlock snippet={code.cursor} />,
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
        children: <CopyField id="assistants-other-url" label={code.other.title} value={code.other.text} copyLabel="Copy the MCP address" />,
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
            tabs={CLIENTS.map((entry) => ({ value: entry.id, label: entry.label }))}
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
