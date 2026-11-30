import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { expect, type Browser, type Page } from '@playwright/test';

/**
 * The two things every end-to-end test needs: a way in, and a way to arrange
 * the world before it looks at one.
 *
 * Setup goes through the panel's **own** GraphQL, as the signed-in operator,
 * rather than round the back to the database. It is slower and it is the
 * point: the people a deployment lets in are rows of a tracked table under an
 * ordinary permission, so a fixture that can only be made by reaching past
 * that permission would be describing a deployment nobody can run.
 */

/**
 * The operator the default stack ships with.
 *
 * The password is generated per machine by `make env`, so there is no default
 * to hard-code here: it is read out of the repository's own `.env`, which is
 * the file the stack under test was started from. `PANEL_PASSWORD` overrides
 * it for a deployment somewhere else.
 */
function operatorPassword(): string {
  if (process.env.PANEL_PASSWORD) return process.env.PANEL_PASSWORD;
  const env = resolve(import.meta.dirname, '../../../.env');
  const found = existsSync(env)
    ? /^DONAT_ADMIN_PASSWORD=(.*)$/m.exec(readFileSync(env, 'utf8'))?.[1]?.trim()
    : undefined;
  if (!found) {
    throw new Error(
      `no operator password: ${env} has no DONAT_ADMIN_PASSWORD. ` +
        'Run `make env` and start the stack, or set PANEL_PASSWORD.',
    );
  }
  return found;
}

export const OPERATOR = {
  email: process.env.PANEL_EMAIL ?? 'operator@example.com',
  password: operatorPassword(),
};

/**
 * The role the operator holds, which is also the role a fixture needs to be
 * let into the panel: the deployment grants it the two people tables.
 */
export const OPERATOR_ROLE = process.env.PANEL_ROLE ?? 'operator';

/** A password no fixture shares with the operator, and long enough for any policy here. */
export const SCRATCH_PASSWORD = 'e2e-fixture-passphrase-2026';

/**
 * Sign in through the real screen: the panel's own form, posting to the
 * engine's `/auth/login`, which answers with the session cookie.
 *
 * The wait at the end is for the page the form loads afterwards, not for the
 * request: a sign-in that answered 200 and left the browser on the form would
 * be the bug.
 */
export async function signIn(
  page: Page,
  email = OPERATOR.email,
  password = OPERATOR.password,
): Promise<void> {
  await page.goto('/login');
  await page.getByTestId('login-email').fill(email);
  await page.getByTestId('login-password').fill(password);
  await page.getByTestId('login-submit').click();
  await page.waitForURL((url) => !url.pathname.startsWith('/login'), { timeout: 30_000 });
}

/** One GraphQL document, as whoever this page is signed in as. */
export async function gql<T = unknown>(
  page: Page,
  query: string,
  variables: Record<string, unknown> = {},
): Promise<T> {
  const answer = await page.evaluate(
    async ([document, args]) => {
      // No role header: a session the engine issued carries exactly one role,
      // and the engine acts as it.
      const response = await fetch('/v1/graphql', {
        method: 'POST',
        credentials: 'include',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ query: document, variables: args }),
      });
      return response.json();
    },
    [query, variables] as const,
  );
  const body = answer as { data?: T; errors?: Array<{ message: string }> };
  if (body.errors?.length) {
    throw new Error(`GraphQL refused: ${body.errors.map((error) => error.message).join('; ')}`);
  }
  return body.data as T;
}

/** An email nothing else in the suite will collide with. */
export function scratchEmail(what: string): string {
  return `e2e-${what}-${Date.now()}@example.test`;
}

/**
 * Make a person and hand back their id, along with the way to remove them.
 *
 * `role` is deliberately explicit, and may be left out: a test about somebody
 * who may use the panel and a test about somebody nobody gave a role yet
 * differ by exactly this.
 */
