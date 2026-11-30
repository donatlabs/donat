import { expect, test } from '@playwright/test';
import { OPERATOR, scratchEmail, signIn } from './panel';

/**
 * Everything that happens around a login.
 *
 * The screen is this panel's and the login is the engine's, so these are the
 * cases where the two have to agree: what the engine offers and the screen
 * shows, what a refusal means, where the browser goes afterwards — and that
 * the session is a cookie the page never sees.
 */

test('an operator signs in with a password and lands in the panel', async ({ page }) => {
  await signIn(page);

  await expect(page).toHaveURL(/\/users/);
  await expect(page.getByRole('heading', { name: /users/i }).first()).toBeVisible();
});

test('the session is a cookie no script on the page can read', async ({ page, context }) => {
  await signIn(page);

  const session = (await context.cookies()).find((cookie) => cookie.name === 'donat_session');
  expect(session, 'the engine set its session cookie').toBeTruthy();
  expect(session?.httpOnly).toBe(true);
  // …and nothing was put anywhere a script could: the panel holds no credential.
  expect(await page.evaluate(() => document.cookie)).not.toContain('donat_session');
  expect(await page.evaluate(() => JSON.stringify(window.localStorage))).not.toMatch(/eyJ/);
});

test('somebody not signed in is sent to the sign-in screen, and brought back afterwards', async ({
  page,
}) => {
  // The shell redirects out of this page while it is still loading, and
  // Playwright calls an interrupted navigation an error. The interruption is
  // the behaviour under test, so it is the destination that matters.
  await page.goto('/invitations').catch(() => undefined);
  await page.waitForURL(/\/login\?redirect=%2Finvitations/, { timeout: 30_000 });

  await page.getByTestId('login-email').fill(OPERATOR.email);
  await page.getByTestId('login-password').fill(OPERATOR.password);
  await page.getByTestId('login-submit').click();

  await expect(page).toHaveURL(/\/invitations$/, { timeout: 30_000 });
  await expect(page.getByRole('heading', { name: /invitations/i }).first()).toBeVisible();
});

test('a link that asks to come back to another origin is not followed there', async ({ page }) => {
  await page.goto(`/login?redirect=${encodeURIComponent('https://example.org/')}`);
  await page.getByTestId('login-email').fill(OPERATOR.email);
  await page.getByTestId('login-password').fill(OPERATOR.password);
  await page.getByTestId('login-submit').click();

  await page.waitForURL((url) => !url.pathname.startsWith('/login'), { timeout: 30_000 });
  expect(new URL(page.url()).origin).toBe(new URL(test.info().project.use.baseURL!).origin);
});

test('a wrong password says so, and signs nobody in', async ({ page }) => {
  await page.goto('/login');
  await page.getByTestId('login-email').fill(OPERATOR.email);
  await page.getByTestId('login-password').fill('not the password');
  await page.getByTestId('login-submit').click();

  await expect(page.getByTestId('login-password-error')).toContainText(
    /email address or the password is wrong/i,
  );
  await expect(page).toHaveURL(/\/login/);
  // The password it was given is not kept on the page it failed on.
  await expect(page.getByTestId('login-password')).toHaveValue('');
});

test('an address nobody has is answered with the same sentence as a wrong password', async ({
  page,
}) => {
  await page.goto('/login');
  await page.getByTestId('login-email').fill(scratchEmail('nobody'));
  await page.getByTestId('login-password').fill('not the password');
  await page.getByTestId('login-submit').click();

  // Deliberately the same: which of the two it was is not the caller's to
  // learn, and the engine answers both alike.
  await expect(page.getByTestId('login-password-error')).toContainText(
    /email address or the password is wrong/i,
  );
});

test('a refused single sign-on is explained where the engine sends the browser back to', async ({
  page,
}) => {
  // What `/sso/callback` does with a refusal: a redirect here, carrying a code.
  await page.goto('/login?error=not_in_group');

  await expect(page.getByTestId('login-error')).toContainText(/not in the group/i);
  // And the ways in are still on the page to try again with.
  await expect(page.getByTestId('login-submit')).toBeVisible();
});

test('a provider the deployment names is one button, leading to the engine', async ({ page }) => {
  await page.goto('/login');
  await expect(page.getByTestId('login')).toBeVisible();

  const buttons = page.locator('[data-testid^="login-sso-"]');
  test.skip(
    (await buttons.count()) === 0,
    'this deployment names no single sign-on provider, which is how the default stack starts',
  );

  const href = await buttons.first().getAttribute('href');
  expect(href).toMatch(/^\/sso\/login\?provider=[a-z]+&redirect=%2F$/);
});

test('signing out ends the session and the panel asks for one again', async ({ page }) => {
  await signIn(page);
  await page.goto('/account');
  await expect(page.getByTestId('account-email')).toHaveText(OPERATOR.email);

  await page.getByTestId('account-sign-out').click();

  // No session, so the shell sends the browser to the sign-in screen rather
  // than rendering a page whose every request would be refused.
  await page.waitForURL(/\/login/, { timeout: 30_000 });
  await page.goto('/users').catch(() => undefined);
  await page.waitForURL(/\/login\?redirect=%2Fusers/, { timeout: 30_000 });
});

/**
 * Registering is open only where a deployment names the role a new account
 * gets. The default stack does not, and "closed" has to arrive as a sentence
 * rather than as a form that can only fail.
 */
test('registration is closed unless the deployment opens it, and the screen says so', async ({
  page,
}) => {
  await page.goto('/login');
  await expect(page.getByTestId('login')).toBeVisible();
  test.skip(
    (await page.getByTestId('login-signup').count()) > 0,
    'this deployment sets DONAT_AUTH_SIGNUP_ROLE, so registration is open',
  );

  await page.goto('/signup');

  await expect(page.getByTestId('signup-closed')).toContainText(
    /does not let people register themselves/i,
  );
  await expect(page.getByTestId('signup-email')).toHaveCount(0);
});

test('where registration is open, a new account is signed in by the answer that creates it', async ({
  page,
}) => {
  await page.goto('/login');
  await expect(page.getByTestId('login')).toBeVisible();
  const open = page.getByTestId('login-signup');
  test.skip(
    (await open.count()) === 0,
    'this deployment sets no DONAT_AUTH_SIGNUP_ROLE, which is the default',
  );

  await open.click();
  const email = scratchEmail('signup');
  await page.getByTestId('signup-email').fill(email);
  await page.getByTestId('signup-name').fill('E2E Signup');
  await page.getByTestId('signup-password').fill('e2e-signup-passphrase-2026');
  await page.getByTestId('signup-submit').click();

  await page.waitForURL((url) => !url.pathname.startsWith('/signup'), { timeout: 30_000 });

  // The same address again is refused, in a sentence.
  const second = await page.context().browser()!.newContext();
  const again = await second.newPage();
  await again.goto('/signup');
  await again.getByTestId('signup-email').fill(email);
  await again.getByTestId('signup-password').fill('e2e-signup-passphrase-2026');
  await again.getByTestId('signup-submit').click();
  await expect(again.getByTestId('signup-error')).toContainText(/already exists/i);
  await second.close();
});
