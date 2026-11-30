import { useEffect, useId, useState, type ReactElement, type ReactNode } from 'react';
import { TriangleAlertIcon, type LucideIcon } from 'lucide-react';
import {
  AlertDialog,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogMedia,
  AlertDialogTitle,
} from '@/components/ui/alert-dialog';
import { Button } from '@/components/ui/button';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Spinner } from '@/components/ui/spinner';
import { FormError } from '@/components/auth-card';
import { cn } from '@/lib/utils';
import { failureMessage } from './notify';

/**
 * Asking before something that cannot be taken back: dialog-1's destructive
 * panel. An icon chip (`size-10 rounded-full bg-destructive/10`), a title, a
 * sentence of what happens, optionally a field to type the thing's name, an
 * outline Cancel and an action labelled with the thing ("Delete user", "Sign
 * out everywhere") — never a bare "OK".
 *
 * While the action runs the button says so and the dialog cannot be
 * dismissed, by Escape or by Cancel: closing it would not stop the request.
 * A failure is said inside the dialog, which stays open; success closes it.
 */
export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  actionLabel,
  pendingLabel,
  onConfirm,
  confirmText,
  destructive = true,
  icon: Icon = TriangleAlertIcon,
  children,
  testId,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  /** What happens, in one or two sentences: what ends, for whom, whether it can be undone. */
  description: ReactNode;
  /** The action, with its object: "Delete user". */
  actionLabel: string;
  /** While it runs: "Deleting…"; `actionLabel` with an ellipsis when omitted. */
  pendingLabel?: string;
  /** Runs the action; a rejection keeps the dialog open and says why. */
  onConfirm: () => Promise<unknown> | void;
  /** Ask the person to type this before the action is offered. */
  confirmText?: string;
  destructive?: boolean;
  icon?: LucideIcon;
  /** Between the description and the footer: what is affected, listed. */
  children?: ReactNode;
  testId?: string;
}): ReactElement {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [typed, setTyped] = useState('');
  const fieldId = useId();

  // Each opening starts clean.
  useEffect(() => {
    if (open) {
      setTyped('');
      setError(null);
    }
  }, [open]);

  const matches = confirmText === undefined || typed.trim() === confirmText;

  const run = async () => {
    if (pending || !matches) return;
    setPending(true);
    setError(null);
    try {
      await onConfirm();
      onOpenChange(false);
    } catch (failure) {
      setError(failureMessage(failure, 'It could not be done.'));
    } finally {
      setPending(false);
    }
  };

  return (
    <AlertDialog
      open={open}
      onOpenChange={(next) => {
        if (pending) return;
        onOpenChange(next);
      }}
    >
      <AlertDialogContent className="sm:max-w-md" data-testid={testId}>
        <AlertDialogHeader>
          <AlertDialogMedia
            className={cn(
              'size-10 rounded-full',
              destructive ? 'bg-destructive/10 text-destructive' : 'bg-muted text-foreground',
            )}
          >
            <Icon className="size-5" aria-hidden="true" />
          </AlertDialogMedia>
          <AlertDialogTitle>{title}</AlertDialogTitle>
          <AlertDialogDescription className="text-pretty">{description}</AlertDialogDescription>
        </AlertDialogHeader>
        {children}
        {confirmText !== undefined ? (
          <Field>
            <FieldLabel htmlFor={fieldId} className="font-normal">
              <span>
                To confirm, type{' '}
                <code className="rounded bg-muted px-1 py-0.5 font-mono text-xs font-medium text-foreground">
                  {confirmText}
                </code>
              </span>
            </FieldLabel>
            <Input
              id={fieldId}
              value={typed}
              onChange={(event) => setTyped(event.target.value)}
              autoComplete="off"
              spellCheck={false}
              disabled={pending}
              className="font-mono"
            />
          </Field>
        ) : null}
        <FormError testId={testId ? `${testId}-error` : 'confirm-error'}>{error}</FormError>
        <AlertDialogFooter>
          <AlertDialogCancel disabled={pending}>Cancel</AlertDialogCancel>
          <Button
            variant={destructive ? 'destructive' : 'default'}
            disabled={pending || !matches}
            onClick={() => void run()}
          >
            {pending ? <Spinner data-icon="inline-start" /> : null}
            {pending ? (pendingLabel ?? `${actionLabel}…`) : actionLabel}
          </Button>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
