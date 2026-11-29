/**
 * Connecting an application, as this panel speaks to the engine about it.
 *
 * An agent's MCP client cannot sign in the way a person does. It sends the
 * person here instead — the engine's `/oauth/authorize` hands the browser to
 * `/connect` with the client's request in the address — and the person says
 * whether that application may act as them. `pages/connect.tsx` is the screen;
 * these are the two calls it makes.
 *
 * Neither call carries anything this code chooses. The request is passed back
 * exactly as it arrived, and the engine checks all of it again — which
 * application, where its answer may be sent — before it issues anything. What
 * the person adds is the one thing only they have: their session, in a cookie
 * this code never sees, and their answer.
 */

/** Who is asking, as the engine reports it after checking the request. */
export interface ConnectionRequest {
  /** What the application calls itself. Anybody may register any name. */
  readonly clientName: string | null;
  /** Where its answer will be sent — the part worth judging it by. */
  readonly redirectAddress: string;
}

/**
 * A refusal of a connection: the engine's `error` code and what it said.
 */
export class ConnectRefusal extends Error {
  constructor(
    readonly code: string,
    readonly status: number,
    message: string,
  ) {
    super(message);
    this.name = 'ConnectRefusal';
  }
}

const text = (value: unknown): string | null =>
  typeof value === 'string' && value !== '' ? value : null;

async function jsonBody(response: Response): Promise<Record<string, unknown>> {
  try {
    const body: unknown = await response.json();
    return body !== null && typeof body === 'object' ? (body as Record<string, unknown>) : {};
  } catch {
    return {};
  }
}

async function ask(path: string, init?: RequestInit): Promise<Record<string, unknown>> {
  let response: Response;
  try {
    response = await fetch(path, { credentials: 'include', ...init });
  } catch {
    throw new ConnectRefusal('unreachable', 0, '');
  }
  const body = await jsonBody(response);
  if (!response.ok) {
    throw new ConnectRefusal(
      text(body.error) ?? (response.status === 404 ? 'not_configured' : 'server_error'),
      response.status,
      text(body.error_description) ?? '',
    );
  }
  return body;
}

/**
 * Ask the engine who is behind the request in `search` (the page's own query
 * string, as it arrived).
 */
export async function describeConnection(search: string): Promise<ConnectionRequest> {
  const query = search.startsWith('?') ? search.slice(1) : search;
  const body = await ask(`/oauth/client?${query}`);
  // A success that is not this answer came from something other than the
  // engine; showing a consent screen on the strength of it would ask a person
  // to approve nobody in particular.
  const redirectAddress = text(body.redirect_address);
  if (redirectAddress === null) throw new ConnectRefusal('unreachable', 0, '');
  return { clientName: text(body.client_name), redirectAddress };
}

/**
 * Send the person's answer. Resolves to the address the browser should go to
 * next — the application's own, carrying a code or a refusal.
 */
export async function decideConnection(search: string, approve: boolean): Promise<string> {
  const request = Object.fromEntries(new URLSearchParams(search));
  const body = await ask('/oauth/authorize', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ ...request, approve }),
  });
  const redirectTo = text(body.redirect_to);
  if (redirectTo === null) throw new ConnectRefusal('server_error', 0, '');
  return redirectTo;
}

const SENTENCES: Record<string, string> = {
  invalid_client:
    'This application is not registered here, or asked to be answered somewhere it did not register. Nothing was shared with it.',
  invalid_request: 'The application sent a request this deployment does not accept.',
  unsupported_response_type: 'The application sent a request this deployment does not accept.',
  invalid_target: 'The application asked for access to something that is not this deployment.',
  not_configured: 'This deployment does not connect applications.',
  server_error: 'The request could not be completed. Try again in a moment.',
  unreachable: 'The engine could not be reached. Check the connection and try again.',
};

/** A sentence for whatever a `catch` caught. */
export function explainConnectFailure(cause: unknown): string {
  if (cause instanceof ConnectRefusal) {
    return SENTENCES[cause.code] ?? (cause.message || `The request was refused (${cause.code}).`);
  }
  return SENTENCES.server_error;
}
