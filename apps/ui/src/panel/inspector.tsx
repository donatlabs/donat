import { useCallback, useSyncExternalStore, type ReactElement, type ReactNode } from 'react';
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
 * The list and, beside it from `lg` up, the open item's inspector. Put the
 * {@link Inspector} in `inspector`; nothing is drawn beside the list while it
 * is `null`.
 */
export function InspectorLayout({ children, inspector }: { children: ReactNode; inspector: ReactNode }): ReactElement {
  return (
    <div className="flex min-w-0 items-start gap-6">
      <div className="flex min-w-0 flex-1 flex-col gap-4">{children}</div>
      {inspector}
    </div>
  );
}

/** One item's detail: a side panel on a large screen, a bottom sheet on a small one. */
export function Inspector({
  open,
  onClose,
  title,
  description,
  icon: Icon,
  children,
  testId,
}: {
  open: boolean;
  onClose: () => void;
  title: ReactNode;
  /** Under the title: what kind of thing this is, when it happened. */
  description?: ReactNode;
  icon?: LucideIcon;
  children: ReactNode;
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
        </SheetContent>
      </Sheet>
    );
  }
  return (
    <aside
      className="sticky top-4 flex max-h-[calc(100svh-6rem)] w-80 shrink-0 flex-col overflow-hidden rounded-xl border bg-background"
      aria-label={typeof title === 'string' ? title : undefined}
      data-testid={testId}
    >
      <div className="flex items-center gap-3 border-b px-4 py-3">
        {Icon ? (
          <span className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-muted">
            <Icon className="size-4" aria-hidden="true" />
          </span>
        ) : null}
        <div className="flex min-w-0 flex-1 flex-col">
          <h2 className="mb-0 truncate text-sm font-medium">{title}</h2>
          {description ? <span className="truncate text-xs text-muted-foreground">{description}</span> : null}
        </div>
        <Button variant="ghost" size="icon-sm" aria-label="Close" onClick={onClose}>
          <XIcon />
        </Button>
      </div>
      <div className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4">{children}</div>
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
