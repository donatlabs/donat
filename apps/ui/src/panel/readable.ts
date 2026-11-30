import { useQuery } from '@tanstack/react-query';
import { useAuth } from '../auth/auth-context';
import { useStand } from '../stands/stand-context';
import type { StandResource } from '../stands/types';

/**
 * Which tables the panel's role may read, as the engine's own per-role schema
 * says: the fields of `query_root`, asked once per stand and kept.
 *
 * A screen that would look something up only to make it nicer — a person's
 * name beside a subject — asks here first. Looking it up blind, as a role
 * that may not read the table, is refused at the engine (`validation-failed`)
 * and journalled each time: the Calls screen then listed the panel's own
 * refused queries between the real calls. A schema read is one request a
 * session and is never refused for a lack of permission; what it does not
 * name, the panel does not ask for.
 *
 * `undefined` while it is being read; `null` when the engine did not answer
 * with a schema, which the caller reads as "do not look it up" — never as
 * "go ahead".
 */
export function useReadableRoots(enabled = true): ReadonlySet<string> | null | undefined {
  const auth = useAuth();
  const { stand } = useStand();
  const query = useQuery({
    queryKey: ['donat-panel', 'readable-roots', stand.id, stand.graphqlUrl, stand.role],
    queryFn: async (): Promise<ReadonlySet<string> | null> => {
      // The same role the data provider asserts for this stand.
      const request = auth.authorize(stand.role);
      const response = await fetch(stand.graphqlUrl, {
        method: 'POST',
        credentials: request.credentials,
        headers: { 'content-type': 'application/json', ...request.headers },
        body: JSON.stringify({ query: READABLE_ROOTS, operationName: 'PanelReadableRoots' }),
      });
      if (!response.ok) return null;
      const body = (await response.json().catch(() => null)) as {
        data?: { __type?: { fields?: { name?: unknown }[] | null } | null };
      } | null;
      const fields = body?.data?.__type?.fields;
      if (!Array.isArray(fields)) return null;
      return new Set(fields.map((field) => field.name).filter((name): name is string => typeof name === 'string'));
    },
    enabled,
    staleTime: Infinity,
    gcTime: Infinity,
    retry: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });
  if (query.isError) return null;
  return query.data;
}

export const READABLE_ROOTS = 'query PanelReadableRoots { __type(name: "query_root") { fields { name } } }';

/** The query root a stand resource's records are read through. */
export function readRoot(resource: StandResource): string {
  return resource.mapping.fields?.list ?? resource.mapping.table;
}

/**
 * Whether the panel's role may read `resource`: `undefined` while that is
 * being found out, `false` when it may not or nobody can tell.
 */
export function useCanRead(resource: StandResource | undefined): boolean | undefined {
  const roots = useReadableRoots(Boolean(resource));
  if (!resource) return false;
  if (roots === undefined) return undefined;
  return roots !== null && roots.has(readRoot(resource));
}

/**
 * The stand's resources the role may read, by name, in the stand's order:
 * what the sidebar lists, and what the first screen a person lands on is
 * chosen from. `undefined` while the schema is being read. A schema the
 * engine did not answer reads as none: the panel never offers a list it
 * would only see refused.
 */
export function useReadableResources(): readonly string[] | undefined {
  const { stand } = useStand();
  const roots = useReadableRoots(stand.resources.length > 0);
  if (stand.resources.length === 0) return [];
  if (roots === undefined) return undefined;
  if (roots === null) return [];
  return stand.resources.filter((resource) => roots.has(readRoot(resource))).map((resource) => resource.name);
}
