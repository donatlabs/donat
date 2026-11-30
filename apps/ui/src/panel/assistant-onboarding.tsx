import { useEffect, useState, type ReactElement } from 'react';
import { Link } from 'react-router';
import { SparklesIcon } from 'lucide-react';
import { SidebarMenuButton, SidebarMenuItem } from '@/components/ui/sidebar';
import { listApplications } from '@/auth/account-api';
import { PROTECTED_RESOURCE_PATH } from './settings-assistants';
import { usePublicDocument } from './settings-parts';

/**
 * Where a person stands with an assistant, until it has asked anything:
 * - `connect`: none is connected;
 * - `try`: one is connected and has not made a request yet;
 * - `null`: one has made a request, the deployment lets no assistant sign in,
 *   or the engine could not say. Nothing is offered then.
 *
 * Read from what the engine already keeps: whether it serves the document
 * an assistant's client reads first, and the person's own connected
 * applications with when each was last used.
 */
export type AssistantStep = 'connect' | 'try' | null;

export function useAssistantStep(): AssistantStep {
  const resource = usePublicDocument<unknown>(PROTECTED_RESOURCE_PATH);
  const [step, setStep] = useState<AssistantStep>(null);
  const served = resource.status === 'ready';
  useEffect(() => {
    if (!served) {
      setStep(null);
      return;
    }
    let live = true;
    listApplications()
      .then((applications) => {
        if (!live) return;
        if (applications.length === 0) setStep('connect');
        else setStep(applications.some((application) => application.lastUsedAt) ? null : 'try');
      })
      .catch(() => live && setStep(null));
    return () => {
      live = false;
    };
  }, [served]);
  return step;
}

const WORDS: Record<Exclude<AssistantStep, null>, { label: string; to: string }> = {
  connect: { label: 'Connect your AI assistant', to: '/settings/assistants' },
  try: { label: 'Ask your assistant something', to: '/settings/assistants#prompts' },
};

/**
 * The one sidebar entry that stands out (the sidebar's outline button) until
 * the person's assistant has made its first request; then it is gone.
 */
export function AssistantOnboardingItem(): ReactElement | null {
  const step = useAssistantStep();
  if (!step) return null;
  const { label, to } = WORDS[step];
  return (
    <SidebarMenuItem>
      <SidebarMenuButton variant="outline" tooltip={label} render={<Link to={to} />} data-testid={`assistant-onboarding-${step}`}>
        <SparklesIcon />
        <span>{label}</span>
      </SidebarMenuButton>
    </SidebarMenuItem>
  );
}
