import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, fireEvent, render, renderHook, screen, within } from '@testing-library/react';
import { useState, type ReactNode } from 'react';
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

  /**
   * Regression: with a call open the Calls page grew to 1408 px at 1280 —
   * the list's `min-w-0` in a flex row still handed its table's whole width
   * up as the row's minimum. A `minmax(0, 1fr)` grid track asks for none.
   */
  it('on a large screen gives the list a track that asks the page for no width of its own', () => {
    screenWidth(true);
    render(
      <InspectorLayout
        inspector={
          <Inspector open onClose={() => {}} title="query_orders" testId="inspector">
            {body}
          </Inspector>
        }
      >
        <p>the list</p>
      </InspectorLayout>,
    );
    const layout = screen.getByTestId('inspector-layout');
    expect(layout.className).toContain('grid');
    expect(layout.className).toContain('grid-cols-[minmax(0,1fr)_20rem]');
    expect(layout.className).not.toMatch(/(^|\s)flex(\s|$)/);
    expect((layout.firstElementChild as HTMLElement).className).toContain('min-w-0');
    expect(screen.getByTestId('inspector').className).toContain('w-80');
  });

  it('keeps one track for the list while nothing is open, or on a small screen', () => {
    screenWidth(false);
    render(
      <InspectorLayout
        inspector={
          <Inspector open onClose={() => {}} title="query_orders">
            {body}
          </Inspector>
        }
      >
        <p>the list</p>
      </InspectorLayout>,
    );
    expect(screen.getByTestId('inspector-layout').className).toContain('grid-cols-[minmax(0,1fr)]');
    expect(screen.getByTestId('inspector-layout').className).not.toContain('20rem');
  });

  it('on a large screen takes focus when it opens, closes on Escape, and gives focus back to the row', () => {
    screenWidth(true);
    function Screen() {
      const [open, setOpen] = useState(false);
      return (
        <InspectorLayout
          inspector={
            open ? (
              <Inspector open onClose={() => setOpen(false)} title="query_orders" testId="inspector">
                {body}
              </Inspector>
            ) : null
          }
        >
          <button type="button" onClick={() => setOpen(true)}>
            the row
          </button>
          <button type="button">elsewhere</button>
        </InspectorLayout>
      );
    }
    render(<Screen />);
    const row = screen.getByRole('button', { name: 'the row' });
    row.focus();
    fireEvent.click(row);

    const panel = screen.getByTestId('inspector');
    expect(document.activeElement).toBe(panel);
    // Named by its title, for whoever lands in it.
    expect(screen.getByRole('complementary', { name: 'query_orders' })).toBe(panel);

    fireEvent.keyDown(panel, { key: 'Escape' });
    expect(screen.queryByTestId('inspector')).toBeNull();
    expect(document.activeElement).toBe(row);

    // Closed with its own button, focus goes back to the row too.
    fireEvent.click(row);
    fireEvent.click(within(screen.getByTestId('inspector')).getByRole('button', { name: 'Close' }));
    expect(document.activeElement).toBe(row);
  });

  it('leaves focus where the person moved it when the panel closes', () => {
    screenWidth(true);
    function Screen() {
      const [open, setOpen] = useState(true);
      return (
        <InspectorLayout
          inspector={
            open ? (
              <Inspector open onClose={() => setOpen(false)} title="query_orders" testId="inspector">
                {body}
              </Inspector>
            ) : null
          }
        >
          <button type="button" onClick={() => setOpen(false)}>
            elsewhere
          </button>
        </InspectorLayout>
      );
    }
    render(<Screen />);
    const elsewhere = screen.getByRole('button', { name: 'elsewhere' });
    elsewhere.focus();
    fireEvent.click(elsewhere);
    expect(screen.queryByTestId('inspector')).toBeNull();
    expect(document.activeElement).toBe(elsewhere);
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
