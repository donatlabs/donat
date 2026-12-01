import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { OnboardYourAgent } from './assistant-onboarding';
import { GUIDE_URL } from './starter-prompts';
import { json, stubEngine, type Answer } from '../test-engine';

// The role's agent tools: the button is drawn only for a role given some.
const agentTools = vi.hoisted(() => ({ value: new Set<string>(['call_totals']) }));
vi.mock('./agent', () => ({
  useAgentTools: () => ({ status: 'ready', tools: agentTools.value, retry: () => {} }),
}));

/**
 * The header's "Onboard your agent": one click copies a prompt that sends the
 * person's assistant to the onboarding instruction and names this
 * deployment's MCP address; it is not drawn where no assistant can sign in.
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
        <OnboardYourAgent />
      </MemoryRouter>
    </TooltipProvider>,
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('Onboard your agent', () => {
  it('copies the onboarding prompt with this deployment’s MCP address, and shows the assistants it is for', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    show(SERVED);
    const group = await screen.findByTestId('onboard-your-agent');
    expect(group.textContent).toContain('Onboard your agent');
    for (const id of ['claude', 'chatgpt', 'gemini']) expect(screen.getByTestId(`onboard-mark-${id}`)).toBeTruthy();
    fireEvent.click(screen.getByTestId('onboard-copy-prompt'));
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    const prompt = (writeText.mock.calls[0] as unknown as [string])[0];
    expect(prompt).toContain(`Read ${GUIDE_URL} and follow it.`);
    expect(prompt).toContain('https://app.example.com/mcp');
    await waitFor(() => expect(screen.getByTestId('onboard-copy-prompt').querySelector('.lucide-check')).not.toBeNull());
  });

  it('opens a menu: the prompt already typed in Claude and ChatGPT, Claude Code’s command, and every other client', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    show(SERVED);
    fireEvent.click(await screen.findByTestId('onboard-your-agent-menu'));
    const claude = await screen.findByTestId('onboard-open-claude');
    const href = claude.getAttribute('href') ?? '';
    expect(href.startsWith('https://claude.ai/new?q=')).toBe(true);
    expect(decodeURIComponent(href.split('?q=')[1])).toContain('https://app.example.com/mcp');
    expect(screen.getByTestId('onboard-open-chatgpt').getAttribute('href')).toMatch(/^https:\/\/chatgpt\.com\/\?q=/);
    expect(screen.getByTestId('onboard-all-clients').getAttribute('href')).toBe('/agent/connect');
    fireEvent.click(screen.getByTestId('onboard-claude-code'));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith('claude mcp add --transport http donat https://app.example.com/mcp'));
  });

  it('is not drawn for a role given no agent tools', async () => {
    agentTools.value = new Set();
    show(SERVED);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByTestId('onboard-your-agent')).toBeNull();
    agentTools.value = new Set(['call_totals']);
  });

  it('is not drawn where no assistant can sign in', async () => {
    show({});
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByTestId('onboard-your-agent')).toBeNull();
  });
});
