import { useNavigate } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp } from '@refinest/react';
import { RecordFormDialog } from '../../panel/record-dialog';
import { ResourceList } from '../../panel/resource-list';

/**
 * Creating a record: the create dialog (dialog-1) over the resource's list.
 *
 * It keeps its own address (`/users/create`), so a link, a reload and the
 * Back button all work: the address opens the list with the dialog on top,
 * closing it goes back to the list, and creating goes to the new record.
 */
export function ResourceCreateBody({ resource }: { resource: string }): React.ReactElement {
  const navigate = useNavigate();
  const app = useApp();
  return (
    <>
      <ResourceList resource={resource} />
      <RecordFormDialog
        resource={resource}
        mode="create"
        open
        onClose={() => navigate(`/${resource}`)}
        onDone={({ id }) => navigate(hrefFor(app.registry, resource, { action: 'show', id }))}
      />
    </>
  );
}
