import { afterEach, describe, expect, it, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import { MemoryRouter } from 'react-router';
import { TooltipProvider } from '@/components/ui/tooltip';
import { CLIENTS, SERVER_NAME } from './client-snippets';
import { AssistantsSettingsScreen } from './settings-assistants';
import { GUIDE_URL, OPEN_IN, STARTER_PROMPTS } from './starter-prompts';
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

  it('offers the prompts that send any assistant to the guide first, connected or not', async () => {
    for (const routes of [ON, {}]) {
      show(routes);
      const card = await screen.findByTestId('assistants-prompts');
      expect(card.textContent).toContain(GUIDE_URL);
      for (const prompt of STARTER_PROMPTS) {
        const block = within(card).getByTestId(`assistants-prompt-${prompt.id}`);
        expect(block.textContent).toBe(prompt.text);
        expect(prompt.text.startsWith(`Read ${GUIDE_URL} and follow it.`)).toBe(true);
        expect(within(card).getByTestId(`assistants-prompt-copy-${prompt.id}`)).toBeTruthy();
        for (const assistant of OPEN_IN) {
          const link = within(card).getByTestId(`assistants-prompt-open-${assistant.id}-${prompt.id}`) as HTMLAnchorElement;
          const opened = new globalThis.URL(link.href);
          expect(opened.searchParams.get('q')).toBe(prompt.text);
          expect(link.target).toBe('_blank');
        }
      }
      document.body.innerHTML = '';
    }
  });

  it('never asks an assistant to change the database: a schema change is proposed, not written', () => {
    for (const prompt of STARTER_PROMPTS) {
      expect(prompt.text).not.toMatch(/write (the )?migrations?\b/i);
      expect(prompt.text).toMatch(/Do not (change|write a migration)/);
    }
  });

  it('never puts an address, a key or a password into a prompt', () => {
    for (const prompt of STARTER_PROMPTS) {
      const withoutGuide = prompt.text.replaceAll(GUIDE_URL, '');
      expect(withoutGuide).not.toMatch(/https?:\/\//);
      expect(withoutGuide).not.toMatch(/Bearer|postgres(ql)?:\/\//i);
    }
  });

  it('says what went wrong when the engine cannot be read', async () => {
    show({ 'GET /.well-known/oauth-protected-resource/mcp': () => new Response('', { status: 500 }) });
    expect((await screen.findByRole('alert')).textContent).toContain('500');
  });
});

describe('the clients offered', () => {
  it('are the shared list the new-key dialog offers too, in its order', async () => {
    show(ON);
    const tabs = within(await screen.findByTestId('assistants-clients')).getAllByRole('tab');
    expect(tabs.map((tab) => tab.textContent)).toEqual(CLIENTS.map((client) => client.label));
  });
});
