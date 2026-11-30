import { expect, test } from '@playwright/test';
import {
  OPERATOR_ROLE,
  SCRATCH_PASSWORD,
  acceptInvitation,
  createPerson,
  gql,
  invite,
  personWhoCanSignIn,
  removePersonByEmail,
  scratchEmail,
  signIn,
} from './panel';

/**
 * What an operator does to somebody's account, checked by that somebody then
 * using it.
 *
 * An invitation is only really one if the link lets its holder in, a block is
 * only really one if the session it should end stops working, and a changed
 * password is only really changed if the old one is refused. Each of those
 * crosses the panel, the engine's login and the table the people are rows of,
 * so none can be asserted anywhere but here.
 */

test('somebody made and invited from the panel chooses a password at the link and gets in', async ({
  page,
  browser,
}) => {
  await signIn(page);
  const email = scratchEmail('invited');

  try {
    // The person, through the form an operator would use.
    await page.goto('/users/create');
    await page.getByLabel(/^email/i).first().fill(email);
    await page.getByLabel(/^role/i).first().fill(OPERATOR_ROLE);
    await page.getByRole('button', { name: /^create$/i }).first().click();
    // The page the form goes to once the person exists — not the form itself,
    // whose address has the same shape.
    await page.waitForURL(/\/users\/(?!create$)[^/]+$/, { timeout: 30_000 });
    const userId = decodeURIComponent(new URL(page.url()).pathname.split('/').pop()!);

    // The invitation, and the link the panel says to send.
    const invitation = await invite(page, userId);

    const other = await browser.newContext();
    const theirs = await other.newPage();
    await theirs.goto(invitation.path);
    // Whose account it is, before anything is asked for.
    await expect(theirs.getByTestId('invitation-email')).toHaveValue(email, { timeout: 30_000 });
    await theirs.getByTestId('invitation-name').fill('E2E Invited');
    await theirs.getByTestId('invitation-password').fill(SCRATCH_PASSWORD);
    await theirs.getByTestId('invitation-submit').click();

    // Accepting signs them in: no second trip through the sign-in screen.
    await expect(theirs).toHaveURL(/\/users/, { timeout: 30_000 });
    await theirs.goto('/account');
    await expect(theirs.getByTestId('account-email')).toHaveText(email);
    await expect(theirs.getByTestId('account-name')).toHaveText('E2E Invited');
    await other.close();

    // And the password they chose is the one that signs them in next time.
    const later = await browser.newContext();
    const again = await later.newPage();
    await signIn(again, email, SCRATCH_PASSWORD);
    await expect(again).toHaveURL(/\/users/);
    await later.close();
  } finally {
    await removePersonByEmail(page, email);
  }
});

test('an invitation opens once', async ({ page, browser }) => {
  await signIn(page);
  const person = await createPerson(page, { email: scratchEmail('once'), role: OPERATOR_ROLE });

  try {
    const invitation = await invite(page, person.id);

    const first = await browser.newContext();
    const theirs = await first.newPage();
    await acceptInvitation(theirs, invitation.path);
    await theirs.waitForURL((url) => !url.pathname.startsWith('/invitation'), { timeout: 30_000 });
    await first.close();

    // Whoever finds the link afterwards — in a mailbox, in a history — holds
    // nothing: it says so, and asks for no password.
    const second = await browser.newContext();
    const somebodyElse = await second.newPage();
    await somebodyElse.goto(invitation.path);
    await expect(somebodyElse.getByTestId('invitation-closed-reason')).toContainText(
      /does not exist, was already used, or has expired/i,
      { timeout: 30_000 },
    );
    await expect(somebodyElse.getByTestId('invitation-password')).toHaveCount(0);
    await second.close();
  } finally {
    await person.remove();
  }
});

test('an invited account nobody gave a role sets its password and is told what is missing', async ({
  page,
  browser,
}) => {
  await signIn(page);
  // Deliberately no role: this is the account that can prove who it is and
  // still may not act as anything here.
  const email = scratchEmail('norole');
  const person = await createPerson(page, { email });

  try {
    const invitation = await invite(page, person.id);

    const other = await browser.newContext();
    const theirs = await other.newPage();
    await acceptInvitation(theirs, invitation.path);

    // Not an error and not a sign-in: the password is set, the invitation is
    // spent, and there is no session to issue yet.
    await expect(theirs.getByTestId('invitation-closed')).toContainText(/your password is set/i, {
      timeout: 30_000,
    });
    await expect(theirs.getByTestId('invitation-closed-reason')).toContainText(
      /no role on this deployment yet/i,
    );

    // The sign-in screen says the same thing rather than "wrong password".
    await theirs.goto('/login');
    await theirs.getByTestId('login-email').fill(email);
    await theirs.getByTestId('login-password').fill(SCRATCH_PASSWORD);
    await theirs.getByTestId('login-submit').click();
    await expect(theirs.getByTestId('login-error')).toContainText(/no role on this deployment/i);

    // Until somebody gives it one, in the panel.
    await gql(
      page,
      `mutation ($id: String!, $set: donat_auth_user_set_input!) {
         update_donat_auth_user_by_pk(pk_columns: { user_id: $id }, _set: $set) { user_id }
       }`,
      { id: person.id, set: { user_role: OPERATOR_ROLE } },
    );
    await theirs.getByTestId('login-password').fill(SCRATCH_PASSWORD);
    await theirs.getByTestId('login-submit').click();
    await expect(theirs).toHaveURL(/\/users/, { timeout: 30_000 });
    await other.close();
  } finally {
    await person.remove();
  }
});

