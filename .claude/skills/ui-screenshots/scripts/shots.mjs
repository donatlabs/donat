// Walks every screen of the panel (apps/ui) against a running engine and
// screenshots each one in light, dark and at phone width. Writes the PNGs and
// a manifest.json (key, title, note, group per screen) that gallery.py reads.
//
// Run from apps/ui (Playwright is resolved from the current directory):
//   OUT=<empty dir> node ../../.claude/skills/ui-screenshots/scripts/shots.mjs
//
// Env: BASE (http://localhost:5180), OUT (required), EMAIL, PASS — the
// operator e2e/stack.sh creates. Expects a FRESH `e2e/stack.sh up open agent`
// stand: it seeds three users and one invitation through the screens
// themselves. The agent screens
// are walked as the people stack.sh also creates — staff@example.com (who
// asks), sam@example.com (staff, who has asked nothing), manager@example.com
// (who decides) — after staff's agent has stored two questions and asked for
// three sales that need a manager, over /mcp as any MCP client would; one sale
// is then approved and one rejected through the Approvals screen itself.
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

/** What each screenshot is, for the gallery. `group`: auth | data | shell | agent. */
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
  ['11-user-create-invalid', 'Inviting: refused value', 'The Invite dialog over the list: an address that is not one, and no role chosen, each said under its field.', 'data'],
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
  ['57-invite', 'Inviting a person', 'The Invite dialog (dialog-1): address, name, a role from the ones people here have, and what that role means.', 'data'],
  ['58-invite-link', 'The invitation link', 'Made in the same step: the link to send, a copy button, and until when it works.', 'data'],
  ['59-new-sign-in-link', 'A new sign-in link', 'For somebody already here: said before it is made.', 'data'],
  ['60-new-sign-in-link-made', 'The new link', 'The link and how long it works.', 'data'],
  ['61-block', 'Blocking a person', 'Said before it is done: what stops working and that it can be undone.', 'data'],
  ['62-invite-existing', 'Inviting an address that is here', 'Asked before anything is made: the person already here, and the way to their page.', 'data'],
  ['25-knowledge', 'Knowledge (staff)', 'The knowledge-sources block (workspace-1): counts, filter tabs, worked examples with their source; the rules and the data in the project page’s side cards (workspace-4).', 'agent'],
  ['26-knowledge-call', 'The call behind an example', 'The question, the tool, its arguments as code, and the author’s notes (dialog-1).', 'agent'],
  ['27-knowledge-rules', 'Every rule, whole', 'get_instructions as an agent of the role is handed it, drawn from its Markdown.', 'agent'],
  ['55-knowledge-skill', 'A skill, opened', 'The skills card’s playbook in the dialog block (dialog-1): SKILL.md without its front matter, and its files.', 'agent'],
  ['56-knowledge-skill-file', 'A skill’s supporting file', 'The same dialog on references/what-a-sale-needs.md.', 'agent'],
  ['28-memory', 'Memory (staff)', 'The memory block (workspace-3): what staff’s agent stored over /mcp and the facts it remembered (the newer payment fact replaced the older), read-only, with the command that forgets in a muted note.', 'agent'],
  ['29-memory-empty', 'Memory, nothing stored (another member of staff)', 'Another person of the same role is shown none of it: the empty-section block (empty-section-2).', 'agent'],
  ['30-numbers', 'Numbers (staff)', 'The usage block (workspace-2): one tile per measure, the daily chart stacked by status, the cube card, the table with the engine’s total.', 'agent'],
  ['31-approvals-inbox', 'Approvals inbox (manager)', 'The table block (table-1): the sale that still waits, who asked and the reason they gave when their client asked them, why, until when, Approve and Reject.', 'agent'],
  ['32-approvals-reject', 'Rejecting, with a reason', 'The dialog block (dialog-1): the call in a box, the reason the person who asked will read.', 'agent'],
  ['33-approvals-mine', 'My requests (staff)', 'The activity block (list-2): waiting, approved with what it returned, rejected with the manager’s reason.', 'agent'],
  ['34-approvals-mine-empty', 'My requests, none (another member of staff)', 'Nothing asked yet: the empty-section block.', 'agent'],
  ['35-approvals-inbox-empty', 'Approvals inbox, nothing waits (manager)', 'Before any sale is asked for: the empty-section block.', 'agent'],
  ['36-agent-not-offered', 'A screen the role is not given', 'A manager sent to Knowledge: tools/list publishes it no context tool, so nothing is asked.', 'agent'],
  ['37-mobile-knowledge', 'Phone: Knowledge', 'The examples become a list; the side cards go under them.', 'agent'],
  ['38-mobile-approvals', 'Phone: Approvals inbox', 'Each waiting call as a list row with its two decisions.', 'agent'],
  ['39-mobile-numbers', 'Phone: Numbers', 'Two tiles a row, the chart and the table at phone width.', 'agent'],
  ['40-password-change', 'Choosing your own password', 'A password an operator typed is changed before anything else (sign-in-1 frame).', 'auth'],
  ['41-password-same', 'The same password again', 'Refused under the new-password field: same_password.', 'auth'],
  ['42-device-enter', 'Connecting a device: the code', 'The device page asks for the code a terminal shows (sign-in-1 frame).', 'auth'],
  ['43-device-ready', 'Connecting a device: who asks', 'The same three facts as the consent screen, then Allow or Deny.', 'auth'],
  ['44-device-approved', 'The device is connected', 'What the person sees after allowing it.', 'auth'],
  ['45-key-issued', 'A new access key, shown once', 'The dialog block (dialog-1): the value with a copy button, said to be shown only now.', 'shell'],
  ['46-account-connections', 'Account: applications and keys', 'Two section cards of the account block (account-1): connected applications, access keys.', 'shell'],
  ['47-journal', 'Sign-in journal', 'The table block (table-1), read-only: who, what happened, the address typed, from where, when.', 'data'],
  ['48-journal-event', 'A journal event', 'The record view block (view-4): one event with its details; nothing to edit or delete.', 'data'],
  ['49-user-journal', 'A person’s own journal', 'The person’s page gains a tab for their events, through the journal’s relation to people.', 'data'],
  ['50-calls', 'Call journal: calls (manager)', 'The table-header block (table-header-2) over the table block (table-1): every call in the deployment, who made it, how it ended, how long it took.', 'agent'],
  ['51-calls-totals', 'Call journal: totals per tool (manager)', 'The usage block (workspace-2): tiles from the totals by outcome, then each tool’s calls and share.', 'agent'],
  ['52-calls-settings', 'Call journal: settings (manager)', 'The description-list block (description-list-1): what mcp.yaml declares about the journal, read-only.', 'agent'],
  ['53-calls-own', 'Call journal: own calls only (staff)', 'A role that reads `rows: own`: only the person’s own calls, and the badge says so.', 'agent'],
  ['54-mobile-calls', 'Phone: Call journal', 'At phone width each call is a list row: the call, how long, who and when, the outcome.', 'agent'],
  ['55-unanswered', 'Unanswered questions (manager)', 'Tiles per reason from the dashboard workspace block (workspace-2), then the table-header block (table-header-2) over the table block (table-1): each question staff’s assistant could not answer, why, who asked, what it tried.', 'agent'],
  ['56-mobile-unanswered', 'Phone: Unanswered questions', 'At phone width each question is a list row: the question, who and when, the reason.', 'agent'],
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
async function signIn(page, email = EMAIL) {
  await page.goto(`${BASE}/login`);
  await page.getByTestId('login-email').fill(email);
  await page.getByTestId('login-password').fill(PASS);
  await page.getByTestId('login-submit').click();
  await page.waitForURL((u) => !u.pathname.startsWith('/login'));
  await page.waitForTimeout(800);
}
/** `fullPage` for a screen taller than the window, so nothing below the fold goes unseen. */
/**
 * Invite somebody through the Invite dialog and hand back the link's path.
 * A role nobody has yet is typed under "Another role…".
 */
