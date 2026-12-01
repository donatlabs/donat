import { useEffect, useState, type ReactElement, type ReactNode } from 'react';
import { ArrowUpRightIcon, CodeXmlIcon, CopyIcon, SquareTerminalIcon } from 'lucide-react';
import { Button, buttonVariants } from '@/components/ui/button';
import { Card, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { Item, ItemActions, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemSeparator, ItemTitle } from '@/components/ui/item';
import { cn } from '@/lib/utils';
import { listApplications } from '@/auth/account-api';
import { MCP_PATH } from '../data/mcp-client';
import { AssistantMark, ASSISTANT_MARKS, CURSOR_MARK } from './assistant-marks';
import { SERVER_NAME } from './client-snippets';
import { CopyField } from './ids';
import { notify } from './notify';
import { Page } from './page';
import { PROTECTED_RESOURCE_PATH } from './settings-assistants';
import { usePublicDocument } from './settings-parts';
import { OPEN_IN, onboardPrompt } from './starter-prompts';

const MARK = Object.fromEntries(ASSISTANT_MARKS.map((mark) => [mark.id, mark.path])) as Record<string, string>;

/**
 * Whether the person has connected any assistant yet: `none` until one
 * has, `some` after, `unknown` where no assistant can sign in or the engine
 * could not say (then nothing is offered in place of the overview).
 */
export function useConnectedAssistants(): 'none' | 'some' | 'unknown' {
  const resource = usePublicDocument<unknown>(PROTECTED_RESOURCE_PATH);
  const [state, setState] = useState<'none' | 'some' | 'unknown'>('unknown');
  const served = resource.status === 'ready';
  useEffect(() => {
    if (!served) {
      setState('unknown');
      return;
    }
    let live = true;
    listApplications()
      .then((applications) => live && setState(applications.length === 0 ? 'none' : 'some'))
      .catch(() => live && setState('unknown'));
    return () => {
      live = false;
    };
  }, [served]);
  return state;
}

/** How a client is installed: a link it opens, or something copied first. */
type Install =
  | { kind: 'link'; href: string; copy?: { text: string; done: string; hint: string } }
  | { kind: 'copy'; text: string; done: string; hint: string };

interface Client {
  id: string;
  name: string;
  /** What installing does, in a line. */
  how: string;
  mark: ReactNode;
  install: Install;
}

interface Family {
  title: string;
  clients: Client[];
}

const mark = (path: string) => <AssistantMark path={path} className="size-5" />;

/** The assistants, grouped as people know them, and how each one is installed. */
export function families(mcp: string): Family[] {
  const address = { text: mcp, done: 'Address copied', hint: 'Paste it where the page asks for a URL.' };
  const cursorConfig = btoa(JSON.stringify({ url: mcp }));
  const vscode = encodeURIComponent(JSON.stringify({ name: SERVER_NAME, type: 'http', url: mcp }));
  return [
    {
      title: 'Claude',
      clients: [
        {
          id: 'claude',
          name: 'Claude and Claude Desktop',
          how: 'Settings › Connectors › Add custom connector, with this address.',
          mark: mark(MARK.claude),
          install: { kind: 'link', href: 'https://claude.ai/settings/connectors', copy: address },
        },
        {
          id: 'claude-code',
          name: 'Claude Code',
          how: 'Run the command, then /mcp to sign in.',
          mark: <SquareTerminalIcon className="size-5" />,
          install: {
            kind: 'copy',
            text: `claude mcp add --transport http ${SERVER_NAME} ${mcp}`,
            done: 'Command copied',
            hint: 'Run it in a terminal, then /mcp in Claude Code to sign in.',
          },
        },
      ],
    },
    {
      title: 'ChatGPT and Codex',
      clients: [
        {
          id: 'chatgpt',
          name: 'ChatGPT',
          how: 'Settings › Connectors › Create, with this address (developer mode).',
          mark: mark(MARK.chatgpt),
          install: { kind: 'link', href: 'https://chatgpt.com/#settings/Connectors', copy: address },
        },
        {
          id: 'codex',
          name: 'Codex',
          how: 'Run the command, then sign in when Codex asks.',
          mark: <SquareTerminalIcon className="size-5" />,
          install: {
            kind: 'copy',
            text: `codex mcp add ${SERVER_NAME} --url ${mcp}`,
            done: 'Command copied',
            hint: 'Run it in a terminal; Codex opens this deployment’s sign-in.',
          },
        },
      ],
    },
    {
      title: 'Editors',
      clients: [
        {
          id: 'cursor',
          name: 'Cursor',
          how: 'Opens Cursor with the server filled in.',
          mark: mark(CURSOR_MARK),
          install: {
            kind: 'link',
            href: `cursor://anysphere.cursor-deeplink/mcp/install?name=${SERVER_NAME}&config=${encodeURIComponent(cursorConfig)}`,
          },
        },
        {
          id: 'vscode',
          name: 'VS Code',
          how: 'Opens VS Code with the server filled in.',
          mark: <CodeXmlIcon className="size-5" />,
          install: { kind: 'link', href: `vscode:mcp/install?${vscode}` },
        },
      ],
    },
  ];
}

async function copy(text: string, done: string, hint: string): Promise<void> {
  try {
    await navigator.clipboard.writeText(text);
    notify.success(done, hint);
  } catch {
    notify.info('Copy this', text);
  }
}

function InstallButton({ client }: { client: Client }): ReactElement {
  const { install } = client;
  const testId = `connect-install-${client.id}`;
  if (install.kind === 'copy') {
    return (
      <Button type="button" variant="outline" size="sm" onClick={() => void copy(install.text, install.done, install.hint)} data-testid={testId}>
        Install
        <CopyIcon data-icon="inline-end" />
      </Button>
    );
  }
  const external = install.href.startsWith('https:');
  return (
    <a
      href={install.href}
      target={external ? '_blank' : undefined}
      rel={external ? 'noreferrer' : undefined}
      className={cn(buttonVariants({ variant: 'outline', size: 'sm' }))}
      onClick={() => install.copy && void copy(install.copy.text, install.copy.done, install.copy.hint)}
      data-testid={testId}
    >
      Install
      <ArrowUpRightIcon data-icon="inline-end" />
    </a>
  );
}

/**
 * Connect your agent: what a person sees in place of the overview until any
 * assistant of theirs is connected, and at /agent/connect after. Laid out as
 * empty-section-2 — a heading over a grid — with a card per family of
 * assistants, one item each (Item) and an Install button that opens the
 * place to add this deployment or copies the command that does; beside them
 * the MCP address (dialog-1's copy field) and the prompt that starts any
 * assistant on donat.
 */
export function ConnectYourAgent({ onSkip }: { onSkip?: () => void }): ReactElement {
  const resource = usePublicDocument<{ resource?: string }>(PROTECTED_RESOURCE_PATH);
  const mcp = (resource.status === 'ready' && resource.data.resource) || new URL(MCP_PATH, window.location.origin).href;
  const prompt = onboardPrompt(mcp);
  return (
    <Page testId="connect-your-agent">
      <div className="mx-auto flex max-w-2xl flex-col items-center gap-3 py-6 text-center">
        <h1 className="font-heading text-3xl leading-tight font-medium tracking-tight text-balance text-foreground">
          Work on donat from the assistant you already use.
        </h1>
        <p className="text-sm text-muted-foreground">
          Connect it once: it signs in as you, and is given what your role is given, nothing more.
        </p>
        {onSkip && (
          <Button type="button" variant="link" size="sm" onClick={onSkip} data-testid="connect-skip">
            Show the overview instead
          </Button>
        )}
      </div>
      <div className="grid gap-6 lg:grid-cols-2">
        <div className="flex min-w-0 flex-col gap-6">
          {families(mcp).map((family) => (
            <Card key={family.title} data-testid={`connect-family-${family.title}`}>
              <CardHeader>
                <CardTitle>{family.title}</CardTitle>
              </CardHeader>
              <CardContent>
                <ItemGroup>
                  {family.clients.map((client, index) => (
                    <div key={client.id}>
                      {index > 0 && <ItemSeparator />}
                      <Item className="px-0">
                        <ItemMedia>{client.mark}</ItemMedia>
                        <ItemContent>
                          <ItemTitle>{client.name}</ItemTitle>
                          <ItemDescription>{client.how}</ItemDescription>
                        </ItemContent>
                        <ItemActions>
                          <InstallButton client={client} />
                        </ItemActions>
                      </Item>
                    </div>
                  ))}
                </ItemGroup>
              </CardContent>
            </Card>
          ))}
        </div>
        <div className="flex min-w-0 flex-col gap-6">
          <Card>
            <CardHeader>
              <CardTitle>MCP</CardTitle>
              <CardDescription>Any client that speaks MCP connects to this one address and signs in here.</CardDescription>
            </CardHeader>
            <CardContent>
              <CopyField id="connect-mcp-url" label="URL" value={mcp} copyLabel="Copy the MCP address" testId="connect-mcp-url" />
            </CardContent>
          </Card>
          <Card>
            <CardHeader>
              <CardTitle>Start with a prompt</CardTitle>
              <CardDescription>
                No install: paste it into any assistant. It reads how the work is done, then asks what you want to build.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-col gap-3">
              <p className="rounded-md bg-muted px-3 py-2 font-mono text-xs break-words text-foreground" data-testid="connect-prompt">
                {prompt}
              </p>
              <div className="flex flex-wrap gap-2">
                <Button type="button" variant="outline" size="sm" onClick={() => void copy(prompt, 'Prompt copied', 'Paste it into any assistant.')} data-testid="connect-copy-prompt">
                  <CopyIcon data-icon="inline-start" />
                  Copy
                </Button>
                {OPEN_IN.map((assistant) => (
                  <a
                    key={assistant.id}
                    href={assistant.href(prompt)}
                    target="_blank"
                    rel="noreferrer"
                    className={cn(buttonVariants({ variant: 'outline', size: 'sm' }))}
                    data-testid={`connect-open-${assistant.id}`}
                  >
                    {assistant.label}
                    <ArrowUpRightIcon data-icon="inline-end" />
                  </a>
                ))}
              </div>
            </CardContent>
          </Card>
        </div>
      </div>
    </Page>
  );
}
