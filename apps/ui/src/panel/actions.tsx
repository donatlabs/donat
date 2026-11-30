import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type ReactElement,
  type ReactNode,
} from 'react';
import { useLocation, useNavigate } from 'react-router';
import {
  createDispatcher,
  normalizeEntityRef,
  type Action,
  type ActionHandler,
  type Dispatcher,
  type ResourceDef,
  type RouteDescriptor,
} from '@refinest/core';
import { useAction, useDataRuntime } from '@refinest/react';
import {
  BanIcon,
  CopyIcon,
  DownloadIcon,
  LinkIcon,
  MailIcon,
  RefreshCwIcon,
  SendIcon,
  ShieldCheckIcon,
  type LucideIcon,
} from 'lucide-react';
import { Button } from '@/components/ui/button';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { notify } from './notify';

/**
 * Registry actions — the buttons a stand declares on a record (`actions.item`
 * in a resource definition, e.g. an invitation's "Copy the link") — and the
 * dispatcher that carries out what an action asks for afterwards: say
 * something, refetch, go somewhere.
 */

const DispatcherContext = createContext<Dispatcher | null>(null);

/** What a dialog an action opens is given: its props, and the way to close it. */
export type ActionModalProps<P = Record<string, unknown>> = P & { onClose: () => void };

/**
 * The dialogs an action may open by name — `{ modal: { component, props } }`
 * from its handler. A stand registers its own (`people.ts` registers the
 * sign-in link and the block confirmation), so the dispatcher never names a
 * resource's dialog itself.
 */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const MODALS = new Map<string, ComponentType<ActionModalProps<any>>>();

// eslint-disable-next-line @typescript-eslint/no-explicit-any
export function registerModal(name: string, component: ComponentType<ActionModalProps<any>>): void {
  MODALS.set(name, component);
}

/** What a stand's own create dialog is given by the screen that opens it. */
export interface CreateDialogProps {
  open: boolean;
  /** Closed without making anything, or finished: back to the list. */
  onClose: () => void;
  /** Go to the record just made. */
  onDone: (saved: { id: string }) => void;
}

const CREATE_DIALOGS = new Map<string, ComponentType<CreateDialogProps>>();

/** A create dialog a stand names in `presentation.create.dialog`. */
export function registerCreateDialog(name: string, component: ComponentType<CreateDialogProps>): void {
  CREATE_DIALOGS.set(name, component);
}

export function createDialog(name: string | undefined): ComponentType<CreateDialogProps> | undefined {
  return name ? CREATE_DIALOGS.get(name) : undefined;
}

/** Every list and record read again: after a dialog changed something an action could not say. */
export function useRefetchData(): () => Promise<void> {
  const runtime = useDataRuntime();
  return useCallback(
    () => runtime.queryClient.invalidateQueries({ predicate: (q) => isDataQuery(q.queryKey) }),
    [runtime.queryClient],
  );
}