async function inviteThroughDialog(p, { email, name, role }) {
  await p.goto(`${BASE}/users/create`);
  await p.getByTestId('invite-email').fill(email);
  if (name) await p.getByTestId('invite-name').fill(name);
  await p.getByTestId('invite-role').click();
  const known = p.getByRole('option', { name: role, exact: true });
  if (await known.count()) await known.click();
  else {
    await p.getByRole('option', { name: 'Another role…' }).click();
    await p.getByTestId('invite-role-typed').fill(role);
  }
  await p.getByTestId('invite-submit').click();
  const link = await p.getByTestId('sign-in-link').inputValue();
  await p.getByTestId('invite-done').click();
  return new URL(link).pathname;
}

async function shot(page, name, { fullPage = false } = {}) {
  await page.waitForTimeout(700);
  await page.screenshot({ path: `${OUT}/${name}.png`, fullPage });
}

/** A context signed in as one of the people stack.sh creates. */
async function as(email, theme, width, height) {
  const ctx = await context(theme, width, height);
  const page = await ctx.newPage();
  await signIn(page, email);
  return { ctx, page };
}

/** One MCP tool call with the page's own session, as an MCP client sends it. */
async function mcp(page, name, args) {
  const response = await page.request.post(`${BASE}/mcp`, {
    headers: { accept: 'application/json, text/event-stream', 'mcp-protocol-version': '2025-06-18' },
    data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } },
  });
  const body = await response.json();
  if (!body.result) throw new Error(`${name}: ${JSON.stringify(body)}`);
  // A refused call stops the seeding with the engine's sentence, rather than
  // surfacing later as a screen that waits for rows that never came. A call
  // left waiting for approval is not a refusal (`isError: false`).
  if (body.result.isError) throw new Error(`${name} refused: ${body.result.content?.[0]?.text ?? JSON.stringify(body.result)}`);
  return body.result;
}

