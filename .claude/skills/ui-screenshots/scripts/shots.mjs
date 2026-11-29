// Walks every screen of the panel (apps/ui) against a running engine and
// screenshots each one in light, dark and at phone width. Writes the PNGs and
// a manifest.json (key, title, note, group per screen) that gallery.py reads.
//
// Run from apps/ui (Playwright is resolved from the current directory):
//   OUT=<empty dir> node ../../.claude/skills/ui-screenshots/scripts/shots.mjs
//
// Env: BASE (http://localhost:5180), OUT (required), EMAIL, PASS — the
// operator e2e/stack.sh creates. Expects a FRESH database: it seeds three
// users and one invitation through the screens themselves.
//
// When a screen is added to the panel, add a step below AND an entry in
// SCREENS — a screen that is not walked here is a screen nobody looked at.
import { createRequire } from 'node:module';
import { mkdirSync, writeFileSync } from 'node:fs';

const { chromium } = createRequire(`${process.cwd()}/`)('playwright');
const BASE = process.env.BASE ?? 'http://localhost:5180';
const OUT = process.env.OUT;
const EMAIL = process.env.EMAIL ?? 'operator@example.com';
const PASS = process.env.PASS ?? 'e2e-operator-passphrase-2026';
if (!OUT) throw new Error('OUT must name an empty directory');
mkdirSync(OUT, { recursive: true });

/** What each screenshot is, for the gallery. `group`: auth | data | shell. */
const SCREENS = [
  ['01-login', 'Sign in', 'The sign-in pattern: mark, heading, Field inputs, single sign-on as its own button.', 'auth'],
  ['02-login-error', 'Sign in: wrong password', 'The refusal is announced; the password field is cleared.', 'auth'],
  ['03-signup', 'Registration', 'Same frame; the password hint is a FieldDescription.', 'auth'],
  ['04-recover', 'Password recovery', 'One step: an address and a button.', 'auth'],
  ['18-invitation-accept', 'Accepting an invitation', 'The person at the link chooses a password and gets in.', 'auth'],
  ['19-connect', 'Connecting an MCP client', 'Who asks, where the answer goes, under which role. Allow or deny.', 'auth'],
  ['05-users', 'Users: list', 'Table pattern: search, muted header, sorting, row menu, pager.', 'data'],
  ['06-users-row-menu', 'Row menu', 'Open, edit, and the actions a stand declares.', 'data'],
  ['07-users-no-match', 'Search with no match', 'Empty state with a way to clear the search.', 'data'],
  ['08-user', 'A user', 'The record view block (view-4): header, line tabs, summary cards, details column.', 'data'],
  ['09-user-delete', 'Confirming a delete', 'AlertDialog with the destructive action.', 'data'],
  ['10-user-edit', 'Editing', 'The dialog block (dialog-1) over the record; a create-only field is shown read-only.', 'data'],
  ['11-user-create-invalid', 'Creating: refused value', 'The create dialog over the list: error under the field, a sentence above the footer.', 'data'],
  ['12-invitations', 'Invitations: list', 'A related record is shown by its name, not its id.', 'data'],
  ['13-invitation', 'An invitation', 'A record named only by an id is titled by what it is.', 'data'],
  ['14-invitation-create', 'New invitation', 'The create dialog; the user is chosen through a server-searched Combobox.', 'data'],
  ['15-account', 'Your account', 'The account block (account-1): section nav, summary tiles, password and sessions cards.', 'shell'],
  ['16-user-menu', 'User menu', 'Account, theme, sign out.', 'shell'],
  ['17-sidebar-collapsed', 'Collapsed sidebar', 'Icons with tooltips.', 'shell'],
  ['20-mobile-users', 'Phone', 'The name, the status and the row menu on a narrow screen.', 'shell'],
  ['21-users-filter', 'Faceted filter', 'The table block’s dashed filter button for a yes/no field.', 'data'],
  ['22-users-selected', 'Rows selected', 'The table block’s bulk bar: count, clear, delete.', 'data'],
  ['23-user-related', 'Related records', 'The record view block’s tab for the records that point at this one.', 'data'],
  ['24-user-invite', 'Inviting from the person', 'New invitation from a user’s page: the person is filled in and not offered.', 'data'],
];

