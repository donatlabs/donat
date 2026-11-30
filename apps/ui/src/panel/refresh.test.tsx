import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, renderHook, screen, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { callsOf, ok, renderAgent, stubMcp } from '../test-mcp';
import { useAgentTools, useToolCall } from './agent';
import { KnowledgeScreen } from './agent-knowledge';
import { RefreshProvider, createRefreshBus, useRefreshBus, useRefreshable, type RefreshBus } from './refresh';

/**
 * The header's Refresh reaches every screen: each loader registers, the
 * button calls them all and spins while any is loading, and a refresh keeps
 * what is shown until the new answer comes.
 */

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the refresh bus', () => {
  it('calls every registered loader, and forgets one that unmounts', () => {
    const bus = createRefreshBus();
    const first = vi.fn();
    const second = vi.fn();
    const wrapper = ({ children }: { children: ReactNode }) => <RefreshProvider bus={bus}>{children}</RefreshProvider>;
    renderHook(() => useRefreshable(first, false), { wrapper });
    const unmounted = renderHook(() => useRefreshable(second, false), { wrapper });
    act(() => bus.refreshAll());
    expect(first).toHaveBeenCalledOnce();
    expect(second).toHaveBeenCalledOnce();
    unmounted.unmount();
    act(() => bus.refreshAll());
    expect(first).toHaveBeenCalledTimes(2);
    expect(second).toHaveBeenCalledOnce();
  });

  it('is busy while any loader is', () => {
    const bus = createRefreshBus();
    const wrapper = ({ children }: { children: ReactNode }) => <RefreshProvider bus={bus}>{children}</RefreshProvider>;
    const loader = renderHook(({ busy }) => useRefreshable(() => {}, busy), { wrapper, initialProps: { busy: true } });
    const shell = renderHook(() => useRefreshBus(), { wrapper });
    expect(shell.result.current.busy).toBe(true);
    loader.rerender({ busy: false });
    expect(shell.result.current.busy).toBe(false);
  });

  it('does nothing outside a shell', () => {
    expect(() => renderHook(() => useRefreshable(() => {}, true))).not.toThrow();
    expect(renderHook(() => useRefreshBus()).result.current.busy).toBe(false);
  });
});

function within(bus: RefreshBus, ui: ReactNode) {
  return renderAgent(<RefreshProvider bus={bus}>{ui}</RefreshProvider>);
}

describe('useToolCall and useAgentTools on the bus', () => {
  it('asks a tool again on refresh, keeping the answer on screen meanwhile', async () => {
    // The second answer never comes: what the screen shows meanwhile is the point.
    let answer = 1;
    const { sent } = stubMcp({
      tools: ['get_instructions'],
      calls: { get_instructions: () => (answer === 2 ? 'pending' : ok({ instructions: `version ${answer}` })) },
    });
    function Probe() {
      const call = useToolCall<{ instructions: string }>('get_instructions', {});
      return (
        <p data-testid="probe">
          {call.status === 'ready' ? call.data.instructions : call.status}
          {call.refreshing ? ' (refreshing)' : ''}
        </p>
      );
    }
    const bus = createRefreshBus();
    within(bus, <Probe />);
    await waitFor(() => expect(screen.getByTestId('probe').textContent).toBe('version 1'));
    answer = 2;
    act(() => bus.refreshAll());
    await waitFor(() => expect(screen.getByTestId('probe').textContent).toBe('version 1 (refreshing)'));
    expect(bus.busy()).toBe(true);
    expect(callsOf(sent, 'get_instructions')).toHaveLength(2);
  });

  it('lists the tools again on refresh without emptying the screen, once for every hook', async () => {
    const { sent } = stubMcp({ tools: ['get_instructions'] });
    function Probe({ id }: { id: string }) {
      const tools = useAgentTools();
      return <p data-testid={id}>{tools.status}</p>;
    }
    const bus = createRefreshBus();
    within(
      bus,
      <>
        <Probe id="nav" />
        <Probe id="screen" />
      </>,
    );
    await waitFor(() => expect(screen.getByTestId('screen').textContent).toBe('ready'));
    const before = sent.filter((call) => call.method === 'tools/list').length;
    act(() => bus.refreshAll());
    expect(screen.getByTestId('screen').textContent).toBe('ready');
    await waitFor(() => expect(sent.filter((call) => call.method === 'tools/list').length).toBe(before + 1));
    await waitFor(() => expect(bus.busy()).toBe(false));
  });
});

describe('Knowledge', () => {
  it('has no Reload of its own: the header’s Refresh asks its tools again', async () => {
    const { sent } = stubMcp({
      tools: ['get_instructions'],
      calls: { get_instructions: () => ok({ instructions: '# Rules\n\n- Be kind.' }) },
    });
    const bus = createRefreshBus();
    within(bus, <KnowledgeScreen />);
    await waitFor(() => expect(callsOf(sent, 'get_instructions')).toHaveLength(1));
    expect(screen.queryByRole('button', { name: /reload/i })).toBeNull();
    act(() => bus.refreshAll());
    await waitFor(() => expect(callsOf(sent, 'get_instructions')).toHaveLength(2));
  });
});