/** Resolve an action's `redirect` descriptor to a URL path. */
function resolveRedirect(to: RouteDescriptor): string {
  if (typeof to === 'string') return to;
  const base = `/${to.resource}`;
  const action = to.action ?? 'list';
  const params = to.params ?? {};
  const id = params.id;
  let path: string;
  if (action === 'list') path = base;
  else if (action === 'create') path = `${base}/create`;
  else if (action === 'edit') path = id != null ? `${base}/${id}/edit` : `${base}/edit`;
  else path = id != null ? `${base}/${id}` : base;
  const qs = Object.entries(params)
    .filter(([k, v]) => k !== 'id' && v != null)
    .map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`)
    .join('&');
  return qs ? `${path}?${qs}` : path;
}

function isDataQuery(key: readonly unknown[]): boolean {
  return key[0] === 'refinest-data' && key[1] === 1;
}

/** Mounted inside the data runtime, so `refetch` reaches its query cache. */
export function DispatcherProvider({ children }: { children: ReactNode }): ReactElement {
  const navigate = useNavigate();
  const runtime = useDataRuntime();
  const [modal, setModal] = useState<{ component: string; props?: Record<string, unknown> } | null>(null);
  // A dialog belongs to the page it was opened on: leaving it (Back, a link)
  // closes it rather than leaving it over the next page.
  const { pathname } = useLocation();
  const [openedOn, setOpenedOn] = useState(pathname);
  const here = useRef(pathname);
  here.current = pathname;
  if (modal && openedOn !== pathname) setModal(null);
  if (!modal && openedOn !== pathname) setOpenedOn(pathname);
  const dispatcher = useMemo(
    () =>
      createDispatcher({
        notify: (n) => {
          if (typeof n === 'string') notify.success(n);
          else if (n.type === 'error') notify.error(n.message);
          else if (n.type === 'success') notify.success(n.message);
          else notify.info(n.message);
        },
        refetch: async (resources) => {
          if (resources === false) return;
          if (resources === true) {
            await runtime.queryClient.invalidateQueries({ predicate: (q) => isDataQuery(q.queryKey) });
            return;
          }
          const requested = new Set(resources);
          await runtime.queryClient.invalidateQueries({
            predicate: (q) => {
              const descriptor = q.queryKey[2] as { resource?: unknown } | null | undefined;
              return (
                isDataQuery(q.queryKey) &&
                typeof descriptor === 'object' &&
                descriptor !== null &&
                requested.has(descriptor.resource as string)
              );
            },
          });
        },
        redirect: (to) => navigate(resolveRedirect(to)),
        setClipboard: async (text) => {
          try {
            await navigator.clipboard.writeText(text);
            notify.success('Copied');
          } catch {
            notify.info('Copy this', text);
          }
        },
        download: (file) => {
          const anchor = document.createElement('a');
          const objectUrl = 'blob' in file ? URL.createObjectURL(file.blob) : undefined;
          anchor.href = objectUrl ?? ('url' in file ? file.url : '');
          if (file.filename) anchor.download = file.filename;
          anchor.rel = 'noopener';
          anchor.click();
          if (objectUrl) setTimeout(() => URL.revokeObjectURL(objectUrl), 0);
        },
        modal: (requested) => {
          if (!MODALS.has(requested.component)) {
            notify.error('This action opens a dialog this panel does not have.');
            return;
          }
          setOpenedOn(here.current);
          setModal(requested);
        },
      }),
    [navigate, runtime.queryClient],
  );
  const Modal = modal ? MODALS.get(modal.component) : undefined;
  return (
    <DispatcherContext.Provider value={dispatcher}>
      {children}
      {Modal ? <Modal {...modal?.props} onClose={() => setModal(null)} /> : null}
    </DispatcherContext.Provider>
  );
}

function useDispatcher(): Dispatcher {
  const dispatcher = useContext(DispatcherContext);
  if (!dispatcher) throw new Error('DispatcherProvider is missing');
  return dispatcher;
}

/** The icons an action may name. An unknown name shows no icon, not a wrong one. */
const ACTION_ICONS: Record<string, LucideIcon> = {
  Link: LinkIcon,
  Copy: CopyIcon,
  Mail: MailIcon,
  Send: SendIcon,
  Download: DownloadIcon,
  RefreshCw: RefreshCwIcon,
  Ban: BanIcon,
  ShieldCheck: ShieldCheckIcon,
};

type Surface = 'row' | 'show';

type ItemAction = Omit<ActionHandler, 'visible'> & {
  label?: string;
  /** A button of its own in a record's header; otherwise behind its "…". */
  pinned?: boolean;
  icon?: string;
  showIn?: readonly string[];
  visible?: boolean | ((di: { record: Record<string, unknown>; ctx: unknown }) => boolean);
};

/**
 * The handler actions a record offers on one surface, for this record.
 *
 * A `visible` predicate that throws hides its action rather than the screen:
 * it runs once per row, and one stand's mistake must not take the list down.
 */
export function itemActions(
  def: ResourceDef | undefined,
  record: Record<string, unknown>,
  surface: Surface,
  /** `useVisibilityCtx()`, read by the calling component. */
  ctx: unknown,
): ItemAction[] {
  const declared = ((def?.actions as { item?: Action[] } | undefined)?.item ?? []) as ItemAction[];
  return declared.filter((action) => {
    if (action.kind !== 'handler') return false;
    if (action.showIn && !action.showIn.includes(surface)) return false;
    if (typeof action.visible === 'function') {
      try {
        return action.visible({ record, ctx }) === true;
      } catch {
        return false;
      }
    }
    return action.visible !== false;
  });
}

function useRun(resource: string, action: ItemAction, record: Record<string, unknown>) {
  const dispatcher = useDispatcher();
  const { run, isRunning } = useAction(action as unknown as ActionHandler<Record<string, unknown>>, {
    resource: { kind: 'resource', ref: normalizeEntityRef(resource) } as never,
    record,
    dispatcher,
  });
  // `useAction` reports a failed handler through the dispatcher's `notify`
  // and keeps the error in its own state; it does not throw here.
  return { isRunning, run };
}

/** One action as a button, in a record's page header. */
export function ActionButton({
  resource,
  action,
  record,
}: {
  resource: string;
  action: ItemAction;
  record: Record<string, unknown>;
}): ReactElement {
  const { run, isRunning } = useRun(resource, action, record);
  const Icon = action.icon ? ACTION_ICONS[action.icon] : undefined;
  return (
    <Button variant="outline" disabled={isRunning} onClick={() => void run()}>
      {Icon ? <Icon data-icon="inline-start" /> : null}
      {action.label ?? action.name}
    </Button>
  );
}

/** One action as an item of a row's menu. */
export function ActionMenuItem({
  resource,
  action,
  record,
}: {
  resource: string;
  action: ItemAction;
  record: Record<string, unknown>;
}): ReactElement {
  const { run, isRunning } = useRun(resource, action, record);
  const Icon = action.icon ? ACTION_ICONS[action.icon] : undefined;
  return (
    <DropdownMenuItem disabled={isRunning} onClick={() => void run()}>
      {Icon ? <Icon /> : null}
      {action.label ?? action.name}
    </DropdownMenuItem>
  );
}
