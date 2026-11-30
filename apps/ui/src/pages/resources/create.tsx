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
 * closing it goes back to the list, and creating goes to the new record.
 *
 * A stand may put a dialog of its own here (`presentation.create`) where
 * making a record is more than one row — inviting a person makes them and
 * their invitation at once. It opens and closes the same way.
 */
export function ResourceCreateBody({ resource }: { resource: string }): React.ReactElement {
  const navigate = useNavigate();
  const app = useApp();
  const presentation = usePresentation(resource);
  const onClose = () => navigate(`/${resource}`);
  const onDone = ({ id }: { id: string }) => navigate(hrefFor(app.registry, resource, { action: 'show', id }));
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