/**
 * A call in revision 2026-07-28 from a client that can ask its user, answered
 * the way a person confirming it would: the engine asks first
 * (`input_required`), and the call is made again with the answer.
 */
async function mcpConfirmed(page, name, args, reason) {
  const call = async (responses) => {
    const params = {
      name,
      arguments: args,
      _meta: {
        'io.modelcontextprotocol/protocolVersion': '2026-07-28',
        'io.modelcontextprotocol/clientCapabilities': { elicitation: { form: {} } },
        'io.modelcontextprotocol/clientInfo': { name: 'screenshots', version: '0' },
      },
    };
    if (responses) params.inputResponses = responses;
    const response = await page.request.post(`${BASE}/mcp`, {
      headers: {
        accept: 'application/json, text/event-stream',
        'mcp-protocol-version': '2026-07-28',
        'mcp-method': 'tools/call',
        'mcp-name': name,
      },
      data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params },
    });
    return (await response.json()).result;
  };
  const asked = await call();
  if (asked?.resultType !== 'input_required') throw new Error(`${name} was not asked about: ${JSON.stringify(asked)}`);
  const kept = await call({ approval: { action: 'accept', content: { reason } } });
  if (!kept || kept.isError) throw new Error(`${name} refused: ${JSON.stringify(kept)}`);
  return kept;
}

// Seed: real rows, entered through the screens, so the lists are not empty.
{
  const ctx = await context('light');
  const p = await ctx.newPage();
  await signIn(p);
  // Each through the Invite dialog; Ada accepts hers, so the list has
  // somebody active with a last sign-in beside the people still invited.
  const links = {};
  for (const [email, name, role] of [
    ['ada@example.test', 'Ada Lovelace', 'operator'],
    ['grace@example.test', 'Grace Hopper', 'support'],
    ['linus@example.test', '', 'support'],
  ]) {
    links[email] = await inviteThroughDialog(p, { email, name, role });
  }
  const invitee = await context('light');
  const ip = await invitee.newPage();
  await ip.goto(`${BASE}${links['ada@example.test']}`);
  await ip.getByTestId('invitation-password').fill('ada-chose-this-passphrase-2026');
  await ip.getByTestId('invitation-submit').click();
  await ip.waitForURL((u) => !u.pathname.startsWith('/invitation'));
  await invitee.close();
  // A second link for Grace through the invitations screen, which is still
  // where an operator makes one for somebody by name.
  await p.goto(`${BASE}/invitations/create`);
  await p.waitForTimeout(800);
  await p.locator('#field-user_id').click();
  await p.locator('#field-user_id').fill('grace');
  await p.waitForTimeout(1200);
  await p.getByRole('option').first().click();
  await p.getByRole('button', { name: /^create$/i }).click();
  await p.waitForURL(/\/invitations\/[^/]+$/);
  await ctx.close();
}

