import { ResourceList } from '../../panel/resource-list';

/**
 * A registry resource's list. Keyed by the resource, so going from one list
 * to another starts clean: no search typed into the last one carries over.
 */
export function ResourceListBody({ resource }: { resource: string }): React.ReactElement {
  return <ResourceList key={resource} resource={resource} />;
}
