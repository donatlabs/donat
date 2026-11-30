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
 * closing it goes back to the list, and creating goes to the new record —
 * unless the dialog has just shown the one thing the record was made for
 * (an invitation's link, settings-8), in which case Done goes back to the
 * list it was opened over.
 */
export function ResourceCreateBody({ resource }: { resource: string }): React.ReactElement {
  const navigate = useNavigate();
  const app = useApp();
  const listHref = hrefFor(app.registry, resource, { action: 'list' });
  return (
    <>
      <ResourceList resource={resource} />
      <RecordFormDialog
        resource={resource}
        mode="create"
        open
        onClose={() => navigate(listHref)}
        onDone={({ id, shown }) =>
          navigate(shown ? listHref : hrefFor(app.registry, resource, { action: 'show', id }))
        }
      />
    </>
  );
}