const browser = await chromium.launch();
async function context(theme, width = 1280, height = 800) {
  const ctx = await browser.newContext({ viewport: { width, height }, colorScheme: theme });
  await ctx.addInitScript((t) => {
    try {
      localStorage.setItem('donat-theme', t);
    } catch {}
  }, theme);
  return ctx;
}
async function signIn(page) {
  await page.goto(`${BASE}/login`);
  await page.getByTestId('login-email').fill(EMAIL);
  await page.getByTestId('login-password').fill(PASS);
  await page.getByTestId('login-submit').click();
  await page.waitForURL((u) => !u.pathname.startsWith('/login'));
  await page.waitForTimeout(800);
}
/** `fullPage` for a screen taller than the window, so nothing below the fold goes unseen. */
async function shot(page, name, { fullPage = false } = {}) {
  await page.waitForTimeout(700);
  await page.screenshot({ path: `${OUT}/${name}.png`, fullPage });
}

// Seed: real rows, entered through the screens, so the lists are not empty.
{
  const ctx = await context('light');
  const p = await ctx.newPage();
  await signIn(p);
  for (const [email, name, role] of [
    ['ada@example.test', 'Ada Lovelace', 'operator'],
    ['grace@example.test', 'Grace Hopper', 'support'],
    ['linus@example.test', '', ''],
  ]) {
    await p.goto(`${BASE}/users/create`);
    await p.getByLabel(/^email/i).fill(email);
    if (name) await p.getByLabel(/^name/i).fill(name);
    if (role) await p.getByLabel(/^role/i).fill(role);
    await p.getByRole('button', { name: /^create$/i }).click();
    await p.waitForURL(/\/users\/[^/]+$/);
  }
  await p.goto(`${BASE}/invitations/create`);
  await p.waitForTimeout(800);
  await p.locator('#field-user_id').click();
  await p.locator('#field-user_id').fill('ada');
  await p.waitForTimeout(1200);
  await p.getByRole('option').first().click();
  await p.getByRole('button', { name: /^create$/i }).click();
  await p.waitForURL(/\/invitations\/[^/]+$/);
  await ctx.close();
}

