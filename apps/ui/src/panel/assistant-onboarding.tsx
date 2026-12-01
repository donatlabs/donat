import { useEffect, useRef, useState, type ReactElement } from 'react';
import { CheckIcon, CopyIcon } from 'lucide-react';
import { Avatar, AvatarFallback, AvatarGroup } from '@/components/ui/avatar';
import { Button } from '@/components/ui/button';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { MCP_PATH } from '../data/mcp-client';
import { AssistantMark, ASSISTANT_MARKS } from './assistant-marks';
import { COPIED_FOR_MS } from './ids';
import { notify } from './notify';
import { PROTECTED_RESOURCE_PATH } from './settings-assistants';
import { usePublicDocument } from './settings-parts';
import { onboardPrompt } from './starter-prompts';

/**
 * "Onboard your agent" in the header, beside the role: one click copies the
 * sentence a person pastes into the assistant they already use (Claude,
 * ChatGPT, Gemini), which sends it to the onboarding instruction and names
 * this deployment's MCP address. An outline button with an avatar group of
 * the assistants' marks and the copy icon at its end, which turns into a
 * check (the copy button of `ids.tsx`). Below `sm` it keeps the marks and
 * the icon and drops the words.
 *
 * Drawn only where an assistant can sign in: the engine serves the document
 * an assistant's client reads first. Settings › Assistants keeps the longer
 * prompts and the per-client setup.
 */
export function OnboardYourAgent(): ReactElement | null {
  const resource = usePublicDocument<{ resource?: string }>(PROTECTED_RESOURCE_PATH);
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  if (resource.status !== 'ready') return null;
  const prompt = onboardPrompt(resource.data.resource || new URL(MCP_PATH, window.location.origin).href);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(prompt);
      setCopied(true);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(false), COPIED_FOR_MS);
      notify.success('Copied', 'Paste it into Claude, ChatGPT or any assistant.');
    } catch {
      notify.info('Copy this into your assistant', prompt);
    }
  };
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Button
            type="button"
            variant="outline"
            className="h-8 rounded-full pr-2.5 pl-1"
            aria-label={copied ? 'Copied' : 'Onboard your agent: copy a prompt for your assistant'}
            onClick={() => void copy()}
            data-testid="onboard-your-agent"
          />
        }
      >
        <AvatarGroup className="-space-x-1.5">
          {ASSISTANT_MARKS.map((mark) => (
            <Avatar key={mark.id} size="sm" data-testid={`onboard-mark-${mark.id}`}>
              <AvatarFallback className="bg-muted text-foreground">
                <AssistantMark path={mark.path} className="size-3.5" />
              </AvatarFallback>
            </Avatar>
          ))}
        </AvatarGroup>
        <span className="hidden sm:inline">Onboard your agent</span>
        {copied ? <CheckIcon data-icon="inline-end" /> : <CopyIcon data-icon="inline-end" className="text-muted-foreground" />}
        <span className="sr-only" aria-live="polite">
          {copied ? 'Copied' : ''}
        </span>
      </TooltipTrigger>
      <TooltipContent>Copies a prompt for Claude, ChatGPT or any assistant</TooltipContent>
    </Tooltip>
  );
}
