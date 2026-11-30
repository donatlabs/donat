import { afterEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { SidebarMenu, SidebarProvider } from '@/components/ui/sidebar';
import { TooltipProvider } from '@/components/ui/tooltip';
import { AssistantOnboardingItem } from './assistant-onboarding';
import { json, stubEngine, type Answer } from '../test-engine';

/**
 * The sidebar's assistant step: shown until the person's assistant has made
 * its first request, and never where no assistant can sign in.
 */

const SERVED = {
  'GET /.well-known/oauth-protected-resource/mcp': () =>
    json({ resource: 'https://app.example.com/mcp', authorization_servers: ['https://app.example.com'] }),
};

function show(routes: Record<string, Answer>) {
  stubEngine(routes);
  render(
    <TooltipProvider>
      <MemoryRouter>
        <SidebarProvider>
          <SidebarMenu>
            <AssistantOnboardingItem />
          </SidebarMenu>
        </SidebarProvider>
      </MemoryRouter>
    </TooltipProvider>,
  );
}

const application = (lastUsedAt: string | null) => ({
  id: 'a1',
  client_name: 'Claude',
  redirect_address: 'https://claude.ai',
  connected_at: '2026-11-30T10:00:00Z',
  last_used_at: lastUsedAt,
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the assistant step in the sidebar', () => {
  it('asks the person to connect an assistant when none is connected', async () => {
    show({ ...SERVED, 'GET /auth/applications': () => json({ applications: [] }) });
    const link = await screen.findByTestId('assistant-onboarding-connect');
    expect(link.textContent).toBe('Connect your AI assistant');
    expect(link.getAttribute('href')).toBe('/settings/assistants');
  });

  it('asks for a first question when one is connected and has asked nothing', async () => {
    show({ ...SERVED, 'GET /auth/applications': () => json({ applications: [application(null)] }) });
    const link = await screen.findByTestId('assistant-onboarding-try');
    expect(link.getAttribute('href')).toBe('/settings/assistants#prompts');
  });

  it('is gone once an assistant has made a request', async () => {
    const answered = vi.fn(() => json({ applications: [application('2026-11-30T11:00:00Z')] }));
    show({ ...SERVED, 'GET /auth/applications': answered });
    await waitFor(() => expect(answered).toHaveBeenCalled());
    expect(screen.queryByTestId(/assistant-onboarding/)).toBeNull();
  });

  it('offers nothing where no assistant can sign in, and does not ask for applications', async () => {
    const asked = vi.fn(() => json({ applications: [] }));
    show({ 'GET /auth/applications': asked });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByTestId(/assistant-onboarding/)).toBeNull();
    expect(asked).not.toHaveBeenCalled();
  });
});
