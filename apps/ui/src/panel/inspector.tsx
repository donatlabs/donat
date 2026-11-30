import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useSyncExternalStore,
  type KeyboardEvent,
  type ReactElement,
  type ReactNode,
} from 'react';
import { useSearchParams } from 'react-router';
import { XIcon, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Sheet, SheetContent, SheetDescription, SheetHeader, SheetTitle } from '@/components/ui/sheet';
import { cn } from '@/lib/utils';

/**
 * The detail of one row, beside the list: agent-8's inspector. From `lg` up
 * a `w-80` panel to the right of the list, with a ruled head (an icon chip,
 * the title, a muted line, a close button) over a scrolling body; below `lg`
 * the same body in a bottom Sheet.
 *
 * Inside a page's centred column the panel is a bordered card that stays in
 * view as the list scrolls, rather than agent-8's rail at the window's edge.
 *
 * Which row is open is in the URL (`?item=<id>`, pushed to history), so Back
 * closes it, a reload keeps it, and a link can point at one call.
 */

const LARGE = '(min-width: 1024px)';

function subscribeLarge(onChange: () => void): () => void {
  const query = window.matchMedia(LARGE);
  query.addEventListener('change', onChange);
  return () => query.removeEventListener('change', onChange);
}

/** Whether the screen is at least `lg` wide: the panel beside the list, not a sheet. */
export function useLargeScreen(): boolean {
  return useSyncExternalStore(
    subscribeLarge,
    () => window.matchMedia(LARGE).matches,
    () => true,
  );
}

/**
 * The open item, kept in the URL under `param`. `open` pushes a history entry
 * (Back closes it); `close` removes the parameter.
 */
export function useInspectorItem(param = 'item'): {
  item: string | null;
  open: (id: string) => void;
  close: () => void;
} {
  const [search, setSearch] = useSearchParams();
  const item = search.get(param);
  const open = useCallback(
    (id: string) =>
      setSearch((current) => {
        const next = new URLSearchParams(current);
        next.set(param, id);
        return next;
      }),
    [param, setSearch],
  );
  const close = useCallback(
    () =>
      setSearch((current) => {
        const next = new URLSearchParams(current);
        next.delete(param);
        return next;
      }),
    [param, setSearch],
  );
  return { item, open, close };
}

/**
 * While an item is open, `j` opens the next of `ids` and `k` the previous one
 * — the request drawer's keys in the reference queue (spec X3), so a journal
 * or an inbox is read one item after another without the mouse. `ids` is the
 * order the list shows, less whatever may no longer be opened (a call just
 * decided). Nothing happens at either end, with a modifier held, while a
 * field, a menu or a confirmation has the keyboard, or when nothing is open.
 */
export function useStepThrough(ids: readonly string[], openId: string | null, open: (id: string) => void): void {
  const order = ids.join('\n');
  useEffect(() => {
    if (!openId) return;
    const list = order ? order.split('\n') : [];
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey) return;
      if (event.key !== 'j' && event.key !== 'k') return;
      const target = event.target as HTMLElement | null;
      if (
        target?.closest?.(
          'input, textarea, select, [contenteditable="true"], [role="listbox"], [role="menu"], [data-slot="dialog-content"], [data-slot="alert-dialog-content"]',
        )
      ) {
        return;
      }
      const index = list.indexOf(openId);
      const next = index < 0 ? undefined : list[index + (event.key === 'j' ? 1 : -1)];
      if (!next) return;
      event.preventDefault();
      open(next);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [openId, order, open]);
}

/**
 * The list and, beside it from `lg` up, the open item's inspector. Put the
 * {@link Inspector} in `inspector`; nothing is drawn beside the list while it
 * is `null`.
 *
 * A grid, not a flex row: the list's track is `minmax(0, 1fr)`, so however
 * wide the table inside would like to be, the list asks the page for no
 * width of its own and the table scrolls in its frame. In a flex row the
 * list's `min-w-0` lets it shrink but still hands its table's whole width
 * up as the row's minimum — with the `w-80` panel beside it, the page grew
 * past the window (the Calls inspector at 1280 px).
 */
export function InspectorLayout({ children, inspector }: { children: ReactNode; inspector: ReactNode }): ReactElement {
  const large = useLargeScreen();
  const beside = large && inspector !== null && inspector !== undefined && inspector !== false;
  return (
    <div
      className={cn(
        'grid min-w-0 items-start gap-6',
        beside ? 'grid-cols-[minmax(0,1fr)_20rem]' : 'grid-cols-[minmax(0,1fr)]',
      )}
      data-testid="inspector-layout"
    >
      <div className="flex min-w-0 flex-col gap-4">{children}</div>
      {inspector}
    </div>
  );
}

