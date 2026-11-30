import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, render, renderHook, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { MemoryRouter, useLocation } from 'react-router';
import { RefreshProvider, createRefreshBus, type RefreshBus } from './refresh';
import { useCursorPages } from './pager';
import { ALL_KEPT, EXACT, RANGES, RangeSelect, exactWindow, useTimeWindow, windowEnd, windowStart } from './time-window';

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

  /**
   * Regression: the end was rounded down, and the engine counts a call when
   * `started_at < to`, so a call made at 12:34:10 was missing from a screen
   * opened at 12:34:56, Refresh included.
   */
  it('holds a call made before the screen opened, in the same minute', () => {
    const opened = new Date('2026-11-30T12:34:56.789Z');
    const called = new Date('2026-11-30T12:34:10.000Z');
    const to = windowEnd(opened);
    expect(called.getTime()).toBeLessThan(new Date(to).getTime());
    expect(opened.getTime()).toBeLessThan(new Date(to).getTime());
    // A whole minute, so the same window is the same arguments within it.
    expect(to).toBe('2026-11-30T12:35:00.000Z');
    expect(windowEnd(new Date('2026-11-30T12:34:01Z'))).toBe(to);
  });

  it('ends strictly after a moment that falls on the minute', () => {
    expect(windowEnd(new Date('2026-11-30T12:34:00.000Z'))).toBe('2026-11-30T12:35:00.000Z');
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
    expect(result.current.to).toBe('2026-11-30T12:01:00.000Z');
    expect(result.current.args).toEqual({ from: '2026-11-23T12:01:00.000Z', to: '2026-11-30T12:01:00.000Z' });

    // Time passes; the window does not move under a person paging through it.
    vi.setSystemTime(new Date('2026-11-30T12:05:10Z'));
    expect(result.current.to).toBe('2026-11-30T12:01:00.000Z');

    act(() => result.current.setRange('24h'));
    expect(search()).toBe('?range=24h');
    expect(result.current.to).toBe('2026-11-30T12:06:00.000Z');
    expect(result.current.label).toBe('Last 24 hours');

    act(() => result.current.setRange(ALL_KEPT));
    expect(result.current.from).toBeUndefined();
    expect(result.current.args).toEqual({ to: '2026-11-30T12:06:00.000Z' });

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
    expect(result.current.to).toBe('2026-11-30T13:01:00.000Z');
  });

  it('keeps the page within the minute, and starts the list again once the end moves', () => {
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(new Date('2026-11-30T12:00:10Z'));
    const bus = createRefreshBus();
    const { Wrapper } = wrapper('/agent/calls', bus);
    const { result } = renderHook(
      () => {
        const time = useTimeWindow();
        // The key the Calls and Unanswered screens reset their cursor on.
        return { time, pages: useCursorPages(`all|${time.range}|${time.to}`) };
      },
      { wrapper: Wrapper },
    );
    act(() => result.current.pages.next('cursor-2'));
    expect(result.current.pages.after).toBe('cursor-2');

    // Refresh in the same minute asks the same window, already holding what came since.
    vi.setSystemTime(new Date('2026-11-30T12:00:50Z'));
    act(() => bus.refreshAll());
    expect(result.current.time.to).toBe('2026-11-30T12:01:00.000Z');
    expect(result.current.pages.after).toBe('cursor-2');

    // A later minute is another window: its first page, with no old cursor.
    vi.setSystemTime(new Date('2026-11-30T12:02:05Z'));
    act(() => bus.refreshAll());
    expect(result.current.time.to).toBe('2026-11-30T12:03:00.000Z');
    expect(result.current.pages.after).toBeUndefined();
    expect(result.current.pages.page).toBe(1);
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

describe('a window a link names exactly', () => {
  it('is two instants, the first before the second, and nothing else', () => {
    const at = (search: string) => exactWindow(new URLSearchParams(search));
    expect(at('from=2026-11-29T12:50:00Z&to=2026-11-29T13:01:00Z')).toEqual({
      from: '2026-11-29T12:50:00.000Z',
      to: '2026-11-29T13:01:00.000Z',
    });
    expect(at('from=2026-11-29T13:01:00Z&to=2026-11-29T12:50:00Z')).toBeUndefined();
    expect(at('from=yesterday&to=2026-11-29T12:50:00Z')).toBeUndefined();
    expect(at('from=2026-11-29T12:50:00Z')).toBeUndefined();
  });

  it('is asked as it is where a screen honours it, and a preset drops it', () => {
    let search = '';
    function Where() {
      search = useLocation().search;
      return null;
    }
    const wrapper = ({ children }: { children: ReactNode }) => (
      <MemoryRouter initialEntries={['/?range=30d&from=2026-11-29T12:50:00Z&to=2026-11-29T13:01:00Z&tool=x']}>
        {children}
        <Where />
      </MemoryRouter>
    );
    const honoured = renderHook(() => useTimeWindow({ exact: true }), { wrapper });
    expect(honoured.result.current.range).toBe(EXACT);
    expect(honoured.result.current.args).toEqual({ from: '2026-11-29T12:50:00.000Z', to: '2026-11-29T13:01:00.000Z' });
    act(() => honoured.result.current.setRange('24h'));
    expect(search).toBe('?range=24h&tool=x');
    expect(honoured.result.current.exact).toBeUndefined();

    // A screen that does not honour one asks its preset, as before.
    const ignored = renderHook(() => useTimeWindow(), { wrapper });
    expect(ignored.result.current.range).toBe('30d');
    expect(ignored.result.current.exact).toBeUndefined();
  });
});