for (const theme of ['light', 'dark']) {
  const ctx = await context(theme);
  const p = await ctx.newPage();
  await p.goto(`${BASE}/login`);
  await p.waitForTimeout(800);
  await shot(p, `${theme}-01-login`);
  await p.getByTestId('login-email').fill(EMAIL);
  await p.getByTestId('login-password').fill('wrong-password-1234');
  await p.getByTestId('login-submit').click();
  await p.getByTestId('login-error').waitFor();
  await shot(p, `${theme}-02-login-error`);
  await p.goto(`${BASE}/signup`);
  await shot(p, `${theme}-03-signup`);
  await p.goto(`${BASE}/recover`);
  await shot(p, `${theme}-04-recover`);

  await signIn(p);
  await p.goto(`${BASE}/users`);
  await p.getByText('ada@example.test').waitFor();
  await shot(p, `${theme}-05-users`);
  await p.getByRole('button', { name: /actions for ada/i }).click();
  await shot(p, `${theme}-06-users-row-menu`);
  await p.keyboard.press('Escape');
  await p.getByRole('button', { name: /^blocked/i }).click();
  await shot(p, `${theme}-21-users-filter`);
  await p.keyboard.press('Escape');
  await p.getByRole('checkbox', { name: /select ada/i }).click();
  await p.getByRole('checkbox', { name: /select grace/i }).click();
  await shot(p, `${theme}-22-users-selected`);
  await p.getByRole('button', { name: /^clear$/i }).click();
  await p.getByRole('searchbox').fill('zzz');
  await p.waitForTimeout(1200);
  await shot(p, `${theme}-07-users-no-match`);
  await p.goto(`${BASE}/users`);
  await p.getByText('ada@example.test').click();
  await p.waitForURL(/\/users\/[^/]+$/);
  await shot(p, `${theme}-08-user`, { fullPage: true });
  await p.getByRole('tab', { name: /invitations/i }).click();
  await shot(p, `${theme}-23-user-related`);
  await p.getByRole('tab', { name: /overview/i }).click();
  await p.getByRole('button', { name: /new invitation/i }).first().click();
  await shot(p, `${theme}-24-user-invite`);
  await p.keyboard.press('Escape');
  await p.getByRole('button', { name: /^delete$/i }).click();
  await shot(p, `${theme}-09-user-delete`);
  await p.keyboard.press('Escape');
  await p.getByRole('link', { name: /^edit$/i }).click();
  await p.waitForURL(/edit$/);
  await shot(p, `${theme}-10-user-edit`);
  await p.goto(`${BASE}/users/create`);
  await p.getByLabel(/^email/i).fill('dawdaw');
  await p.getByRole('button', { name: /^create$/i }).click();
  await shot(p, `${theme}-11-user-create-invalid`);
  await p.goto(`${BASE}/invitations`);
  await p.waitForTimeout(1200);
  await shot(p, `${theme}-12-invitations`);
  await p.locator('table tbody tr').first().locator('a').first().click();
  await p.waitForURL(/\/invitations\/[^/]+$/);
  const invitationId = p.url().split('/').pop();
  await shot(p, `${theme}-13-invitation`);
  await p.goto(`${BASE}/invitations/create`);
  await shot(p, `${theme}-14-invitation-create`);
  await p.goto(`${BASE}/account`);
  await shot(p, `${theme}-15-account`, { fullPage: true });
  await p.locator('[data-sidebar="footer"] button').first().click();
  await shot(p, `${theme}-16-user-menu`);
  await p.keyboard.press('Escape');
  await p.goto(`${BASE}/users`);
  await p.getByTestId('sidebar-trigger').click();
  await shot(p, `${theme}-17-sidebar-collapsed`);

  // Signed out, in its own context: the invitation link as the invitee sees it.
  const guest = await context(theme);
  const gp = await guest.newPage();
  await gp.goto(`${BASE}/invitation/${invitationId}`);
  await shot(gp, `${theme}-18-invitation-accept`);
  await guest.close();

  // The consent screen, reached the way an MCP client sends the browser there.
  const server = await (await p.request.get(`${BASE}/.well-known/oauth-authorization-server`)).json();
  const client = await (
    await p.request.post(`${BASE}${new URL(server.registration_endpoint).pathname}`, {
      data: { client_name: 'Claude Desktop', redirect_uris: ['http://localhost:33418/callback'] },
    })
  ).json();
  const query = new URLSearchParams({
    response_type: 'code',
    client_id: client.client_id,
    redirect_uri: 'http://localhost:33418/callback',
    code_challenge: 'E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM',
    code_challenge_method: 'S256',
    state: 's',
  });
  await p.goto(`${BASE}${new URL(server.authorization_endpoint).pathname}?${query}`);
  await p.getByTestId('connect-client').waitFor({ timeout: 20000 }).catch(() => {});
  await shot(p, `${theme}-19-connect`);
  await ctx.close();

  const phone = await context(theme, 390, 844);
  const mp = await phone.newPage();
  await signIn(mp);
  await mp.goto(`${BASE}/users`);
  await mp.getByText('ada@example.test').first().waitFor();
  await shot(mp, `${theme}-20-mobile-users`);
  await phone.close();
}
await browser.close();

writeFileSync(
  `${OUT}/manifest.json`,
  JSON.stringify(SCREENS.map(([key, title, note, group]) => ({ key, title, note, group })), null, 2),
);
console.log(`${SCREENS.length * 2} screenshots in ${OUT}`);
