import { expect, test } from '@playwright/test';
import {
  OPERATOR_ROLE,
  createPerson,
  invite,
  inviteThroughDialog,
  removePersonByEmail,
  scratchEmail,
  signIn,
} from './panel';

/**
 * The screens the panel serves by default, and one of them written to.
 *
 * Both render a table the engine keeps and the deployment tracks —
 * `donat.auth_user` and `donat.auth_invitation` — under the permissions it
 * granted the operator's role. A screen that loads is worth asserting because
 * the failure it guards against is silent: a column the panel selects and the
 * permission does not grant produces an error inside a card, not a crash.
 */

const SCREENS = [
  { path: '/users', heading: /users/i },
  { path: '/invitations', heading: /invitations/i },
  { path: '/account', heading: /your account/i },
];

test.beforeEach(async ({ page }) => {
  await signIn(page);
});

for (const screen of SCREENS) {
  test(`${screen.path} loads without an error on it`, async ({ page }) => {
    await page.goto(screen.path);

    await expect(page.getByRole('heading', { name: screen.heading }).first()).toBeVisible();
    // The framework renders a refused query as a card saying so. Its absence
    // is the assertion: the engine served the table and the role could see it.
    await expect(page.getByText(/something went wrong/i)).toHaveCount(0);
  });
}

test('both people screens are in the sidebar, and the account is in the user menu', async ({
  page,
}) => {
  await page.goto('/users');

  const sidebar = page.getByRole('navigation').or(page.locator('[data-sidebar]')).first();
  for (const label of ['Users', 'Invitations']) {
    await expect(sidebar.getByText(label, { exact: true }).first()).toBeVisible();
  }

  // The way to one's own account is where somebody looks for themselves.
  await page.locator('[data-sidebar="footer"] button').first().click();
  await page.getByTestId('nav-account').click();
  await expect(page).toHaveURL(/\/account$/);
});

test('a person can be made, opened and removed again', async ({ page }) => {
  const email = scratchEmail('lifecycle');

  try {
    // Inviting makes the person and their link in one step; their page is
    // read by `user_id` — the table has no `id`. A regression there shows up
    // here as "Failed to load record" rather than as a wrong link somewhere.
    await inviteThroughDialog(page, { email, name: 'E2E Lifecycle', role: OPERATOR_ROLE });
    await expect(page.getByText('Invited').first()).toBeVisible({ timeout: 30_000 });
    await expect(page.getByText(/failed to load/i)).toHaveCount(0);
    await expect(page.getByText(email).first()).toBeVisible({ timeout: 30_000 });

    // The Status facet asks the engine through the relationships the list
    // reads a person's state with: somebody just invited is among the
    // Invited, and not among the Active.
    for (const [state, found] of [
      ['Invited', true],
      ['Active', false],
    ] as const) {
      await page.goto('/users');
      await page.getByRole('button', { name: /^status$/i }).click();
      await page.getByRole('menuitemcheckbox', { name: state }).click();
      await page.keyboard.press('Escape');
      await expect(page.getByText(/could not be loaded/i)).toHaveCount(0);
      if (found) await expect(page.getByText(email).first()).toBeVisible({ timeout: 30_000 });
      else {
        // The operator signed in to run this, so the list has rows: the
        // invited person is missing from it, not everybody.
        await expect(page.getByText('operator@example.com').first()).toBeVisible({ timeout: 30_000 });
        await expect(page.getByText(email)).toHaveCount(0);
      }
    }

    await page.goto('/users');
    await expect(page.getByText(email).first()).toBeVisible({ timeout: 30_000 });

    await page.getByText(email).first().click();
    // Delete is under the record's More menu (view-4), and a person's
    // account asks for their name typed before it goes.
    await page.getByRole('button', { name: 'More actions' }).click();
    await page.getByRole('menuitem', { name: 'Delete user' }).click();
    const dialog = page.getByTestId('delete-dialog');
    await dialog.getByRole('textbox').fill('E2E Lifecycle');
    await dialog.getByRole('button', { name: 'Delete user' }).click();
    await page.waitForURL(/\/users$/, { timeout: 30_000 });

    await page.goto('/users');
    await expect(page.getByText(email)).toHaveCount(0, { timeout: 30_000 });
  } finally {
    // A failure anywhere above leaves the person behind, and the next run
    // then starts somewhere this one did not.
    await removePersonByEmail(page, email).catch(() => undefined);
  }
});

test('an invitation says who it is for, and hands over the link to send them', async ({
  page,
  context,
}) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const email = scratchEmail('link');
  const person = await createPerson(page, { email, role: OPERATOR_ROLE });

  try {
    const invitation = await invite(page, person.id);

    await page.goto('/invitations');
    // The person, not the bare `user_id` the row carries.
    await expect(page.getByText(email).first()).toBeVisible({ timeout: 30_000 });

    await page.goto(`/invitations/${invitation.id}`);
    await page.getByRole('button', { name: /copy the link/i }).first().click();

    // This panel's own route, on the origin it is being used from — which is
    // the origin the session cookie will belong to.
    await expect
      .poll(() => page.evaluate(() => navigator.clipboard.readText()), { timeout: 15_000 })
      .toBe(`${new URL(page.url()).origin}/invitation/${invitation.id}`);
  } finally {
    await person.remove();
  }
});
