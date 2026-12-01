import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { ConnectYourAgent, families, useConnectedAssistants } from './connect-your-agent';
import { json, stubEngine, type Answer } from '../test-engine';

/**
 * Connect your agent: every client installs this deployment's own MCP
 * address, and the screen stands in for the overview only until one is
 * connected.
 */

const MCP = 'https://app.example.com/mcp';
const SERVED = {
  'GET /.well-known/oauth-protected-resource/mcp': () => json({ resource: MCP, authorization_servers: ['https://app.example.com'] }),
};

afterEach(() => {
  vi.unstubAllGlobals();
});

function Probe() {
  return <span data-testid="state">{useConnectedAssistants()}</span>;
}

function show(routes: Record<string, Answer>, node = <ConnectYourAgent />) {
  stubEngine(routes);
  render(
    <TooltipProvider>
      <MemoryRouter>{node}</MemoryRouter>
    </TooltipProvider>,
  );
}

describe('Connect your agent', () => {
  it('installs every client with this deployment’s address', () => {
    const clients = families(MCP).flatMap((family) => family.clients);
    expect(clients.map((client) => client.id)).toEqual(['claude', 'claude-code', 'chatgpt', 'codex', 'cursor', 'vscode']);
    for (const client of clients) {
      const install = client.install;
      const carried =
        install.kind === 'copy'
          ? install.text
          : install.copy?.text ?? decodeURIComponent(install.href) + atob(decodeURIComponent(install.href.split('config=')[1] ?? ''));
      expect(carried, client.id).toContain(MCP);
    }
  });

  it('copies Claude Code’s command and shows the address and the prompt', async () => {
    const writeText = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    show(SERVED);
    await waitFor(() => expect((screen.getByTestId('connect-mcp-url') as HTMLInputElement).value).toBe(MCP));
    expect(screen.getByTestId('connect-prompt').textContent).toContain(MCP);
    fireEvent.click(screen.getByTestId('connect-install-claude-code'));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(`claude mcp add --transport http donat ${MCP}`));
  });

  it('knows whether any assistant is connected, and says nothing where none can sign in', async () => {
    show({ ...SERVED, 'GET /auth/applications': () => json({ applications: [] }) }, <Probe />);
    await waitFor(() => expect(screen.getByTestId('state').textContent).toBe('none'));
  });

  it('is unknown where no assistant can sign in', async () => {
    const asked = vi.fn(() => json({ applications: [] }));
    show({ 'GET /auth/applications': asked }, <Probe />);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.getByTestId('state').textContent).toBe('unknown');
    expect(asked).not.toHaveBeenCalled();
  });
});
