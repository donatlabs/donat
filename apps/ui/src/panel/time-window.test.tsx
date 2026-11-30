import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render, renderHook, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { MemoryRouter, useLocation } from 'react-router';
import { RefreshProvider, createRefreshBus, type RefreshBus } from './refresh';
import { ALL_KEPT, RANGES, RangeSelect, minuteNow, useTimeWindow, windowStart } from './time-window';

afterEach(() => {
  vi.useRealTimers();
});

describe('windowStart', () => {
  it('counts back from the pinned end, and is open for everything kept', () => {
    const to = '2026-11-30T12:00:00.000Z';
    expect(windowStart('24h', to)).toBe('2026-11-29T12:00:00.000Z');
    expect(windowStart('7d', to)).toBe('2026-11-23T12:00:00.000Z');
    expect(windowStart(ALL_KEPT, to)).toBeUndefined();
    expect(windowStart('nonsense', to)).toBeUndefined();
  });

  it('offers one preset list: 24 hours to everything kept', () => {
    expect(RANGES.map((range) => range.value)).toEqual(['24h', '7d', '30d', '90d', ALL_KEPT]);
  });

  it('rounds now down to the minute', () => {
    expect(minuteNow(new Date('2026-11-30T12:34:56.789Z'))).toBe('2026-11-30T12:34:00.000Z');
  });
});

function wrapper(path: string, bus?: RefreshBus) {
  let search = '';
  function Spy() {
    search = useLocation().search;
    return null;
  }
  const Wrapper = ({ children }: { children: ReactNode }) => (
    <RefreshProvider bus={bus}>
      <MemoryRouter initialEntries={[path]}>
        {children}
        <Spy />
      </MemoryRouter>
    </RefreshProvider>
  );
  return { Wrapper, search: () => search };
}

describe('useTimeWindow', () => {
  it('reads its range from the URL, and falls back on one it does not offer', () => {
    const fromUrl = wrapper('/agent/calls?range=30d');
    expect(renderHook(() => useTimeWindow(), { wrapper: fromUrl.Wrapper }).result.current.range).toBe('30d');
    const bad = wrapper('/agent/calls?range=2y');
    expect(renderHook(() => useTimeWindow({ defaultRange: '30d' }), { wrapper: bad.Wrapper }).result.current.range).toBe('30d');
  });

  it('pins the end when a range is chosen, and keeps the choice in the URL', () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-11-30T12:00:30Z'));
    const { Wrapper, search } = wrapper('/agent/calls');
    const { result } = renderHook(() => useTimeWindow(), { wrapper: Wrapper });
    expect(result.current.to).toBe('2026-11-30T12:00:00.000Z');
    expect(result.current.args).toEqual({ from: '2026-11-23T12:00:00.000Z', to: '2026-11-30T12:00:00.000Z' });

    // Time passes; the window does not move under a person paging through it.
    vi.setSystemTime(new Date('2026-11-30T12:05:10Z'));
    expect(result.current.to).toBe('2026-11-30T12:00:00.000Z');

    act(() => result.current.setRange('24h'));
    expect(search()).toBe('?range=24h');
    expect(result.current.to).toBe('2026-11-30T12:05:00.000Z');
    expect(result.current.label).toBe('Last 24 hours');

    act(() => result.current.setRange(ALL_KEPT));
    expect(result.current.from).toBeUndefined();
    expect(result.current.args).toEqual({ to: '2026-11-30T12:05:00.000Z' });

    // The default range is not written into the URL.
    act(() => result.current.setRange('7d'));
    expect(search()).toBe('');
  });

  it('moves its end to now when the header refreshes', () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-11-30T12:00:00Z'));
    const bus = createRefreshBus();
    const { Wrapper } = wrapper('/agent/calls', bus);
    const { result } = renderHook(() => useTimeWindow(), { wrapper: Wrapper });
    vi.setSystemTime(new Date('2026-11-30T13:00:00Z'));
    act(() => bus.refreshAll());
    expect(result.current.to).toBe('2026-11-30T13:00:00.000Z');
  });
});

describe('RangeSelect', () => {
  it('is workspace-2’s period select, with a calendar', () => {
    render(<RangeSelect value="7d" onChange={() => {}} testId="range" />);
    const trigger = screen.getByTestId('range');
    expect(trigger.querySelector('svg')?.getAttribute('class')).toContain('lucide-calendar');
    expect(trigger.textContent).toContain('Last 7 days');
  });
});
