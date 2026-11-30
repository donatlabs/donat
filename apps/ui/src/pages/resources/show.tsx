import { useParams } from 'react-router';
import { ResourceShow } from '../../panel/resource-show';

/**
 * One record of a registry resource.
 *
 * Keyed by the resource and the record: following a row from a related tab
 * (a user's Invitations to one invitation) matches the same component, and
 * without the key the open tab and a pending delete of the record left
 * behind would carry over — a tab the new record does not have, so nothing
 * selected and a blank body.
 */
export function ResourceShowBody({ resource }: { resource: string }): React.ReactElement {
  const { id = '' } = useParams();
  return <ResourceShow key={`${resource}:${id}`} resource={resource} />;
}
