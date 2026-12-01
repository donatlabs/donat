import type { ReactElement } from 'react';
import { PlayIcon, TriangleAlertIcon } from 'lucide-react';
import { registerModal, useRefetchData, type ActionModalProps } from './actions';
import { ConfirmDialog } from './confirm';
import { failureMessage, notify } from './notify';
import { useGraphql } from './stand-graphql';

/**
 * A command a stand declared on a record (`declared.ts`, `actions`), asked
 * and run: dialog-1's panel through `ConfirmDialog` — what it does, said
 * before it is done, and for a destructive one the record's name typed
 * first. The mutation is the stand's own document; the record's values go
 * in as variables, never into its text. What the role may not do, the
 * engine refuses, and the dialog says so in the engine's words.
 */
export interface CommandDialogProps {
  title: string;
  description: string;
  actionLabel: string;
  mutation: string;
  variables: Record<string, unknown>;
  /** The record's name, to be typed before a destructive command runs. */
  confirmText?: string;
  destructive: boolean;
  /** Said once it has run. */
  done: string;
}

export function CommandDialog({
  title,
  description,
  actionLabel,
  mutation,
  variables,
  confirmText,
  destructive,
  done,
  onClose,
}: ActionModalProps<CommandDialogProps>): ReactElement {
  const graphql = useGraphql();
  const refetch = useRefetchData();
  return (
    <ConfirmDialog
      open
      onOpenChange={(next) => !next && onClose()}
      testId="command-dialog"
      title={title}
      description={description}
      actionLabel={actionLabel}
      icon={destructive ? TriangleAlertIcon : PlayIcon}
      destructive={destructive}
      confirmText={confirmText}
      onConfirm={async () => {
        try {
          await graphql(mutation, variables);
        } catch (failure) {
          throw new Error(failureMessage(failure, `${actionLabel} did not run.`));
        }
        notify.success(done);
        await refetch();
      }}
    />
  );
}

registerModal('run-command', CommandDialog);