test('blocking somebody ends the session they hold, and keeps them out', async ({
  page,
  browser,
}) => {
  await signIn(page);
  const person = await personWhoCanSignIn(page, browser, 'blocked');

  try {
    await expect(person.theirs).toHaveURL(/\/users/);

    // Through the form: `Blocked` is a field of a person that exists.
    await page.goto(`/users/${encodeURIComponent(person.id)}/edit`);
    await page.getByLabel(/^blocked/i).first().check();
    await page.getByRole('button', { name: /^save$/i }).first().click();
    // Saving returns to the record that was changed.
    await expect(page).toHaveURL(new RegExp(`/users/${encodeURIComponent(person.id)}$`), { timeout: 30_000 });

    // The engine checks a session against its row, and remembers the answer
    // for a few seconds — so this is waited for, not slept through.
    await expect(async () => {
      await person.theirs.goto('/users').catch(() => undefined);
      await expect(person.theirs).toHaveURL(/\/login/, { timeout: 5_000 });
    }).toPass({ timeout: 60_000 });

    // And the right password no longer opens anything — said to somebody who
    // proved it, in a sentence of its own.
    await person.theirs.getByTestId('login-email').fill(person.email);
    await person.theirs.getByTestId('login-password').fill(SCRATCH_PASSWORD);
    await person.theirs.getByTestId('login-submit').click();
    await expect(person.theirs.getByTestId('login-error')).toContainText(/has been blocked/i);
  } finally {
    await person.remove();
  }
});

test('a password changed on the account screen is the only one that signs in afterwards', async ({
  page,
  browser,
}) => {
  await signIn(page);
  const person = await personWhoCanSignIn(page, browser, 'password');
  const next = 'e2e-changed-passphrase-2026';

  try {
    await person.theirs.goto('/account');
    await expect(person.theirs.getByTestId('account-email')).toHaveText(person.email);

    // The wrong current password changes nothing, and says which one was wrong.
    // settings-9: the card opens on asking.
    await person.theirs.getByTestId('account-change-password').click();
    await person.theirs.getByTestId('account-current-password').fill('not the current one');
    await person.theirs.getByTestId('account-new-password').fill(next);
    await person.theirs.getByTestId('account-repeat-password').fill(next);
    await person.theirs.getByTestId('account-save-password').click();
    await expect(person.theirs.getByTestId('account-current-password-error')).toHaveText(
      'The current password is wrong.',
    );

    await person.theirs.getByTestId('account-current-password').fill(SCRATCH_PASSWORD);
    await person.theirs.getByTestId('account-new-password').fill(next);
    await person.theirs.getByTestId('account-repeat-password').fill(next);
    await person.theirs.getByTestId('account-save-password').click();
    await expect(person.theirs.getByTestId('account-notice')).toContainText(
      /password is changed/i,
    );

    // The browser that changed it is still signed in: the engine answered
    // with a new session for it.
    await person.theirs.goto('/users');
    await expect(person.theirs).toHaveURL(/\/users/);

    const other = await browser.newContext();
    const fresh = await other.newPage();
    await fresh.goto('/login');
    await fresh.getByTestId('login-email').fill(person.email);
    await fresh.getByTestId('login-password').fill(SCRATCH_PASSWORD);
    await fresh.getByTestId('login-submit').click();
    await expect(fresh.getByTestId('login-password-error')).toContainText(
      /email address or the password is wrong/i,
    );
    await signIn(fresh, person.email, next);
    await expect(fresh).toHaveURL(/\/users/);
    await other.close();
  } finally {
    await person.remove();
  }
});

/**
 * A forgotten password, from the link on the sign-in screen to being signed
 * in under a new one. The engine records the link and sends nothing; here it
 * is read the way an operator with nothing delivering links would find it —
 * off the invitations their role may see.
 */
