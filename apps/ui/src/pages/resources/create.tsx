import { useNavigate } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp } from '@refinest/react';
import { createDialog } from '../../panel/actions';
import { usePresentation } from '../../panel/presentation';
import { RecordFormDialog } from '../../panel/record-dialog';
import { ResourceList } from '../../panel/resource-list';

/**
 * Creating a record: the create dialog (dialog-1) over the resource's list.
 *
 * It keeps its own address (`/users/create`), so a link, a reload and the
 * Back button all work: the address opens the list with the dialog on top,
 * closing it goes back to the list, and creating goes to the new record —
 * unless the dialog has just shown the one thing the record was made for
 * (an invitation's link, settings-8), in which case Done goes back to the
 * list it was opened over.
 *
 * A stand may put a dialog of its own here (`presentation.create`) where
 * making a record is more than one row — inviting a person makes them and
 * their invitation at once. It opens and closes the same way.
 */
export function ResourceCreateBody({ resource }: { resource: string }): React.ReactElement {
  const navigate = useNavigate();
  const app = useApp();
  const presentation = usePresentation(resource);
  const listHref = hrefFor(app.registry, resource, { action: 'list' });
  const onClose = () => navigate(listHref);
  const onDone = ({ id, shown }: { id: string; shown?: boolean }) =>
    navigate(shown ? listHref : hrefFor(app.registry, resource, { action: 'show', id }));
  const Own = createDialog(presentation.create?.dialog);
  return (
    <>
      <ResourceList resource={resource} />
      {Own ? (
        <Own open onClose={onClose} onDone={onDone} />
      ) : (
        <RecordFormDialog resource={resource} mode="create" open onClose={onClose} onDone={onDone} />
      )}
    </>
  );
}
