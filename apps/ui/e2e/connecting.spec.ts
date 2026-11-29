import { createHash, randomBytes } from 'node:crypto';
import { expect, test } from '@playwright/test';
import { OPERATOR, signIn } from './panel';

/**
 * An application being connected — an agent's MCP client signing a person in.
 *
 * The client's half is played here by plain requests, exactly as a client
 * makes them: it is refused at `/mcp`, registers itself, sends the browser to
 * `/oauth/authorize`, and exchanges the code it is answered with. The person's
 * half is the real screen in a real browser. What only an end-to-end run can
 * show is the join between them: that the engine hands the browser to the
 * panel's consent page, that the page's answer comes back as a redirect to
 * the client's own address, and that the token at the end of it opens `/mcp`.
 */

/** Where the pretend client listens. Nothing does; the browser's attempt to go there is what is observed. */
const REDIRECT = 'http://localhost:33418/callback';

const base64url = (bytes: Buffer): string => bytes.toString('base64url');

function pkce(): { verifier: string; challenge: string } {
  const verifier = base64url(randomBytes(32));
  return { verifier, challenge: base64url(createHash('sha256').update(verifier).digest()) };
}

const MCP_HEADERS = {
  accept: 'application/json, text/event-stream',
  'content-type': 'application/json',
  'mcp-protocol-version': '2025-06-18',
};

const listTools = { jsonrpc: '2.0', id: 1, method: 'tools/list', params: {} };

test('an application a person allows is handed a session of theirs', async ({ page, request }) => {
  // 1. The client, with nothing: refused, and told where to look.
  const refused = await request.post('/mcp', { headers: MCP_HEADERS, data: listTools });
  expect(refused.status()).toBe(401);
  expect(refused.headers()['www-authenticate']).toContain('/.well-known/oauth-protected-resource');

  // 2. It finds the authorization server and introduces itself.
  const server = await (await request.get('/.well-known/oauth-authorization-server')).json();
  const registered = await request.post(new URL(server.registration_endpoint).pathname, {
    data: { client_name: 'E2E Agent', redirect_uris: [REDIRECT] },
  });
  expect(registered.status()).toBe(201);
  const clientId: string = (await registered.json()).client_id;

  // 3. It sends the person to approve it. They are signed in already.
  await signIn(page);
  const { verifier, challenge } = pkce();
  const query = new URLSearchParams({
    response_type: 'code',
    client_id: clientId,
    redirect_uri: REDIRECT,
    code_challenge: challenge,
    code_challenge_method: 'S256',
    state: 'e2e-state',
  });
  // The client's address answers nothing here; let the browser "arrive".
  await page.route('http://localhost:33418/**', (route) =>
    route.fulfill({ status: 200, contentType: 'text/plain', body: 'received' }),
  );
  await page.goto(`${new URL(server.authorization_endpoint).pathname}?${query}`);

  // The engine handed the browser to the consent screen, which says who is
  // asking, where the answer goes and whom the application would act as.
  await expect(page).toHaveURL(/\/connect\?/);
  await expect(page.getByTestId('connect-client')).toHaveText('E2E Agent', { timeout: 30_000 });
  await expect(page.getByTestId('connect-destination')).toHaveText('this computer (port 33418)');
  await expect(page.getByTestId('connect-who')).toHaveText(OPERATOR.email);

  // 4. They allow it, and the browser is sent to the client's address with a code.
  const [answer] = await Promise.all([
    page.waitForRequest((sent) => sent.url().startsWith(REDIRECT)),
    page.getByTestId('connect-allow').click(),
  ]);
  const answered = new URL(answer.url());
  expect(answered.searchParams.get('state')).toBe('e2e-state');
  const code = answered.searchParams.get('code');
  expect(code).toBeTruthy();

  // 5. The client — which holds no cookie — turns the code into a token.
  const issued = await request.post(new URL(server.token_endpoint).pathname, {
    form: {
      grant_type: 'authorization_code',
      code: code!,
      client_id: clientId,
      redirect_uri: REDIRECT,
      code_verifier: verifier,
    },
  });
  expect(issued.status()).toBe(200);
  const token: string = (await issued.json()).access_token;

  // 6. And the endpoint that refused it now answers.
  const answeredNow = await request.post('/mcp', {
    headers: { ...MCP_HEADERS, authorization: `Bearer ${token}` },
    data: listTools,
  });
  expect(answeredNow.status()).toBe(200);
  // Answered, not refused: a list, whatever is on it. How many tools a role
  // is given is the deployment's `mcp.yaml`, not the login — the agent stand
  // (`stack.sh up agent`) serves the pet shop's, which gives `operator` none.
  const listed = await answeredNow.json();
  expect(listed.error).toBeUndefined();
  expect(Array.isArray(listed.result.tools)).toBe(true);

  // The code worked once.
  const again = await request.post(new URL(server.token_endpoint).pathname, {
    form: {
      grant_type: 'authorization_code',
      code: code!,
      client_id: clientId,
      redirect_uri: REDIRECT,
      code_verifier: verifier,
    },
  });
  expect(again.status()).toBe(400);
});

test('somebody who is not signed in signs in first and comes back to the same request', async ({
  page,
  request,
}) => {
  const registered = await request.post('/oauth/register', {
    data: { client_name: 'E2E Agent', redirect_uris: [REDIRECT] },
  });
  const clientId: string = (await registered.json()).client_id;
  const query = new URLSearchParams({
    response_type: 'code',
    client_id: clientId,
    redirect_uri: REDIRECT,
    code_challenge: pkce().challenge,
    code_challenge_method: 'S256',
    state: 'e2e-state',
  });

  await page.goto(`/oauth/authorize?${query}`);
  // No session: the consent screen sends them to sign in, remembering where
  // they were going.
  await page.waitForURL(/\/login\?redirect=%2Fconnect/, { timeout: 30_000 });
  await page.getByTestId('login-email').fill(OPERATOR.email);
  await page.getByTestId('login-password').fill(OPERATOR.password);
  await page.getByTestId('login-submit').click();

  // And back, with the request intact and nothing decided for them.
  await expect(page).toHaveURL(/\/connect\?/, { timeout: 30_000 });
  await expect(page.getByTestId('connect-client')).toHaveText('E2E Agent', { timeout: 30_000 });

  // Saying no tells the application so, at its own address.
  await page.route('http://localhost:33418/**', (route) =>
    route.fulfill({ status: 200, contentType: 'text/plain', body: 'received' }),
  );
  const [answer] = await Promise.all([
    page.waitForRequest((sent) => sent.url().startsWith(REDIRECT)),
    page.getByTestId('connect-deny').click(),
  ]);
  const answered = new URL(answer.url());
  expect(answered.searchParams.get('error')).toBe('access_denied');
  expect(answered.searchParams.get('code')).toBeNull();
});

test('an application that is not registered is shown nothing to approve', async ({ page }) => {
  await signIn(page);
  const query = new URLSearchParams({
    response_type: 'code',
    client_id: '0b5c2f0e-7a0e-4f0c-9d55-0d6c1f3d7a11',
    redirect_uri: REDIRECT,
    code_challenge: pkce().challenge,
    code_challenge_method: 'S256',
  });
  // Reached directly, as a link somebody was sent might: the engine itself
  // would have refused this at `/oauth/authorize` and never sent a browser.
  await page.goto(`/connect?${query}`);
  await expect(page.getByTestId('connect-refused-reason')).toContainText(/not registered here/i, {
    timeout: 30_000,
  });
  await expect(page.getByTestId('connect-allow')).toHaveCount(0);
});