/**
 * One item's detail: a side panel on a large screen, a bottom sheet on a
 * small one. `footer` is what is done with the item — a decision — kept in
 * view under the scrolling body, as agent-8's inspector keeps its actions.
 */
export function Inspector({
  open,
  onClose,
  title,
  description,
  icon: Icon,
  children,
  footer,
  testId,
}: {
  open: boolean;
  onClose: () => void;
  title: ReactNode;
  /** Under the title: what kind of thing this is, when it happened. */
  description?: ReactNode;
  icon?: LucideIcon;
  children: ReactNode;
  /** Under the body, never scrolled away: what is done with the item. */
  footer?: ReactNode;
  testId?: string;
}): ReactElement | null {
  const large = useLargeScreen();
  if (!open) return null;
  if (!large) {
    return (
      <Sheet open onOpenChange={(next) => !next && onClose()}>
        <SheetContent side="bottom" className="max-h-[80svh] gap-0" data-testid={testId}>
          <SheetHeader className="border-b">
            <SheetTitle>{title}</SheetTitle>
            {description ? <SheetDescription>{description}</SheetDescription> : null}
          </SheetHeader>
          <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4">{children}</div>
          {footer ? <div className="border-t p-4">{footer}</div> : null}
        </SheetContent>
      </Sheet>
    );
  }
  return (
    <SidePanel title={title} description={description} icon={Icon} onClose={onClose} footer={footer} testId={testId}>
      {children}
    </SidePanel>
  );
}

/**
 * The large-screen panel. Not a dialog — the list beside it stays usable —
 * but it takes the keyboard the way one does: focus moves into it when it
 * opens, Escape closes it, and closing gives focus back to what had it (the
 * row that opened it), unless the person has moved on somewhere else.
 */
function SidePanel({
  title,
  description,
  icon: Icon,
  onClose,
  footer,
  testId,
  children,
}: {
  title: ReactNode;
  description?: ReactNode;
  icon?: LucideIcon;
  onClose: () => void;
  footer?: ReactNode;
  testId?: string;
  children: ReactNode;
}): ReactElement {
  const panel = useRef<HTMLElement>(null);
  const headingId = useId();
  // Layout effects: the panel is still in the document when the cleanup runs.
  useLayoutEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    // The last thing outside the panel that had focus: another row opened
    // while the panel was up is where focus goes back to.
    let last = opener;
    const track = (event: FocusEvent) => {
      const target = event.target;
      if (target instanceof HTMLElement && !panel.current?.contains(target)) last = target;
    };
    document.addEventListener('focusin', track);
    // Without scrolling: the panel is sticky and already in view; jumping
    // to it would take the page header and the list's filters out of sight.
    panel.current?.focus({ preventScroll: true });
    const current = panel.current;
    return () => {
      document.removeEventListener('focusin', track);
      const active = document.activeElement;
      const lost = !active || active === document.body || Boolean(current?.contains(active));
      if (lost && last?.isConnected) last.focus();
    };
  }, []);
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    event.preventDefault();
    onClose();
  };
  return (
    <aside
      ref={panel}
      tabIndex={-1}
      className="sticky top-4 flex max-h-[calc(100svh-6rem)] w-80 min-w-0 flex-col overflow-hidden rounded-xl border bg-background outline-none"
      aria-labelledby={headingId}
      onKeyDown={onKeyDown}
      data-testid={testId}
    >
      <div className="flex items-center gap-3 border-b px-4 py-3">
        {Icon ? (
          <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted">
            <Icon className="size-4" aria-hidden="true" />
          </span>
        ) : null}
        <div className="flex min-w-0 flex-1 flex-col">
          <h2 id={headingId} className="mb-0 truncate text-sm font-medium">
            {title}
          </h2>
          {description ? <span className="truncate text-xs text-muted-foreground">{description}</span> : null}
        </div>
        <Button variant="ghost" size="icon-sm" aria-label="Close" onClick={onClose}>
          <XIcon />
        </Button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4">{children}</div>
      {footer ? <div className="border-t px-4 py-3">{footer}</div> : null}
    </aside>
  );
}

export interface Fact {
  label: string;
  value: ReactNode;
}

/**
 * What an inspector says about its item: a description list, the label
 * muted above its value (settings-11's `dl`, one column at `w-80`). Put ids
 * in an `IdValue` so each can be copied.
 */
export function FactList({ facts, className }: { facts: Fact[]; className?: string }): ReactElement {
  return (
    <dl className={cn('flex flex-col gap-4 text-sm', className)}>
      {facts.map((fact) => (
        <div key={fact.label} className="flex min-w-0 flex-col gap-1">
          <dt className="text-xs text-muted-foreground">{fact.label}</dt>
          <dd className="min-w-0 break-words">{fact.value}</dd>
        </div>
      ))}
    </dl>
  );
}
