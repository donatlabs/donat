import { LoginRefusal, jsonBody, refusal } from './login-api';

/**
 * The person's own connections to the engine, beyond their browser: the
 * applications they let act as them (ADR api-surfaces/020), the access keys
 * they issued for their programs (023), and the codes a device without a
 * browser asks them to approve (022).
 *
 * Every route here acts on the person whose session cookie this is, and on
 * nobody else — none of them takes a person's id. That is the engine's rule,
 * not this file's: a request carrying an application's or a key's session is
 * refused, because a key must not be able to mint keys.
 */

type Method = 'GET' | 'POST' | 'DELETE';

async function call(method: Method, path: string, body?: unknown): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(path, {
      method,
      credentials: 'include',
      ...(body === undefined
        ? {}
        : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }),
    });
  } catch {
    throw new LoginRefusal('unreachable', 0, '');
  }
  if (!response.ok) throw await refusal(response);
  return response;
}

const text = (value: unknown): string | null =>
  typeof value === 'string' && value !== '' ? value : null;

const list = (value: unknown): Record<string, unknown>[] =>
  Array.isArray(value)
    ? value.filter((item): item is Record<string, unknown> => item !== null && typeof item === 'object')
    : [];

/* ------------------------------------------------------- applications (020) */

export interface ConnectedApplication {
  readonly id: string;
  /** What the application calls itself — its claim, not a verified name. */
  readonly clientName: string;
  /** Where its answers went, said the way the consent screen said it. */
  readonly redirectAddress: string | null;
  readonly connectedAt: string | null;
  readonly lastUsedAt: string | null;
}

export async function listApplications(): Promise<ConnectedApplication[]> {
  const body = await jsonBody(await call('GET', '/auth/applications'));
  return list(body.applications).flatMap((row) => {
    const id = text(row.id);
    return id === null
      ? []
      : [
          {
            id,
            clientName: text(row.client_name) ?? 'An application',
            redirectAddress: text(row.redirect_address),
            connectedAt: text(row.connected_at),
            lastUsedAt: text(row.last_used_at),
          },
        ];
  });
}

/** Ends one connection; its sessions stop on their next request. */
export async function endApplication(id: string): Promise<void> {
  await call('DELETE', `/auth/applications/${encodeURIComponent(id)}`);
}

/* ------------------------------------------------------------ access keys (023) */

export interface AccessKey {
  readonly id: string;
  readonly name: string;
  readonly createdAt: string | null;
  readonly expiresAt: string | null;
  readonly lastUsedAt: string | null;
  /** When a rotated key stops working; `null` for a key that is not ending. */
  readonly revokeAt: string | null;
}

/** A key just issued: the only time its value is ever shown. */
export interface IssuedKey {
  readonly id: string;
  readonly name: string;
  readonly key: string;
  readonly expiresAt: string | null;
}

export const KEY_LIFETIMES = [30, 90, 365] as const;
export const DEFAULT_KEY_DAYS = 90;
/** How long a rotated key may go on working, in seconds; at most 7 days. */
export const ROTATION_GRACE = [
  { seconds: 0, label: 'Stop it now' },
  { seconds: 3600, label: 'For one hour' },
  { seconds: 86_400, label: 'For one day' },
  { seconds: 7 * 86_400, label: 'For seven days' },
] as const;

function issued(body: Record<string, unknown>): IssuedKey {
  return {
    id: text(body.id) ?? '',
    name: text(body.name) ?? '',
    key: text(body.key) ?? '',
    expiresAt: text(body.expires_at),
  };
}

export async function listKeys(): Promise<AccessKey[]> {
  const body = await jsonBody(await call('GET', '/auth/keys'));
  return list(body.keys).flatMap((row) => {
    const id = text(row.id);
    return id === null
      ? []
      : [
          {
            id,
            name: text(row.name) ?? '',
            createdAt: text(row.created_at),
            expiresAt: text(row.expires_at),
            lastUsedAt: text(row.last_used_at),
            revokeAt: text(row.revoke_at),
          },
        ];
  });
}

export async function createKey(request: { name: string; expiresInDays: number }): Promise<IssuedKey> {
  return issued(
    await jsonBody(
      await call('POST', '/auth/keys', { name: request.name, expires_in_days: request.expiresInDays }),
    ),
  );
}

/** A new key in place of this one; the old one works on for `graceSeconds`. */
export async function rotateKey(id: string, graceSeconds: number): Promise<IssuedKey> {
  return issued(
    await jsonBody(
      await call('POST', `/auth/keys/${encodeURIComponent(id)}/rotate`, { grace_seconds: graceSeconds }),
    ),
  );
}

export async function revokeKey(id: string): Promise<void> {
  await call('DELETE', `/auth/keys/${encodeURIComponent(id)}`);
}

/* --------------------------------------------------------- device codes (022) */

export interface DeviceRequest {
  readonly clientName: string;
  readonly userCode: string;
}

/** `XXXX-XXXX` however it was typed: upper case, the dash where it belongs. */
export function normaliseUserCode(typed: string): string {
  const letters = typed.toUpperCase().replace(/[^A-Z0-9]/g, '');
  return letters.length === 8 ? `${letters.slice(0, 4)}-${letters.slice(4)}` : letters;
}

export async function lookupDevice(userCode: string): Promise<DeviceRequest> {
  const body = await jsonBody(
    await call('GET', `/oauth/device?user_code=${encodeURIComponent(normaliseUserCode(userCode))}`),
  );
  return {
    clientName: text(body.client_name) ?? 'An application',
    userCode: text(body.user_code) ?? normaliseUserCode(userCode),
  };
}

export async function answerDevice(userCode: string, approve: boolean): Promise<'approved' | 'denied'> {
  const body = await jsonBody(
    await call('POST', '/oauth/device', { user_code: normaliseUserCode(userCode), approve }),
  );
  return body.status === 'approved' ? 'approved' : 'denied';
}
