import { useCallback } from 'react';
import { useAuth } from '@/auth/auth-context';
import { useStand } from '../stands/stand-context';

/** One GraphQL request as the stand's role; the engine's first error is thrown as it said it. */
export function useGraphql(): <T>(query: string, variables?: Record<string, unknown>) => Promise<T> {
  const auth = useAuth();
  const { stand } = useStand();
  return useCallback(
    async <T,>(query: string, variables: Record<string, unknown> = {}): Promise<T> => {
      const request = auth.authorize(stand.role);
      const response = await fetch(stand.graphqlUrl, {
        method: 'POST',
        credentials: request.credentials,
        headers: { 'content-type': 'application/json', ...request.headers },
        body: JSON.stringify({ query, variables }),
      });
      const body = (await response.json().catch(() => ({}))) as {
        data?: T;
        errors?: Array<{ message?: string }>;
      };
      if (body.errors?.length || !body.data) {
        throw new Error(body.errors?.[0]?.message ?? `The engine answered ${response.status}.`);
      }
      return body.data;
    },
    [auth, stand],
  );
}
