import { useEffect, useState, type ReactElement } from 'react';
import { useApp, useCreateOne, useUpdateOne } from '@refinest/react';
import { LinkIcon, PencilIcon, PlusIcon, UserPlusIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import { CopyButton } from './ids';
import { notify } from './notify';
import { usePresentation } from './presentation';
import { ResourceForm } from './resource-form';
import { fieldsOf, pluralLabel, singularLabel } from './resource-meta';

/** What the dialog finished with: the record, and whether it showed its one-time value. */
export interface Saved {
  id: string;
  /** The stand's `presentation.created` value was shown, so the record's page is not where to go next. */
  shown?: boolean;
}

/**
 * Creating or editing a record in a dialog: the dialog block (dialog-1, its
 * "Invite people" dialog) — an icon, a title and one line saying what happens,
 * the fields, Cancel and the action on the muted footer.
 *
 * A resource that declares `presentation.created` (an invitation's link) ends
 * its create in settings-8's "Copy your new key now": the value, once, with a
 * copy button and Done — the person came for the value, not for the record.
 *
 * The caller decides where it opens (over a list, over a record, from a
 * related-records card) and what happens after (`onDone` gets the record the
 * engine answered with); the dialog decides what is sent (`ResourceForm`).
 */
export function RecordFormDialog({
  resource,
  mode,
  record,
  defaults,
  open,
  onClose,
  onDone,
}: {
  resource: string;
  mode: 'create' | 'edit';
  /** The record being edited. */
  record?: Record<string, unknown>;
  /** Values decided by where the dialog was opened from; shown, sent, not offered for change. */
  defaults?: Record<string, unknown>;
  open: boolean;
  onClose: () => void;
  onDone: (saved: Saved) => void;
}): ReactElement {
  const app = useApp();
  const def = app.registry.get(resource);
  const presentation = usePresentation(resource);
  const single = singularLabel(def, resource);
  const { mutateAsync: create } = useCreateOne(resource);
  const { mutateAsync: update } = useUpdateOne(resource);
  const Icon = mode === 'edit' ? PencilIcon : presentation.avatar ? UserPlusIcon : PlusIcon;
  const id = record ? String(record.id) : '';
  // The one-time value of the record just made, while it is on screen.
  const [made, setMade] = useState<{ id: string; value: string } | null>(null);
  useEffect(() => {
    if (!open) setMade(null);
  }, [open]);
  const reveal = presentation.created;
  const finish = () => {
    if (!made) return;
    const saved = { id: made.id, shown: true };
    setMade(null);
    onDone(saved);
  };

  return (
    <Dialog open={open} onOpenChange={(next) => !next && (made ? finish() : onClose())}>
      <DialogContent
        // Never taller than the window: a long form scrolls inside, so its
        // footer — the only way to save — is always reachable.
        className="max-h-[calc(100dvh-2rem)] overflow-y-auto sm:max-w-md"
        data-testid={mode === 'create' ? 'pageCreate' : 'pageEdit'}>
        {made && reveal ? (
          <>
            <DialogHeader className="gap-2">
              <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
                <LinkIcon className="size-5" aria-hidden />
              </span>
              <DialogTitle className="mb-0 pr-8 leading-none heading-xs">{reveal.title}</DialogTitle>
              <DialogDescription className="text-pretty">{reveal.description}</DialogDescription>
            </DialogHeader>
            <div
              role="status"
              className="flex min-w-0 items-center gap-2 rounded-lg border bg-muted/40 py-1 pr-1 pl-3"
              data-testid="created-value"
            >
              <code className="min-w-0 flex-1 truncate font-mono text-xs">{made.value}</code>
              <CopyButton value={made.value} label={`Copy the ${reveal.label}`} />
            </div>
            <DialogFooter>
              <Button onClick={finish}>Done</Button>
            </DialogFooter>
          </>
        ) : (
          <>
            <DialogHeader className="gap-2">
              <span className="mb-2 flex size-10 items-center justify-center rounded-full bg-muted text-foreground">
                <Icon className="size-5" aria-hidden />
              </span>
              <DialogTitle className="mb-0 pr-8 leading-none heading-xs">
                {mode === 'create' ? `New ${single.toLowerCase()}` : `Edit ${single.toLowerCase()}`}
              </DialogTitle>
              <DialogDescription className="text-pretty break-words">
                {mode === 'edit'
                  ? 'Only what your role may change is offered; the rest is shown as it is.'
                  : (presentation.createDescription ??
                    `It will be listed with the other ${pluralLabel(def, resource).toLowerCase()}.`)}
              </DialogDescription>
            </DialogHeader>
            <ResourceForm
              // A form seeds its state once; another record is another form.
              key={`${mode}:${id}`}
              mode={mode}
              fields={fieldsOf(def)}
              record={mode === 'edit' ? record : defaults}
              locked={defaults ? Object.keys(defaults) : []}
              submitLabel={mode === 'create' ? 'Create' : 'Save'}
              onCancel={onClose}
              onSubmit={async (values) => {
                if (mode === 'create') {
                  const created = (await create({ values })) as Record<string, unknown> & { id: unknown };
                  notify.success(`${single} created`);
                  if (reveal) {
                    setMade({ id: String(created.id), value: reveal.value(created) });
                    return;
                  }
                  onDone({ id: String(created.id) });
                } else {
                  await update({ id, values });
                  notify.success('Changes saved');
                  onDone({ id });
                }
              }}
            />
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
