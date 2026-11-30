import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { AssistantsSettingsScreen, SERVER_NAME, snippets } from './settings-assistants';
import { json, stubEngine, type Answer } from '../test-engine';

/**
 * The Assistants settings screen: the MCP address and a ready-to-paste
 * setup per client, read from the protected-resource metadata an assistant's
 * client reads first. Not served, no assistant can sign in, and the screen
 * offers no snippet that would not work.
 */

const URL = 'https://app.example.com/mcp';

function show(routes: Record<string, Answer>, path = '/settings/assistants') {
  stubEngine(routes);
  render(
    <TooltipProvider>
      <MemoryRouter initialEntries={[path]}>
        <AssistantsSettingsScreen />
      </MemoryRouter>
    </TooltipProvider>,
  );
}

const ON = {
  'GET /.well-known/oauth-protected-resource/mcp': () =>
    json({ resource: URL, authorization_servers: ['https://app.example.com'] }),
};

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('AssistantsSettingsScreen', () => {
  it('gives the MCP address the deployment names, to copy whole', async () => {
    show(ON);
    expect(screen.getByRole('heading', { level: 1 }).textContent).toBe('Assistants');
    const field = (await screen.findByTestId('assistants-url')) as HTMLInputElement;
    expect(field.value).toBe(URL);
    expect(field.readOnly).toBe(true);
    expect(screen.getByRole('button', { name: 'Copy the MCP address' })).toBeTruthy();
    const card = screen.getByTestId('assistants-endpoint');
    expect(within(card).getByText('On')).toBeTruthy();
    expect(within(card).getByTestId('declared-in').textContent).toContain('mcp.yaml');
  });

  it('opens on Claude Code, and switches client by tab, kept in the address', async () => {
    show(ON);
    const steps = await screen.findByTestId('assistants-steps-claude-code');
    expect(steps.textContent).toContain(`claude mcp add --transport http ${SERVER_NAME} ${URL}`);
    expect(within(steps).getAllByTestId('setup-step')).toHaveLength(2);

    fireEvent.click(within(screen.getByTestId('assistants-clients')).getByRole('tab', { name: 'Cursor' }));
    const cursor = await screen.findByTestId('assistants-steps-cursor');
    expect(JSON.parse(within(cursor).getByText(/mcpServers/).textContent!)).toEqual({ mcpServers: { [SERVER_NAME]: { url: URL } } });
  });

  it('opens on the client the address names', async () => {
    show(ON, '/settings/assistants?client=claude-desktop');
    const desktop = await screen.findByTestId('assistants-steps-claude-desktop');
    expect(desktop.textContent).toContain('claude_desktop_config.json');
    expect(desktop.textContent).toContain('mcp-remote');
  });

  it('tells any other client the address and where it finds how to sign in', async () => {
    show(ON, '/settings/assistants?client=other');
    const other = await screen.findByTestId('assistants-steps-other');
    expect((within(other).getByLabelText('MCP address') as HTMLInputElement).value).toBe(URL);
    expect(within(other).getByTestId('assistants-discovery').textContent).toBe(
      'https://app.example.com/.well-known/oauth-protected-resource/mcp',
    );
  });

  it('sends the person to their account for the assistants they connected', async () => {
    show(ON);
    expect((await screen.findByTestId('assistants-applications')).getAttribute('href')).toBe('/account#applications');
  });

  it('says no assistant can sign in, and offers no snippet, where the document is not served', async () => {
    show({});
    expect((await screen.findByTestId('assistants-off')).textContent).toContain('No assistant can sign in');
    expect(within(screen.getByTestId('assistants-endpoint')).getByText('Off')).toBeTruthy();
    expect(screen.queryByTestId('assistants-setup')).toBeNull();
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('says what went wrong when the engine cannot be read', async () => {
    show({ 'GET /.well-known/oauth-protected-resource/mcp': () => new Response('', { status: 500 }) });
    expect((await screen.findByRole('alert')).textContent).toContain('500');
  });
});

describe('snippets', () => {
  it('are valid JSON where they are JSON, naming the address once', () => {
    const code = snippets(URL);
    expect(JSON.parse(code.claudeDesktop)).toEqual({
      mcpServers: { [SERVER_NAME]: { command: 'npx', args: ['-y', 'mcp-remote', URL] } },
    });
    expect(JSON.parse(code.cursor)).toEqual({ mcpServers: { [SERVER_NAME]: { url: URL } } });
    expect(code.claudeCode).toBe(`claude mcp add --transport http ${SERVER_NAME} ${URL}`);
  });
});
