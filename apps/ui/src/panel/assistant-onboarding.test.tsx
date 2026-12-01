import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { OnboardYourAgent } from './assistant-onboarding';
import { GUIDE_URL } from './starter-prompts';
import { json, stubEngine, type Answer } from '../test-engine';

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
    const button = await screen.findByTestId('onboard-your-agent');
    expect(button.textContent).toContain('Onboard your agent');
    for (const id of ['claude', 'chatgpt', 'gemini']) expect(screen.getByTestId(`onboard-mark-${id}`)).toBeTruthy();
    fireEvent.click(button);
    await waitFor(() => expect(writeText).toHaveBeenCalledTimes(1));
    const prompt = (writeText.mock.calls[0] as unknown as [string])[0];
    expect(prompt).toContain(`Read ${GUIDE_URL} and follow it.`);
    expect(prompt).toContain('https://app.example.com/mcp');
    await waitFor(() => expect(button.querySelector('.lucide-check')).not.toBeNull());
  });

  it('is not drawn where no assistant can sign in', async () => {
    show({});
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByTestId('onboard-your-agent')).toBeNull();
  });
});