export async function createPerson(
  page: Page,
  options: { email: string; role?: string; name?: string },
): Promise<{ id: string; remove: () => Promise<void> }> {
  const created = await gql<{ item: { user_id: string } }>(
    page,
    `mutation ($object: donat_auth_user_insert_input!) {
       item: insert_donat_auth_user_one(object: $object) { user_id }
     }`,
    {
      object: {
        user_email: options.email,
        ...(options.name ? { user_alias: options.name } : {}),
        ...(options.role ? { user_role: options.role } : {}),
      },
    },
  );
  const id = created.item.user_id;
  return {
    id,
    // Their invitations go with them: the table cascades.
    remove: async () => {
      await gql(
        page,
        `mutation ($id: String!) { delete_donat_auth_user_by_pk(user_id: $id) { user_id } }`,
        { id },
      );
    },
  };
}

/** Remove whoever holds an address, if anybody does. For cleaning up after a form. */
export async function removePersonByEmail(page: Page, email: string): Promise<void> {
  await gql(
    page,
    `mutation ($email: String!) {
       delete_donat_auth_user(where: { user_email: { _eq: $email } }) { affected_rows }
     }`,
    { email },
  );
}

/**
 * Invite a person: the second half of letting somebody in. The id that comes
 * back is the secret half of the link they are sent.
 */
export async function invite(page: Page, userId: string): Promise<{ id: string; path: string }> {
  const created = await gql<{ item: { id: string } }>(
    page,
    `mutation ($object: donat_auth_invitation_insert_input!) {
       item: insert_donat_auth_invitation_one(object: $object) { id }
     }`,
    { object: { user_id: userId } },
  );
  return { id: created.item.id, path: `/invitation/${created.item.id}` };
}

/**
 * Invite somebody the way an operator does: the Invite dialog over the people
 * list, then the link it shows. Hands back the link's path and the person.
 */
export async function inviteThroughDialog(
  page: Page,
  { email, name, role }: { email: string; name?: string; role: string },
): Promise<{ path: string; userId: string }> {
  await page.goto('/users');
  await page.getByTestId('list-create').click();
  await expect(page.getByTestId('invite-dialog')).toBeVisible({ timeout: 30_000 });
  await page.getByTestId('invite-email').fill(email);
  if (name) await page.getByTestId('invite-name').fill(name);
  await page.getByTestId('invite-role').click();
  await page.getByRole('option', { name: role, exact: true }).click();
  await page.getByTestId('invite-submit').click();
  const link = await page.getByTestId('sign-in-link').inputValue({ timeout: 30_000 });
  await page.getByTestId('invite-open').click();
  await page.waitForURL(/\/users\/(?!create$)[^/]+$/, { timeout: 30_000 });
  const userId = decodeURIComponent(new URL(page.url()).pathname.split('/').pop()!);
  return { path: new URL(link).pathname, userId };
}

/** Follow an invitation link and choose a password, as the person it was sent to. */
export async function acceptInvitation(
  page: Page,
  path: string,
  password = SCRATCH_PASSWORD,
): Promise<void> {
  await page.goto(path);
  await expect(page.getByTestId('invitation-email')).toBeVisible({ timeout: 30_000 });
  await page.getByTestId('invitation-password').fill(password);
  await page.getByTestId('invitation-submit').click();
}

/**
 * Somebody who can sign in: made, invited, and through the link — in a browser
 * of their own, which is handed back still signed in as them.
 */
export async function personWhoCanSignIn(
  operator: Page,
  browser: Browser,
  what: string,
): Promise<{ email: string; id: string; theirs: Page; remove: () => Promise<void> }> {
  const email = scratchEmail(what);
  const person = await createPerson(operator, { email, role: OPERATOR_ROLE });
  const invitation = await invite(operator, person.id);
  const context = await browser.newContext();
  const theirs = await context.newPage();
  await acceptInvitation(theirs, invitation.path);
  await theirs.waitForURL((url) => !url.pathname.startsWith('/invitation'), { timeout: 30_000 });
  return {
    email,
    id: person.id,
    theirs,
    remove: async () => {
      await context.close();
      await person.remove();
    },
  };
}
