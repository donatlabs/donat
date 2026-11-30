import { useNavigate, useParams } from 'react-router';
import { hrefFor } from '@refinest/core';
import { useApp, useOne } from '@refinest/react';
import { RecordFormDialog } from '../../panel/record-dialog';
import { ResourceShow } from '../../panel/resource-show';

/**
 * Editing a record: the edit dialog (dialog-1) over the record's own page.
 *
 * Its address (`/users/<id>/edit`) opens the record with the dialog on top;
 * Cancel and Save both go back to the record — the person was looking at it,
 * and after a save they see what changed.
 *
 * Only the fields this role may update are sent (`ResourceForm` decides):
 * donat types `<table>_set_input` from the role's `update_permissions.columns`,
 * so a generated or create-only column in the payload fails GraphQL
 * validation before a single real edit is saved.
 */
export function ResourceEditBody({ resource }: { resource: string }): React.ReactElement {
  const navigate = useNavigate();
  const { id = '' } = useParams();
  const app = useApp();
  const query = useOne(resource, { id });
  const record = query.data?.data as Record<string, unknown> | undefined;
  const recordHref = hrefFor(app.registry, resource, { action: 'show', id });
  return (
    <>
      <ResourceShow resource={resource} />
      {record ? (
        <RecordFormDialog
          resource={resource}
          mode="edit"
          record={record}
          open
          onClose={() => navigate(recordHref)}
          onDone={() => navigate(recordHref)}
        />
      ) : null}
    </>
  );
}
