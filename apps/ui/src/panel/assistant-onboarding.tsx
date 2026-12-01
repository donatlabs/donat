import { useEffect, useRef, useState, type ReactElement } from 'react';
import { Link } from 'react-router';
import { CheckIcon, CopyIcon, ExternalLinkIcon, Settings2Icon, SquareTerminalIcon } from 'lucide-react';
import { Avatar, AvatarFallback, AvatarGroup } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { MCP_PATH } from '../data/mcp-client';
import { useAgentTools } from './agent';
import { AssistantMark, ASSISTANT_MARKS } from './assistant-marks';
import { clientSnippets } from './client-snippets';
import { COPIED_FOR_MS } from './ids';
import { notify } from './notify';
import { PROTECTED_RESOURCE_PATH } from './settings-assistants';
import { usePublicDocument } from './settings-parts';
import { OPEN_IN, onboardPrompt } from './starter-prompts';

const MARK = Object.fromEntries(ASSISTANT_MARKS.map((mark) => [mark.id, mark.path])) as Record<
  (typeof ASSISTANT_MARKS)[number]['id'],
  string
>;

/** Copy `text`; on a page with no clipboard, show it to copy by hand. */
async function copyText(text: string, done: string, hint: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    notify.success(done, hint);
    return true;
  } catch {
    notify.info('Copy this', text);
    return false;
  }
}

/**
 * "Onboard your agent" in the header, beside the role — the button group
 * Vercel puts beside its search: the assistants' marks and the words open a
 * menu (dropdown-menu), the icon at the end copies.
 *
 * The prompt sends the person's own assistant to the onboarding instruction
 * and names this deployment's MCP address. The menu:
 * - opens it already typed in Claude or ChatGPT (`?q=`), or copies it for
 *   any other (Gemini, a company's own);
 * - connects a client to this deployment instead: Claude Code's command is
 *   copied from here; every other client is installed from Connect your
 *   agent (/agent/connect).
 *
 * Below `sm` the trigger keeps one mark and drops the words, so the header
 * keeps room for the breadcrumbs, the role and Refresh. Drawn only where an
 * assistant can sign in: the engine serves the document an assistant's
 * client reads first.
 */
export function OnboardYourAgent(): ReactElement | null {
  const resource = usePublicDocument<{ resource?: string }>(PROTECTED_RESOURCE_PATH);
  const tools = useAgentTools();
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  // Only where an assistant can sign in, and for a role it would be given
  // something as: an assistant connected to nothing is no start.
  if (resource.status !== 'ready' || tools.status !== 'ready' || tools.tools.size === 0) return null;
  const mcp = resource.data.resource || new URL(MCP_PATH, window.location.origin).href;
  const prompt = onboardPrompt(mcp);
  const claudeCode = clientSnippets({ mode: 'sign-in', mcp }).find((snippet) => snippet.id === 'claude-code')!;
  const copyPrompt = async () => {
    if (!(await copyText(prompt, 'Prompt copied', 'Paste it into Claude, ChatGPT or any assistant.'))) return;
    setCopied(true);
    clearTimeout(timer.current);
    timer.current = setTimeout(() => setCopied(false), COPIED_FOR_MS);
  };
  return (
    <ButtonGroup aria-label="Onboard your agent" data-testid="onboard-your-agent">
      <DropdownMenu>
        <DropdownMenuTrigger
          render={
            <Button
              type="button"
              variant="outline"
              className="h-8 rounded-l-full pl-1"
              aria-label="Onboard your agent"
              data-testid="onboard-your-agent-menu"
            />
          }
        >
          <AvatarGroup className="-space-x-1.5 max-sm:[&>*:not(:first-child)]:hidden">
            {ASSISTANT_MARKS.map((mark) => (
              <Avatar key={mark.id} size="sm" data-testid={`onboard-mark-${mark.id}`}>
                <AvatarFallback className="bg-muted text-foreground">
                  <AssistantMark path={mark.path} className="size-3.5" />
                </AvatarFallback>
              </Avatar>
            ))}
          </AvatarGroup>
          <span className="hidden sm:inline">Onboard your agent</span>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" className="w-72" data-testid="onboard-your-agent-items">
          <DropdownMenuGroup>
            <DropdownMenuLabel>Start it with a prompt</DropdownMenuLabel>
            {OPEN_IN.map((assistant) => (
              <DropdownMenuItem
                key={assistant.id}
                render={<a href={assistant.href(prompt)} target="_blank" rel="noreferrer" />}
                data-testid={`onboard-open-${assistant.id}`}
              >
                <AssistantMark path={MARK[assistant.id]} className="size-4" />
                {assistant.label}
                <ExternalLinkIcon className="ml-auto text-muted-foreground" />
              </DropdownMenuItem>
            ))}
            <DropdownMenuItem onClick={() => void copyPrompt()} data-testid="onboard-copy-prompt-item">
              <CopyIcon />
              Copy the prompt for any assistant
            </DropdownMenuItem>
          </DropdownMenuGroup>
          <DropdownMenuSeparator />
          <DropdownMenuGroup>
            <DropdownMenuLabel>Or connect it to this deployment</DropdownMenuLabel>
            <DropdownMenuItem
              onClick={() =>
                void copyText(claudeCode.text, 'Command copied', 'Run it in a terminal, then /mcp in Claude Code to sign in.')
              }
              data-testid="onboard-claude-code"
            >
              <SquareTerminalIcon />
              Claude Code: copy the command
            </DropdownMenuItem>
            <DropdownMenuItem render={<Link to="/agent/connect" />} data-testid="onboard-all-clients">
              <Settings2Icon />
              ChatGPT, Codex, Cursor, VS Code…
            </DropdownMenuItem>
          </DropdownMenuGroup>
        </DropdownMenuContent>
      </DropdownMenu>
      <Tooltip>
        <TooltipTrigger
          render={
            <Button
              type="button"
              variant="outline"
              size="icon"
              className="rounded-r-full"
              aria-label="Copy the prompt"
              onClick={() => void copyPrompt()}
              data-testid="onboard-copy-prompt"
            />
          }
        >
          {copied ? <CheckIcon /> : <CopyIcon className="text-muted-foreground" />}
        </TooltipTrigger>
        <TooltipContent>Copy the prompt</TooltipContent>
      </Tooltip>
    </ButtonGroup>
  );
}
