import { ResourceList } from '../../panel/resource-list';

/** A registry resource's list. */
export function ResourceListBody({ resource }: { resource: string }): React.ReactElement {
  return <ResourceList resource={resource} />;
}
