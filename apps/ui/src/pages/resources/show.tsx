import { ResourceShow } from '../../panel/resource-show';

/** One record of a registry resource. */
export function ResourceShowBody({ resource }: { resource: string }): React.ReactElement {
  return <ResourceShow resource={resource} />;
}