test('a forgotten password is replaced at a link asked for from the sign-in screen', async ({
  page,
  browser,
}) => {
  await page.goto('/login');
  await expect(page.getByTestId('login')).toBeVisible();
  test.skip(
    (await page.getByTestId('login-recover').count()) === 0,
    'this deployment sets no DONAT_AUTH_RECOVERY, which is the default',
  );
  await signIn(page);
  const person = await personWhoCanSignIn(page, browser, 'forgot');
  const next = 'e2e-recovered-passphrase-2026';

  try {
    // Somebody at another browser, who does not know the password.
    const other = await browser.newContext();
    const forgot = await other.newPage();
    await forgot.goto('/login');
    await forgot.getByTestId('login-recover').click();
    await forgot.getByTestId('recover-email').fill(person.email);
    await forgot.getByTestId('recover-submit').click();
    await expect(forgot.getByTestId('recover-sent-message')).toContainText(
      `If an account signs in with a password at ${person.email}`,
    );

    // Asking signed nobody out: the person's own browser is still theirs.
    await person.theirs.goto('/account');
    await expect(person.theirs.getByTestId('account-email')).toHaveText(person.email);

    const found = await gql<{ links: Array<{ id: string }> }>(
      page,
      `query ($id: String!) {
         links: donat_auth_invitation(
           where: { user_id: { _eq: $id }, purpose: { _eq: "recovery" }, accepted_at: { _is_null: true } }
         ) { id }
       }`,
      { id: person.id },
    );
    expect(found.links).toHaveLength(1);

    await forgot.goto(`/invitation/${found.links[0].id}`);
    await expect(forgot.getByTestId('invitation-email')).toHaveValue(person.email, {
      timeout: 30_000,
    });
    await expect(forgot.getByText('Choose a new password')).toBeVisible();
    // They are not asked who they are again.
    await expect(forgot.getByTestId('invitation-name')).toHaveCount(0);
    await forgot.getByTestId('invitation-password').fill(next);
    await forgot.getByTestId('invitation-submit').click();
    await forgot.waitForURL((url) => !url.pathname.startsWith('/invitation'), { timeout: 30_000 });

    // Whoever was signed in under the old password no longer is.
    await person.theirs.goto('/users');
    await person.theirs.waitForURL(/\/login/, { timeout: 30_000 });
    await person.theirs.getByTestId('login-email').fill(person.email);
    await person.theirs.getByTestId('login-password').fill(SCRATCH_PASSWORD);
    await person.theirs.getByTestId('login-submit').click();
    await expect(person.theirs.getByTestId('login-password-error')).toContainText(
      /email address or the password is wrong/i,
    );
    await signIn(person.theirs, person.email, next);
    await expect(person.theirs).toHaveURL(/\/users/);
    await other.close();
  } finally {
    await person.remove();
  }
});

test('a deployment that sends no recovery links says so instead of asking for an address', async ({
  page,
}) => {
  await page.goto('/login');
  await expect(page.getByTestId('login')).toBeVisible();
  test.skip(
    (await page.getByTestId('login-recover').count()) > 0,
    'this deployment sets DONAT_AUTH_RECOVERY, so recovery is open',
  );

  await page.goto('/recover');

  await expect(page.getByTestId('recover-closed-reason')).toContainText(
    /does not send password recovery links/i,
  );
  await expect(page.getByTestId('recover-email')).toHaveCount(0);
});

/**
 * Signing out forgets one browser. Signing out everywhere ends the account's
 * sessions wherever they are held — proved by the other browser, which did
 * nothing and is signed out all the same.
 */
test('signing out everywhere signs the other browser out too', async ({ page, browser }) => {
  await signIn(page);
  const person = await personWhoCanSignIn(page, browser, 'everywhere');

  try {
    const other = await browser.newContext();
    const elsewhere = await other.newPage();
    await signIn(elsewhere, person.email, SCRATCH_PASSWORD);
    await elsewhere.goto('/account');
    await expect(elsewhere.getByTestId('account-email')).toHaveText(person.email);

    await person.theirs.goto('/account');
    await person.theirs.getByTestId('account-sign-out-everywhere').click();
    // It asks first, naming what ends.
    await person.theirs.getByRole('alertdialog').getByRole('button', { name: 'Sign out everywhere' }).click();
    await person.theirs.waitForURL(/\/login/, { timeout: 30_000 });

    await elsewhere.goto('/users');
    await elsewhere.waitForURL(/\/login/, { timeout: 30_000 });

    // It ended sessions, not the account: the same password still gets in.
    await signIn(elsewhere, person.email, SCRATCH_PASSWORD);
    await expect(elsewhere).toHaveURL(/\/users/);
    await other.close();
  } finally {
    await person.remove();
  }
});

test('the form refuses an address that is not one, before the engine has to', async ({ page }) => {
  await signIn(page);

  await page.goto('/users/create');
  await page.getByLabel(/^email/i).first().fill('dawdaw');
  await page.getByRole('button', { name: /^create$/i }).first().click();

  // Nothing was sent, so nothing was made and the form is still the page.
  await expect(page).toHaveURL(/\/users\/create/);
  await expect(page.getByText(/something went wrong/i)).toHaveCount(0);
});