// Before anybody has asked for anything: the manager's empty inbox.
for (const theme of ['light', 'dark']) {
  const { ctx, page } = await as('manager@example.com', theme);
  await page.goto(`${BASE}/agent/approvals`);
  await page.getByTestId('approvals-inbox-empty').waitFor();
  await shot(page, `${theme}-35-approvals-inbox-empty`);
  await ctx.close();
}

// Seed the agent screens: staff's agent stores two questions and asks for
// three sales at 400 dollars or more; the manager approves one and rejects
// one through the Approvals screen.
{
  const staff = await as('staff@example.com', 'light');
  await mcp(staff.page, 'store_query', {
    nl_query: 'Which pets cost more than 100 dollars?',
    tool: 'inventory_lookup',
    arguments: { columns: ['id', 'name', 'price'], where: { price: { _gt: 100 } }, order_by: { price: 'desc' } },
    tags: 'inventory,prices',
  });
  await mcp(staff.page, 'store_query', {
    nl_query: 'What did we earn by order status?',
    tool: 'query_cube',
    arguments: { cube: 'order_lines', measures: ['revenue'], dimensions: ['status'] },
    tags: 'sales',
  });
  // Three facts staff told the agent; the third replaces the first.
  // Two questions staff's assistant could not answer, reported as an agent
  // reports them: what the manager reads on the Unanswered screen.
  await mcp(staff.page, 'report_unanswered', {
    question: 'Which supplier do we buy rabbits from, and at what price?',
    reason: 'no_data',
    tried: ['inventory_lookup', 'describe_schema'],
  });
  await mcp(staff.page, 'report_unanswered', {
    question: 'Can a customer return a pet that falls ill in the first week?',
    reason: 'no_knowledge',
    tried: ['get_instructions'],
  });
  for (const [about, topic, fact] of [
    ['customer 42', 'payment', 'Pays by card'],
    ['the Berlin warehouse', 'delivery', 'Takes deliveries on weekdays between 8 and 14'],
    ['customer 42', 'payment', 'Pays by bank transfer, invoice to accounts@example.test'],
  ]) {
    await mcp(staff.page, 'remember_fact', { about, topic, fact });
  }
  const created = await mcp(staff.page, 'inventory_create', {
    objects: [
      { name: 'Luna', category_id: 2, price: 480, status: 'available' },
      { name: 'Max', category_id: 1, price: 650, status: 'available' },
    ],
    returning: ['id', 'price'],
  });
  for (const pet of created.structuredContent.returning) {
    await mcp(staff.page, 'mark_pet_sold', { pet_id: pet.id, price: pet.price });
  }
  // Bella, listed at 420.00 by the shop's own seed: the sale left waiting,
  // asked through a client that asks its user first (spec 017) — staff
  // confirms it and says why, and the manager reads the reason.
  await mcpConfirmed(staff.page, 'mark_pet_sold', { pet_id: 2, price: 420 }, 'The buyer collects on Saturday and pays cash.');
  await staff.ctx.close();

  const manager = await as('manager@example.com', 'light');
  const p = manager.page;
  await p.goto(`${BASE}/agent/approvals`);
  const row = (price) => p.locator('[data-testid="approvals-inbox"] tbody tr', { hasText: new RegExp(`price\\s*${price}`) });
  await row(480).waitFor();
  await row(480).getByRole('button', { name: /^approve/i }).click();
  await row(480).waitFor({ state: 'detached' });
  await row(650).getByRole('button', { name: /^reject/i }).click();
  await p.getByTestId('reject-reason').fill('Max is promised to a breeder; keep him listed.');
  await p.getByTestId('reject-submit').click();
  await row(650).waitFor({ state: 'detached' });
  await manager.ctx.close();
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
  await p.getByRole('button', { name: /^new sign-in link$/i }).click();
  await shot(p, `${theme}-59-new-sign-in-link`);
  await p.getByTestId('new-sign-in-link-make').click();
  await p.getByTestId('sign-in-link').waitFor();
  await shot(p, `${theme}-60-new-sign-in-link-made`);
  await p.keyboard.press('Escape');
  await p.getByTestId('record-more').click();
  await p.getByRole('menuitem', { name: /^block$/i }).click();
  await shot(p, `${theme}-61-block`);
  await p.keyboard.press('Escape');
  await p.getByRole('button', { name: /^delete$/i }).click();
  await shot(p, `${theme}-09-user-delete`);
  await p.keyboard.press('Escape');
  await p.getByRole('link', { name: /^edit$/i }).click();
  await p.waitForURL(/edit$/);
  await shot(p, `${theme}-10-user-edit`);
  await p.goto(`${BASE}/users/create`);
  await p.getByTestId('invite-email').fill('dawdaw');
  await p.getByTestId('invite-submit').click();
  await shot(p, `${theme}-11-user-create-invalid`);
  await p.getByTestId('invite-email').fill('Ada@example.test');
  await p.getByTestId('invite-role').click();
  await p.getByRole('option', { name: 'support', exact: true }).click();
  await p.getByTestId('invite-submit').click();
  await p.getByTestId('invite-existing').waitFor();
  await shot(p, `${theme}-62-invite-existing`);
  await p.getByTestId('invite-email').fill(`${theme}.newcomer@example.test`);
  await p.getByTestId('invite-name').fill(theme === 'light' ? 'Margaret Hamilton' : 'Katherine Johnson');
  await p.getByTestId('invite-role').click();
  await p.getByRole('option', { name: 'support', exact: true }).click();
  await shot(p, `${theme}-57-invite`);
  await p.getByTestId('invite-submit').click();
  await p.getByTestId('sign-in-link').waitFor();
  await shot(p, `${theme}-58-invite-link`);
  await p.getByTestId('invite-done').click();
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

  // A device without a browser: a client registered for the device grant asks
  // for a code, and the person types it on /device.
  const deviceClient = await (
    await p.request.post(`${BASE}${new URL(server.registration_endpoint).pathname}`, {
      data: { client_name: 'Build server', grant_types: ['urn:ietf:params:oauth:grant-type:device_code', 'refresh_token'] },
    })
  ).json();
  const pair = await (
    await p.request.post(`${BASE}/oauth/device_authorization`, { form: { client_id: deviceClient.client_id } })
  ).json();
  await p.goto(`${BASE}/device`);
  await p.getByTestId('device-code').fill(pair.user_code);
  await shot(p, `${theme}-42-device-enter`);
  await p.getByTestId('device-check').click();
  await p.getByTestId('device-client').waitFor();
  await shot(p, `${theme}-43-device-ready`);
  await p.getByTestId('device-allow').click();
  await p.getByTestId('device-status').waitFor();
  await shot(p, `${theme}-44-device-approved`);
  // The device, still polling, collects its session: the connection exists now.
  await p.request.post(`${BASE}/oauth/token`, {
    form: {
      grant_type: 'urn:ietf:params:oauth:grant-type:device_code',
      device_code: pair.device_code,
      client_id: deviceClient.client_id,
    },
  });

  // An access key, its value shown once; then the account with both lists.
  await p.goto(`${BASE}/account`);
  await p.getByTestId('key-new').click();
  await p.getByTestId('key-name').fill(`Nightly report (${theme})`);
  await p.getByTestId('key-create').click();
  await p.getByTestId('key-value').waitFor();
  await shot(p, `${theme}-45-key-issued`);
  await p.getByTestId('key-done').click();
  await p.getByTestId('key').first().waitFor();
  await shot(p, `${theme}-46-account-connections`, { fullPage: true });

  // The sign-in journal: everything above left a row in it.
  await p.goto(`${BASE}/journal`);
  await p.getByRole('heading', { name: /sign-in journal/i }).waitFor();
  await p.waitForTimeout(800);
  await shot(p, `${theme}-47-journal`);
  await p.locator('table tbody tr').first().locator('a').first().click();
  await p.waitForURL(/\/journal\/[^/]+$/);
  await shot(p, `${theme}-48-journal-event`);
  await p.goto(`${BASE}/users`);
  // The row's link, not the same address in the sidebar's user menu.
  await p.locator('table').getByRole('link', { name: 'operator@example.com' }).click();
  await p.waitForURL(/\/users\/[^/]+$/);
  await p.getByRole('tab', { name: /sign-in journal/i }).click();
  await shot(p, `${theme}-49-user-journal`);
  await ctx.close();

  // A password an operator typed (e2e/stack.sh's firstday@example.com): the
  // form, and the refusal of the same password — never submitted for real, so
  // the next theme still finds it unchanged.
  const firstday = await context(theme);
  const fp = await firstday.newPage();
  await fp.goto(`${BASE}/login`);
  await fp.getByTestId('login-email').fill('firstday@example.com');
  await fp.getByTestId('login-password').fill(PASS);
  await fp.getByTestId('login-submit').click();
  await fp.getByTestId('password-current').waitFor({ timeout: 30000 });
  await shot(fp, `${theme}-40-password-change`);
  await fp.getByTestId('password-current').fill(PASS);
  await fp.getByTestId('password-new').fill(PASS);
  await fp.getByTestId('password-repeat').fill(PASS);
  await fp.getByTestId('password-submit').click();
  await fp.getByTestId('password-new-error').waitFor();
  await shot(fp, `${theme}-41-password-same`);
  await firstday.close();

  const phone = await context(theme, 390, 844);
  const mp = await phone.newPage();
  await signIn(mp);
  await mp.goto(`${BASE}/users`);
  await mp.getByText('ada@example.test').first().waitFor();
  await shot(mp, `${theme}-20-mobile-users`);
  await phone.close();

  // The agent screens, as each person who has them.
  {
    const { ctx: sc, page: sp } = await as('staff@example.com', theme);
    await sp.goto(`${BASE}/agent/knowledge`);
    await sp.getByTestId('knowledge-examples').waitFor();
    await sp.getByTestId('knowledge-schema').waitFor();
    await shot(sp, `${theme}-25-knowledge`, { fullPage: true });
    await sp.getByRole('button', { name: /show the call for: which pets have we sold/i }).first().click();
    await sp.getByTestId('call-dialog').waitFor();
    await shot(sp, `${theme}-26-knowledge-call`);
    await sp.keyboard.press('Escape');
    await sp.getByRole('button', { name: /^read all$/i }).first().click();
    await sp.getByTestId('instructions-dialog').waitFor();
    await shot(sp, `${theme}-27-knowledge-rules`);
    await sp.keyboard.press('Escape');
    await sp.getByTestId('knowledge-skill').first().click();
    await sp.getByTestId('skill-dialog').getByText('Selling a pet').waitFor();
    await shot(sp, `${theme}-55-knowledge-skill`);
    await sp.getByTestId('skill-files').getByRole('button', { name: 'references/what-a-sale-needs.md' }).click();
    await sp.getByTestId('skill-dialog').getByText('What a sale needs').waitFor();
    await shot(sp, `${theme}-56-knowledge-skill-file`);
    await sp.keyboard.press('Escape');
    await sp.goto(`${BASE}/agent/memory`);
    await sp.getByTestId('memory-list').waitFor();
    await sp.getByTestId('memory-facts').waitFor();
    await shot(sp, `${theme}-28-memory`, { fullPage: true });
    await sp.goto(`${BASE}/agent/numbers`);
    await sp.getByTestId('numbers-table').waitFor();
    await shot(sp, `${theme}-30-numbers`, { fullPage: true });
    await sp.goto(`${BASE}/agent/approvals`);
    await sp.getByTestId('approvals-mine').waitFor();
    await shot(sp, `${theme}-33-approvals-mine`);
    await sc.close();
  }
  {
    const { ctx: oc, page: op } = await as('sam@example.com', theme);
    await op.goto(`${BASE}/agent/memory`);
    await op.getByTestId('memory-empty').waitFor();
    await shot(op, `${theme}-29-memory-empty`);
    await op.goto(`${BASE}/agent/approvals`);
    await op.getByTestId('approvals-mine-empty').waitFor();
    await shot(op, `${theme}-34-approvals-mine-empty`);
    await oc.close();
  }
  {
    const { ctx: mc, page: mg } = await as('manager@example.com', theme);
    await mg.goto(`${BASE}/agent/approvals`);
    await mg.getByTestId('approvals-inbox').waitFor();
    await shot(mg, `${theme}-31-approvals-inbox`);
    await mg.getByTestId('approvals-inbox').getByRole('button', { name: /^reject/i }).first().click();
    await mg.getByTestId('reject-reason').fill('Bella is reserved for Saturday’s show.');
    await shot(mg, `${theme}-32-approvals-reject`);
    await mg.keyboard.press('Escape');
    await mg.goto(`${BASE}/agent/knowledge`);
    await mg.getByText('Your role is not given this screen').waitFor();
    await shot(mg, `${theme}-36-agent-not-offered`);
    await mc.close();
  }
  {
    const { ctx: pc, page: pp } = await as('staff@example.com', theme, 390, 844);
    await pp.goto(`${BASE}/agent/knowledge`);
    await pp.getByTestId('knowledge-examples-list').waitFor();
    await shot(pp, `${theme}-37-mobile-knowledge`, { fullPage: true });
    await pp.goto(`${BASE}/agent/numbers`);
    await pp.getByTestId('numbers-table').waitFor();
    await shot(pp, `${theme}-39-mobile-numbers`, { fullPage: true });
    await pc.close();
    const { ctx: qc, page: qp } = await as('manager@example.com', theme, 390, 844);
    await qp.goto(`${BASE}/agent/approvals`);
    await qp.getByTestId('approvals-inbox-list').waitFor();
    await shot(qp, `${theme}-38-mobile-approvals`, { fullPage: true });
    await qp.goto(`${BASE}/agent/calls`);
    await qp.getByTestId('journal-call-item').first().waitFor();
    await shot(qp, `${theme}-54-mobile-calls`, { fullPage: true });
    await qp.goto(`${BASE}/agent/unanswered`);
    await qp.getByTestId('unanswered-item').first().waitFor();
    await shot(qp, `${theme}-56-mobile-unanswered`, { fullPage: true });
    await qc.close();
  }
  {
    // The journal: every call above was journalled, a second or so after it.
    const { ctx: jc, page: jp } = await as('manager@example.com', theme);
    await jp.goto(`${BASE}/agent/calls`);
    await jp.getByTestId('journal-call').first().waitFor();
    await shot(jp, `${theme}-50-calls`, { fullPage: true });
    await jp.getByRole('tab', { name: 'Totals' }).click();
    await jp.getByTestId('journal-group').first().waitFor();
    await shot(jp, `${theme}-51-calls-totals`, { fullPage: true });
    await jp.getByRole('tab', { name: 'Settings' }).click();
    await jp.getByTestId('journal-settings').waitFor();
    await shot(jp, `${theme}-52-calls-settings`);
    await jp.goto(`${BASE}/agent/unanswered`);
    await jp.getByTestId('unanswered-row').first().waitFor();
    await shot(jp, `${theme}-55-unanswered`, { fullPage: true });
    await jc.close();
    const { ctx: sc2, page: sp2 } = await as('staff@example.com', theme);
    await sp2.goto(`${BASE}/agent/calls`);
    await sp2.getByTestId('journal-call').first().waitFor();
    await shot(sp2, `${theme}-53-calls-own`, { fullPage: true });
    await sc2.close();
  }
}
await browser.close();

writeFileSync(
  `${OUT}/manifest.json`,
  JSON.stringify(SCREENS.map(([key, title, note, group]) => ({ key, title, note, group })), null, 2),
);
console.log(`${SCREENS.length * 2} screenshots in ${OUT}`);
