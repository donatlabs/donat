import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import type { ReactNode } from 'react';
import { MemoryRouter, Route, Routes, useLocation, useNavigate } from 'react-router';
import { ScrollTextIcon } from 'lucide-react';
import { FactList, Inspector, InspectorLayout, useInspectorItem } from './inspector';

/** agent-8's inspector: a w-80 panel on a large screen, a bottom sheet on a small one, the open item in the URL. */

function screenWidth(large: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: large,
    media: query,
    onchange: null,
    addListener: () => {},
    removeListener: () => {},
    addEventListener: () => {},
    removeEventListener: () => {},
    dispatchEvent: () => false,
  }));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('useInspectorItem', () => {
  it('keeps the open item in the URL, so Back closes it', () => {
    let location = '';
    let back: () => void = () => {};
    function Spy() {
      const at = useLocation();
      const navigate = useNavigate();
      location = `${at.pathname}${at.search}`;
      back = () => navigate(-1);
      return null;
    }
    const wrapper = ({ children }: { children: ReactNode }) => (
      <MemoryRouter initialEntries={['/agent/calls?range=30d']}>
        <Routes>
          <Route
            path="*"
            element={
              <>
                {children}
                <Spy />
              </>
            }
          />
        </Routes>
      </MemoryRouter>
    );
    const { result } = renderHook(() => useInspectorItem('call'), { wrapper });
    expect(result.current.item).toBeNull();
    act(() => result.current.open('c-42'));
    expect(result.current.item).toBe('c-42');
    expect(location).toBe('/agent/calls?range=30d&call=c-42');
    act(() => back());
    expect(result.current.item).toBeNull();
    act(() => result.current.open('c-43'));
    act(() => result.current.close());
    expect(location).toBe('/agent/calls?range=30d');
  });
});

const body = <FactList facts={[{ label: 'Request id', value: 'req-1' }, { label: 'Duration', value: '12 ms' }]} />;

describe('Inspector', () => {
  it('on a large screen is a w-80 panel beside the list, with a close button', () => {
    screenWidth(true);
    const onClose = vi.fn();
    render(
      <InspectorLayout
        inspector={
          <Inspector open onClose={onClose} title="query_orders" description="Answered" icon={ScrollTextIcon} testId="inspector">
            {body}
          </Inspector>
        }
      >
        <p>the list</p>
      </InspectorLayout>,
    );
    const panel = screen.getByTestId('inspector');
    expect(panel.tagName).toBe('ASIDE');
    expect(panel.className).toContain('w-80');
    expect(screen.getByRole('heading', { level: 2, name: 'query_orders' })).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it('on a small screen is a bottom sheet', () => {
    screenWidth(false);
    render(
      <Inspector open onClose={() => {}} title="query_orders" testId="inspector">
        {body}
      </Inspector>,
    );
    const sheet = screen.getByTestId('inspector');
    expect(sheet.getAttribute('data-side')).toBe('bottom');
    expect(screen.getByRole('dialog')).toBeTruthy();
  });

  it('draws nothing while no item is open', () => {
    screenWidth(true);
    render(
      <Inspector open={false} onClose={() => {}} title="x" testId="inspector">
        {body}
      </Inspector>,
    );
    expect(screen.queryByTestId('inspector')).toBeNull();
  });
});

describe('FactList', () => {
  it('is a description list, a label above each value', () => {
    render(body);
    const terms = screen.getAllByRole('term').map((term) => term.textContent);
    expect(terms).toEqual(['Request id', 'Duration']);
    expect(screen.getAllByRole('definition')[0]!.textContent).toBe('req-1');
  });
});
