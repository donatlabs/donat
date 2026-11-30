import { expect, test } from '@playwright/test';
import { OPERATOR, signIn } from './panel';

/**
 * The engine's newer sign-in features, through the panel's screens against a
 * real engine: a password somebody else knows (ADR api-surfaces/021), a device
 * that signs in with a code (022), connected applications (020) and access
 * keys (023). `e2e/stack.sh` makes `firstday@example.com` with a password the
 * operator typed — without `--no-change-required` — for the first of these.
 */

const FIRSTDAY = { email: 'firstday@example.com', password: OPERATOR.password };
const FIRSTDAY_OWN = 'firstday-chose-this-2026';

test('a password somebody else knows is changed before anything else, then the panel opens', async ({
  page,
}) => {
  await page.goto('/login');
  await page.getByTestId('login-email').fill(FIRSTDAY.email);
  await page.getByTestId('login-password').fill(FIRSTDAY.password);
  await page.getByTestId('login-submit').click();

  // Signed in, but only to choose a new password.
  await expect(page).toHaveURL(/\/password/, { timeout: 30_000 });
  await expect(page.getByTestId('password-change')).toBeVisible();

  // Nothing else opens while it has not: the shell sends it back.
  await page.goto('/users');
  await expect(page).toHaveURL(/\/password/, { timeout: 30_000 });

  // The same password again is refused, and said so.
  await page.getByTestId('password-current').fill(FIRSTDAY.password);
  await page.getByTestId('password-new').fill(FIRSTDAY.password);
  await page.getByTestId('password-submit').click();
  await expect(page.getByTestId('password-new-error')).toContainText(/one you have now/);

  await page.getByTestId('password-new').fill(FIRSTDAY_OWN);
  await page.getByTestId('password-submit').click();

  // Where it was going, and the panel answers now. The list writes the order
  // it opens in (newest first) into its address (ADR platform/008).
  await expect(page).toHaveURL(/\/users(\?[^/]*)?$/, { timeout: 30_000 });
  await expect(page.getByRole('heading', { name: /users/i })).toBeVisible();
});

test('a device without a browser is connected with its code, listed, and ended', async ({
  page,
  request,
}) => {
  const server = await (await request.get('/.well-known/oauth-authorization-server')).json();
  const registered = await request.post(new URL(server.registration_endpoint).pathname, {
    data: {
      client_name: 'E2E Device Agent',
      grant_types: ['urn:ietf:params:oauth:grant-type:device_code', 'refresh_token'],
    },
  });
  expect(registered.status()).toBe(201);
  const clientId: string = (await registered.json()).client_id;
  const pair = await (
    await request.post('/oauth/device_authorization', { form: { client_id: clientId } })
  ).json();
  const userCode: string = pair.user_code;
  expect(userCode).toMatch(/^[A-Z0-9]{4}-[A-Z0-9]{4}$/);

  await signIn(page);
  // Typed the way somebody reads it off a terminal: lower case, no dash.
  await page.goto('/device');
  await page.getByTestId('device-code').fill(userCode.toLowerCase().replace('-', ''));
  await page.getByTestId('device-check').click();
  await expect(page.getByTestId('device-client')).toHaveText('E2E Device Agent', { timeout: 30_000 });
  await expect(page.getByTestId('device-user-code')).toHaveText(userCode);
  await page.getByTestId('device-allow').click();
  await expect(page.getByTestId('device-status')).toContainText(/now acts as you/);

  // The device, still polling, collects a session of the person's.
  const token = await request.post('/oauth/token', {
    form: {
      grant_type: 'urn:ietf:params:oauth:grant-type:device_code',
      device_code: pair.device_code,
      client_id: clientId,
    },
  });
  expect(token.status()).toBe(200);

  // The account lists the connection, and ending it takes it off the list.
  await page.goto('/account');
  const row = page.getByTestId('application').filter({ hasText: 'E2E Device Agent' });
  await expect(row).toBeVisible({ timeout: 30_000 });
  await row.getByRole('button', { name: /^end /i }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'End connection' }).click();
  await expect(row).toHaveCount(0, { timeout: 30_000 });
});

test('an access key is shown once, works as its person, and stops when revoked', async ({
  page,
  playwright,
}) => {
  await signIn(page);
  await page.goto('/account');
  await page.getByTestId('key-new').click();
  await page.getByTestId('key-name').fill(`e2e key ${Date.now()}`);
  await page.getByTestId('key-create').click();
  const value = (await page.getByTestId('key-value').inputValue()).trim();
  expect(value.length).toBeGreaterThan(20);
  // Nothing was copied to a clipboard here, so Done asks before letting it go.
  await page.getByTestId('key-done').click();
  await page.getByTestId('key-close-anyway').click();

  // Listed by name; the value itself is never shown again.
  const name = (await page.getByTestId('key').first().textContent()) ?? '';
  const row = page.getByTestId('key').filter({ hasText: name.match(/e2e key \d+/)?.[0] ?? 'e2e key' });
  await expect(row).toBeVisible();
  await expect(page.getByText(value)).toHaveCount(0);

  // A program with the key, and no cookie, is answered as the person.
  const program = await playwright.request.newContext({ baseURL: page.url().replace(/\/account.*$/, '') });
  const asProgram = () =>
    program.post('/v1/graphql', {
      headers: { authorization: `Bearer ${value}` },
      data: { query: '{ __typename }' },
    });
  expect((await asProgram()).status()).toBe(200);
  expect(JSON.stringify(await (await asProgram()).json())).not.toContain('errors');

  await row.getByRole('button', { name: /^actions for/i }).click();
  await page.getByRole('menuitem', { name: 'Revoke' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Revoke key' }).click();
  // Still listed for a while, as what it is now, with nothing left to do to
  // it: its name still opens it to read, but it has no actions.
  await expect(row).toContainText(/revoked/i, { timeout: 30_000 });
  await expect(row.getByRole('button', { name: /^actions for/i })).toHaveCount(0);
  await expect(row.getByRole('button')).toHaveCount(1);

  // Refused from the next request (the engine remembers a key's standing for a
  // few seconds, so this is waited for, not slept through).
  await expect(async () => {
    const body = JSON.stringify(await (await asProgram()).json());
    expect(body).toMatch(/errors|invalid|expired|revoked/i);
  }).toPass({ timeout: 60_000 });
  await program.dispose();
});

test('the journal shows a refused sign-in, with the address that was typed, to the operator', async ({
  page,
  browser,
}) => {
  // Somebody guessing at an address nobody has.
  const stranger = await browser.newPage();
  const guessed = `nobody-${Date.now()}@example.test`;
  await stranger.goto('/login');
  await stranger.getByTestId('login-email').fill(guessed);
  await stranger.getByTestId('login-password').fill('a guess at a password');
  await stranger.getByTestId('login-submit').click();
  // A refused address and password is said under the password field.
  await expect(stranger.getByTestId('login-password-error')).toBeVisible();
  await stranger.close();

  await signIn(page);
  await page.goto('/journal');
  await expect(page.getByRole('heading', { name: /sign-in journal/i })).toBeVisible();
  // The journal is an activity feed (list-2): an entry per event, by day.
  const feed = page.getByTestId('activity');
  const entry = feed.getByRole('listitem').filter({ hasText: guessed });
  await expect(entry).toContainText(/sign-in refused/i, { timeout: 30_000 });
  // The operator's own sign-in is there too.
  await expect(feed.getByRole('listitem').filter({ hasText: /signed in/i }).first()).toBeVisible();
  // Read-only: the engine writes it, nobody changes it.
  await expect(page.getByRole('link', { name: /new event/i })).toHaveCount(0);
});
