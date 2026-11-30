// Walks every screen of the panel (apps/ui) against a running engine and
// screenshots each one in light, dark and at phone width. Writes the PNGs and
// a manifest.json (key, title, note, group per screen) that gallery.py reads.
//
// Run from apps/ui (Playwright is resolved from the current directory):
//   OUT=<empty dir> node ../../.claude/skills/ui-screenshots/scripts/shots.mjs
//
// Env: BASE (http://localhost:5180), OUT (required), EMAIL, PASS — the
// operator e2e/stack.sh creates; PG_CONTAINER and E2E_DATABASE, as given to
// stack.sh, for the one state written to the database (approved, not sent).
// Servers and Connections expect the stand to publish an MCP server `jira`
// and a connector `salesforce` that each person connects (`connect: person`)
// at an OAuth provider that answers, so the walk can connect and disconnect.
// A person's Calls tab and Provisioning's activity expect the journal to be
// published to `operator` with `rows: shared`; Provisioning's groups expect
// scim.yaml to declare groups and `provisioner` to write `user_role` (the walk
// invites scim@example.test as `provisioner` and provisions over /scim/v2
// with that session). Expects a FRESH `e2e/stack.sh up open agent`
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
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, writeFileSync } from 'node:fs';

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
  ['02-login-error', 'Sign in: wrong password', 'The refusal is said under the password field it is about.', 'auth'],
  ['03-signup', 'Registration', 'Same frame; the password hint is a FieldDescription.', 'auth'],
  ['04-recover', 'Password recovery', 'One step: an address and a button.', 'auth'],
  ['18-invitation-accept', 'Accepting an invitation', 'The person at the link chooses a password and gets in.', 'auth'],
  ['19-connect', 'Connecting an MCP client', 'Who asks, where the answer goes, under which role. Allow or deny.', 'auth'],
  ['05-users', 'Users: list', 'Table pattern: search, muted header, sorting, row menu, pager.', 'data'],
  ['06-users-row-menu', 'Row menu', 'Open, edit, and the actions a stand declares.', 'data'],
  ['07-users-no-match', 'Search with no match', 'Empty state with a way to clear the search.', 'data'],
  ['08-user', 'A user', 'The record view block (view-4): header, line tabs, summary cards, details column.', 'data'],
  ['09-user-delete', 'Confirming a delete', 'From the record’s More (⋯) menu: dialog-1’s destructive panel, asking for the person’s name before it deletes.', 'data'],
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
  ['79-invite', 'Inviting a person', 'The Invite dialog (dialog-1): address, name, a role from the ones people here have, and what that role means.', 'data'],
  ['80-invite-link', 'The invitation link', 'Made in the same step: the link to send, a copy button, and until when it works.', 'data'],
  ['81-new-sign-in-link', 'A new sign-in link', 'For somebody already here: said before it is made.', 'data'],
  ['82-new-sign-in-link-made', 'The new link', 'The link and how long it works.', 'data'],
  ['83-block', 'Blocking a person', 'Said before it is done: what stops working and that it can be undone.', 'data'],
  ['85-users-invited', 'People still invited', 'table-1’s Status facet on a state worked out from related rows: Invited, Invitation expired, Active, Blocked, each a condition the engine answers.', 'data'],
  ['84-invite-existing', 'Inviting an address that is here', 'Asked before anything is made: the person already here, and the way to their page.', 'data'],
  ['86-overview', 'Agent overview (manager)', 'The usage dashboard block (workspace-2): what waits as workspace-1’s attention bar, tiles that link to their screens, calls per day by outcome, the most used tools, the latest unanswered questions.', 'agent'],
  ['87-overview-staff', 'Agent overview (staff)', 'The same page for a role with knowledge and memory: its own requests, its own calls, what its agent is given and kept, and a question to try.', 'agent'],
  ['25-knowledge', 'Knowledge (staff)', 'The knowledge-sources block (workspace-1): a line tab per kind of knowledge, each with its count; the worked examples with their source and how often their tool was called.', 'agent'],
  ['26-knowledge-call', 'The call behind an example', 'The question, the tool, its arguments as code, the author’s notes, its file to copy, a link to copy and the calls of its tool (dialog-1).', 'agent'],
  ['27-knowledge-rules', 'Every rule, as rows', 'The Rules tab: the description-list block (description-list-1), each rule’s id beside it, one shown whole.', 'agent'],
  ['88-knowledge-skills', 'Skills, as a table', 'The Skills tab: the table block (table-1) with each skill’s files and size.', 'agent'],
  ['55-knowledge-skill', 'A skill, opened', 'The dialog block (dialog-1): its size, its URI to copy, SKILL.md without its front matter, its files as line tabs.', 'agent'],
  ['56-knowledge-skill-file', 'A skill’s supporting file', 'The same dialog on references/what-a-sale-needs.md.', 'agent'],
  ['89-knowledge-data', 'The data, as a table', 'The Data tab: the table block (table-1) of the tables and cubes the role’s tools reach.', 'agent'],
  ['90-knowledge-try', 'Try a question (staff)', 'agent-3’s composer and its result attachments: the examples an agent of the role would recall, with their scores, the data it would be handed, and the questions tried in this visit.', 'agent'],
  ['28-memory', 'Memory (staff)', 'The memory block (workspace-3): the questions staff’s agent stored over /mcp, a tab each for questions and facts under one search, read-only, with the command that forgets in a muted note.', 'agent'],
  ['91-memory-facts', 'Memory: facts by subject (staff)', 'The Facts tab: a chip per subject over the facts grouped by what they are about (the newer payment fact replaced the older).', 'agent'],
  ['92-memory-inspector', 'Memory: a stored question opened (staff)', 'agent-8’s inspector beside the list: the words, the tool, the arguments to copy, its id, and the ways on — Knowledge’s Try and the calls of its tool.', 'agent'],
  ['29-memory-empty', 'Memory, nothing stored (another member of staff)', 'Another person of the same role is shown none of it: the empty-section block (empty-section-2).', 'agent'],
  ['30-numbers', 'Numbers (staff)', 'The usage block (workspace-2): one tile per measure, the daily chart stacked by status, the cube card, the table with the engine’s total.', 'agent'],
  ['31-approvals-inbox', 'Approvals inbox (manager)', 'Stat tiles (workspace-2) over the table block (table-1): the sale that still waits, who asked and the reason they gave when their client asked them, why, until when, Approve and Reject.', 'agent'],
  ['93-approvals-confirm', 'Approving from a row', 'dialog-1’s panel (ConfirmDialog): the call in a box, and that it runs once, now, as the person who asked.', 'agent'],
  ['94-approvals-inspector', 'Approvals: one call opened (manager)', 'agent-8’s inspector: who asked, when, until when and why first, then their reason and the arguments, the decision kept in its footer.', 'agent'],
  ['32-approvals-reject', 'Rejecting, with a reason', 'The dialog block (dialog-1): the call in a box, the reason the person who asked will read.', 'agent'],
  ['33-approvals-mine', 'My requests (staff)', 'The activity block (list-2): waiting, approved with what it returned, rejected with the manager’s reason.', 'agent'],
  ['34-approvals-mine-empty', 'My requests, none (another member of staff)', 'Nothing asked yet: the empty-section block.', 'agent'],
  ['35-approvals-inbox-empty', 'Approvals inbox, nothing waits (manager)', 'Before any sale is asked for: the empty-section block.', 'agent'],
  ['36-agent-not-offered', 'A screen the role is not given', 'A manager sent to Knowledge: tools/list publishes it no context tool, so nothing is asked.', 'agent'],
  ['37-mobile-knowledge', 'Phone: Knowledge', 'The tabs become a select; the examples become a list.', 'agent'],
  ['95-mobile-overview', 'Phone: Agent overview (manager)', 'Two tiles a row, the chart, then the cards one under another.', 'agent'],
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
  ['50-calls', 'Call journal: calls (manager)', 'The table-header block (table-header-2) over the table block (table-1): every call in the deployment, who made it, how it ended, how long it took; the attention bar says what waits for the manager.', 'agent'],
  ['51-calls-totals', 'Call journal: totals per tool (manager)', 'The usage block (workspace-2): tiles from the totals by outcome, then each tool’s calls and share.', 'agent'],
  ['52-calls-settings', 'Call journal: settings (manager)', 'The description-list block (description-list-1): what mcp.yaml declares about the journal, read-only.', 'agent'],
  ['53-calls-own', 'Call journal: own calls only (staff)', 'A role that reads `rows: own`: only the person’s own calls, and the badge says so.', 'agent'],
  ['54-mobile-calls', 'Phone: Call journal', 'At phone width each call is a list row: the call, how long, who and when, the outcome.', 'agent'],
  ['55-unanswered', 'Unanswered questions (manager)', 'Tiles per reason from the dashboard workspace block (workspace-2), then the table-header block (table-header-2) over the table block (table-1): each question staff’s assistant could not answer, why, who asked, what it tried.', 'agent'],
  ['56-mobile-unanswered', 'Phone: Unanswered questions', 'At phone width each question is a list row: the question, who and when, the reason.', 'agent'],
  ['57-user-delete-typed', 'Confirming a delete: the name typed', 'dialog-1’s destructive panel (ConfirmDialog): a person’s account asks for their name typed before Delete user is offered.', 'data'],
  ['58-users-bulk-delete', 'Deleting several', 'The same dialog from the table block’s bulk bar: what goes, listed, and how many typed.', 'data'],
  ['59-invitation-link', 'The invitation link, shown once', 'The dialog block (dialog-1) right after creating: the link in a bordered copy field, said to be for one person.', 'data'],
  ['45b-key-close-question', 'Closing before the key is copied', 'The issued-key dialog (dialog-1) asks “Close without copying?” with a destructive Close and Go back.', 'shell'],
  ['61-calls-inspector', 'Call journal: one call opened (manager)', 'agent-8’s inspector beside the table block: the call whole, its arguments as code, who, how it ended, how long.', 'agent'],
  ['62-unanswered-inspector', 'Unanswered: one question opened (manager)', 'agent-8’s inspector beside the table block: the question whole, why, who asked, what was tried.', 'agent'],
  ['63-servers', 'Servers (staff)', 'The connectors block (agent-5): the servers in a column with a status line, the first one’s detail beside it.', 'agent'],
  ['64-server-not-connected', 'A server, your account not connected (staff)', 'agent-5’s detail for jira: facts in a bordered list, the connect panel, the tools grouped Read / Write.', 'agent'],
  ['65-server-connect-confirm', 'Connecting your account at a server', 'Where /connect/jira lands: an Alert naming who is signed in, Continue to jira or Cancel.', 'agent'],
  ['66-server-connected', 'A server, connected (staff)', 'Back from the provider: the outcome Alert, the Connected badge, the account calls go out as, Disconnect in agent-5’s footer.', 'agent'],
  ['67-server-disconnect', 'Disconnecting from a server', 'dialog-1’s destructive panel (ConfirmDialog): the account and what stops.', 'agent'],
  ['68-mobile-servers', 'Phone: Servers', 'agent-5 at phone width: the list alone, a chevron on each row.', 'agent'],
  ['69-mobile-server', 'Phone: a server', 'agent-5 at phone width: the detail alone, with Back to all servers.', 'agent'],
  ['70-connections', 'Connections (staff)', 'The connectors block (agent-5): the apps processes use with the person’s own account, grouped by connected or not.', 'agent'],
  ['71-connection-not-connected', 'A connection, not connected (staff)', 'agent-5’s detail for salesforce: which processes use it, and the connect panel.', 'agent'],
  ['72-connection-connect-confirm', 'Connecting your account at an app', 'Where /connect/salesforce lands: an Alert naming who is signed in, Continue or Cancel.', 'agent'],
  ['73-connection-connected', 'A connection, connected (staff)', 'Back from the provider: the outcome Alert, the Connected badge, the account, Disconnect in agent-5’s footer.', 'agent'],
  ['74-connection-disconnect', 'Disconnecting an app', 'dialog-1’s destructive panel (ConfirmDialog): the account and what stops.', 'agent'],
  ['75-mobile-connections', 'Phone: Connections', 'agent-5 at phone width: the list alone.', 'agent'],
  ['76-mobile-connection', 'Phone: a connection', 'agent-5 at phone width: the detail alone, with Back.', 'agent'],
  ['77-provisioning', 'Settings: Provisioning (operator)', 'The webhooks settings block (settings-11): the SCIM endpoint card, what the provider can do, the Groups card mapping directory groups to roles.', 'shell'],
  ['78-approvals-not-sent', 'My requests: approved, and not sent (staff)', 'The activity block (list-2): a request approved but not sent, said in the destructive box with the engine’s reason.', 'agent'],
  ['96-users-role-filter', 'Users: the Role facet', 'table-1’s dashed faceted filter over the roles people here already have (read once with distinct_on), one ticked.', 'data'],
  ['97-invitations-expiry', 'Invitations: the expiry in words', 'table-1’s list, opened on the links still waiting: “Expires in 7 days” in words, the exact moment in its tooltip.', 'data'],
  ['98-invitation-other-session', 'An invitation link, opened while signed in as someone else', 'The sign-in-1 frame says whose session this browser holds before the link is used.', 'auth'],
  ['99-key-snippets', 'A new access key: connect an AI client', 'dialog-1 with settings-11’s tabs over a code block: a ready-to-paste snippet per client (here curl), each with its copy button.', 'shell'],
  ['100-key-inspector', 'Account: one key opened', 'agent-8’s inspector beside the keys card: the key’s lifecycle, when it was last used, Replace and Revoke.', 'shell'],
  ['101-journal-range', 'Sign-in journal: a period picked', 'The activity block (list-2) with workspace-2’s period select: the last 24 hours, grouped by day.', 'data'],
  ['102-journal-reason', 'Sign-in journal: why a sign-in was refused', 'A refused sign-in says why in its entry: “Sign-in refused · wrong password”.', 'data'],
  ['103-journal-inspector', 'Sign-in journal: an entry opened', 'agent-8’s inspector beside the feed (?event=): the refused sign-in whole, its reason in words.', 'data'],
  ['104-user-keys', 'A person’s access keys', 'The record view block’s (view-4) Access keys tab: the keys that act as them, each with its status.', 'data'],
  ['105-user-calls', 'A person’s calls', 'The record view block’s Calls tab as workspace-2: period, stat tiles, calls per day, top tools and the newest calls, each a way into Calls filtered to them.', 'data'],
  ['106-numbers-range', 'Numbers: a period, with the previous one', 'workspace-2’s period select on the last 7 days: each tile compares with the 7 days before.', 'agent'],
  ['107-numbers-filter-chip', 'Numbers: narrowed by a value', 'A value clicked in the table narrows the numbers; the chip says to what, and its × removes it.', 'agent'],
  ['108-numbers-add-filter', 'Numbers: Add filter', 'table-1’s faceted filter as a popover: a dimension, then one of its top values by the first measure.', 'agent'],
  ['109-calls-filters', 'Call journal: the filters sheet (manager)', 'table-header-1’s Filters, as a right-hand sheet: outcome, tool, person, role and surface, only what was called in the window.', 'agent'],
  ['110-calls-chips', 'Call journal: filters on (manager)', 'The filters applied, as removable chips over the table, with Clear all; the Filters button counts them.', 'agent'],
  ['111-calls-deep-link', 'Call journal: opened from a link (manager)', '/agent/calls?tool=…&subject=…: one tool’s calls by one person, said by the chips.', 'agent'],
  ['112-calls-totals-dashboard', 'Call journal: totals per person (manager)', 'The dashboard block (workspace-2): tiles by outcome, calls per day stacked by outcome, then the calls per person.', 'agent'],
  ['113-unanswered-charts', 'Unanswered: per day and per person (manager)', 'Questions per day stacked by reason, then who is left without answers, each person a way into their questions.', 'agent'],
  ['114-servers-header', 'Servers: the header (staff)', 'section-header-3’s count badge and the “Declared in mcp.yaml” badge, its tooltip saying how it changes.', 'agent'],
  ['115-server-tool-arguments', 'Servers: a tool’s arguments (staff)', 'description-list-2 behind a disclosure: each argument’s name, its type, whether it is required.', 'agent'],
  ['116-server-stats', 'Servers: a server’s week (staff)', 'workspace-2’s stat tiles from the journal: calls, refused, failed and the average time over the last 7 days (none counted on this stand: no server answers at 127.0.0.1:18777).', 'agent'],
  ['117-account-connected-accounts', 'Account: connected accounts (staff)', 'A section card of the account block (account-1): the person’s accounts at servers and apps, not connected first, each with Manage.', 'shell'],
  ['118-provisioning-steps', 'Provisioning: the steps (operator)', 'settings-11 with its numbered steps opened: declare it, issue the provider’s key, give it the URL.', 'shell'],
  ['119-provisioning-activity', 'Provisioning: recent activity (operator)', 'workspace-2’s tiles over the provider’s SCIM calls of the last 30 days, each operation a way into its calls.', 'shell'],
  ['120-settings-assistants', 'Settings: Assistants, Claude Code (operator)', 'settings-11: the MCP endpoint, one client per tab with a numbered setup, then the prompts to paste into any assistant.', 'shell'],
  ['121-settings-assistants-desktop', 'Settings: Assistants, Claude Desktop', 'The same card on its Claude Desktop tab.', 'shell'],
  ['122-settings-assistants-cursor', 'Settings: Assistants, Cursor', 'The same card on its Cursor tab.', 'shell'],
  ['123-settings-assistants-other', 'Settings: Assistants, other clients', 'The same card on its Other clients tab.', 'shell'],
  ['124-settings-sign-in', 'Settings: Sign-in (operator)', 'settings-11’s cards: how people sign in, single sign-on and its callback, and how assistants sign in.', 'shell'],
  ['125-mobile-settings-assistants', 'Phone: Settings, Assistants', 'At phone width the client tabs become a select.', 'shell'],
  ['126-mobile-settings-sign-in', 'Phone: Settings, Sign-in', 'The cards one under another at phone width.', 'shell'],
  ['127-mobile-provisioning', 'Phone: Settings, Provisioning', 'The endpoint, the steps and the activity at phone width.', 'shell'],
  ['128-mobile-calls-filters', 'Phone: the Calls filters sheet', 'The sheet takes the whole width.', 'agent'],
  ['129-mobile-user-calls', 'Phone: a person’s calls', 'The Calls tab at phone width: tiles two a row, the chart, the tools.', 'data'],
  ['130-mobile-key-inspector', 'Phone: one key opened', 'The inspector at phone width.', 'shell'],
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
  // A whole page from its top: scrolled, the fixed sidebar is drawn where the
  // window was, halfway down the picture.
  if (fullPage) await page.evaluate(() => window.scrollTo(0, 0));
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
  // An identity provider's account (scim.yaml's `provisioner`), invited and
  // signed in like anybody, then provisioning over /scim/v2 as a provider
  // does: a person created and renamed, put in a group, and one call refused
  // — what Provisioning's recent activity counts.
  const scimLink = await inviteThroughDialog(p, { email: 'scim@example.test', name: 'Identity provider', role: 'provisioner' });
  const provider = await context('light');
  const pp = await provider.newPage();
  await pp.goto(`${BASE}${scimLink}`);
  await pp.getByTestId('invitation-password').fill('provider-chose-this-passphrase-2026');
  await pp.getByTestId('invitation-submit').click();
  await pp.waitForURL((u) => !u.pathname.startsWith('/invitation'));
  const scim = async (method, path, data) => {
    const response = await pp.request.fetch(`${BASE}/scim/v2${path}`, {
      method,
      headers: { 'content-type': 'application/scim+json' },
      ...(data ? { data } : {}),
    });
    return { status: response.status(), body: await response.json().catch(() => null) };
  };
  const created = await scim('POST', '/Users', {
    schemas: ['urn:ietf:params:scim:schemas:core:2.0:User'],
    userName: 'joan@example.test',
    name: { formatted: 'Joan Clarke' },
    emails: [{ value: 'joan@example.test', primary: true }],
    active: true,
  });
  if (created.status !== 201) throw new Error(`SCIM create: ${created.status} ${JSON.stringify(created.body)}`);
  await scim('PATCH', `/Users/${encodeURIComponent(created.body.id)}`, {
    schemas: ['urn:ietf:params:scim:api:messages:2.0:PatchOp'],
    Operations: [{ op: 'replace', path: 'displayName', value: 'Joan Murray' }],
  });
  const groups = await scim('GET', '/Groups');
  const support = groups.body?.Resources?.find((group) => group.displayName === 'Support');
  if (support) {
    await scim('PATCH', `/Groups/${encodeURIComponent(support.id)}`, {
      schemas: ['urn:ietf:params:scim:api:messages:2.0:PatchOp'],
      Operations: [{ op: 'add', path: 'members', value: [{ value: created.body.id }] }],
    });
  }
  // Groups are declared, never made by a provider: refused.
  await scim('POST', '/Groups', { schemas: ['urn:ietf:params:scim:schemas:core:2.0:Group'], displayName: 'Interns' });
  await provider.close();
  // A second link for Grace through the invitations screen, which is still
  // where an operator makes one for somebody by name.
  await p.goto(`${BASE}/invitations/create`);
  await p.waitForTimeout(800);
  await p.locator('#field-user_id').click();
  await p.locator('#field-user_id').fill('grace');
  await p.getByRole('option', { name: /grace/i }).first().click();
  await p.getByRole('button', { name: /^create$/i }).click();
  // The link is shown once, in the dialog; Done goes back to the list.
  await p.getByTestId('created-value').waitFor();
  await p.getByRole('button', { name: /^done$/i }).click();
  await p.waitForURL((u) => u.pathname === '/invitations');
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
  // A call through the github server, whose stub is not running on this
  // stand: it fails (`unavailable`). Sent raw, because a failure is what it
  // is for. The engine journals it without the tool's name, so the server's
  // week on Servers does not count it yet; the tiles are shot all the same.
  await staff.page.request.post(`${BASE}/mcp`, {
    headers: { accept: 'application/json, text/event-stream', 'mcp-protocol-version': '2025-06-18' },
    data: { jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name: 'github_search_code', arguments: { q: 'payment' } } },
  });
  await staff.ctx.close();
  // A second person left without an answer, so Unanswered's per-person
  // breakdown has more than one row.
  const sam = await as('sam@example.com', 'light');
  await mcp(sam.page, 'report_unanswered', {
    question: 'Do we deliver to Potsdam on Sundays?',
    reason: 'no_data',
    tried: ['inventory_lookup'],
  });
  await sam.ctx.close();

  const manager = await as('manager@example.com', 'light');
  const p = manager.page;
  await p.goto(`${BASE}/agent/approvals`);
  const row = (price) => p.locator('[data-testid="approvals-inbox"] tbody tr', { hasText: new RegExp(`price\\s*${price}`) });
  await row(480).waitFor();
  await row(480).getByRole('button', { name: /^approve/i }).click();
  // A row's Approve asks first: it makes a write as the person who asked.
  await p.getByTestId('approve-dialog').getByRole('button', { name: 'Approve' }).click();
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
  await p.getByTestId('login-password-error').waitFor();
  await shot(p, `${theme}-02-login-error`);
  await p.goto(`${BASE}/signup`);
  await shot(p, `${theme}-03-signup`);
  await p.goto(`${BASE}/recover`);
  await shot(p, `${theme}-04-recover`);

  await signIn(p);
  await p.goto(`${BASE}/users`);
  await p.getByText('ada@example.test').filter({ visible: true }).first().waitFor();
  await shot(p, `${theme}-05-users`);
  await p.getByRole('button', { name: /actions for ada/i }).click();
  await shot(p, `${theme}-06-users-row-menu`);
  await p.keyboard.press('Escape');
  await p.getByRole('button', { name: /^status/i }).click();
  await p.getByRole('menuitemcheckbox').first().waitFor();
  await shot(p, `${theme}-21-users-filter`);
  // A state worked out from related rows is still a condition the engine
  // answers: only the people still waiting on their first link.
  await p.getByRole('menuitemcheckbox', { name: 'Invited', exact: true }).click();
  await p.keyboard.press('Escape');
  await p.getByText('grace@example.test').filter({ visible: true }).first().waitFor();
  await shot(p, `${theme}-85-users-invited`);
  // The roles people here already have, one ticked: the list narrows under the open menu.
  await p.goto(`${BASE}/users`);
  await p.getByText('ada@example.test').filter({ visible: true }).first().waitFor();
  await p.getByRole('button', { name: /^role/i }).click();
  await p.getByRole('menuitemcheckbox', { name: 'support', exact: true }).click();
  await p.getByText('grace@example.test').filter({ visible: true }).first().waitFor();
  await shot(p, `${theme}-96-users-role-filter`);
  await p.keyboard.press('Escape');
  await p.goto(`${BASE}/users`);
  await p.getByText('ada@example.test').filter({ visible: true }).first().waitFor();
  await p.getByRole('checkbox', { name: /select ada/i }).click();
  await p.getByRole('checkbox', { name: /select grace/i }).click();
  await shot(p, `${theme}-22-users-selected`);
  // Several at once: the dialog asks for how many, typed.
  await p.getByRole('region', { name: /bulk actions/i }).getByRole('button', { name: /^delete/i }).click();
  await p.getByTestId('delete-dialog').waitFor();
  await shot(p, `${theme}-58-users-bulk-delete`);
  await p.keyboard.press('Escape');
  await p.getByTestId('delete-dialog').waitFor({ state: 'detached' });
  await p.getByRole('button', { name: /^clear$/i }).click();
  await p.getByRole('searchbox').fill('zzz');
  await p.getByText('Nothing matches').filter({ visible: true }).first().waitFor();
  await shot(p, `${theme}-07-users-no-match`);
  await p.goto(`${BASE}/users`);
  await p.getByText('ada@example.test').filter({ visible: true }).first().click();
  await p.waitForURL(/\/users\/[^/]+$/);
  await shot(p, `${theme}-08-user`, { fullPage: true });
  await p.getByRole('tab', { name: /invitations/i }).click();
  await p.getByTestId('related-invitations').waitFor();
  await shot(p, `${theme}-23-user-related`);
  await p.getByRole('tab', { name: /overview/i }).click();
  await p.getByRole('button', { name: /new invitation/i }).first().click();
  await p.getByTestId('pageCreate').waitFor();
  await shot(p, `${theme}-24-user-invite`);
  await p.keyboard.press('Escape');
  await p.getByTestId('pageCreate').waitFor({ state: 'detached' });
  await p.getByRole('button', { name: /^new sign-in link$/i }).click();
  await shot(p, `${theme}-81-new-sign-in-link`);
  await p.getByTestId('new-sign-in-link-make').click();
  await p.getByTestId('sign-in-link').waitFor();
  await shot(p, `${theme}-82-new-sign-in-link-made`);
  await p.keyboard.press('Escape');
  await p.getByTestId('new-sign-in-link-dialog').waitFor({ state: 'detached' });
  // Block and Delete wait under the record's one "…" menu.
  await p.getByTestId('record-more').click();
  await p.getByRole('menuitem', { name: /^block$/i }).click();
  await p.getByTestId('block-dialog').waitFor();
  await shot(p, `${theme}-83-block`);
  await p.keyboard.press('Escape');
  await p.getByTestId('block-dialog').waitFor({ state: 'detached' });
  // A person's account asks for their name typed before it goes. Never
  // confirmed: Ada stays for the next theme.
  await p.getByTestId('record-more').click();
  await p.getByRole('menuitem', { name: /^delete/i }).click();
  const doomed = p.getByTestId('delete-dialog');
  await doomed.waitFor();
  await shot(p, `${theme}-09-user-delete`);
  await doomed.getByRole('textbox').fill('Ada Lovelace');
  await shot(p, `${theme}-57-user-delete-typed`);
  await p.keyboard.press('Escape');
  await doomed.waitFor({ state: 'detached' });
  await p.getByRole('link', { name: /^edit$/i }).first().click();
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
  await shot(p, `${theme}-84-invite-existing`);
  await p.getByTestId('invite-email').fill(`${theme}.newcomer@example.test`);
  await p.getByTestId('invite-name').fill(theme === 'light' ? 'Margaret Hamilton' : 'Katherine Johnson');
  await p.getByTestId('invite-role').click();
  await p.getByRole('option', { name: 'support', exact: true }).click();
  await shot(p, `${theme}-79-invite`);
  await p.getByTestId('invite-submit').click();
  await p.getByTestId('sign-in-link').waitFor();
  await shot(p, `${theme}-80-invite-link`);
  await p.getByTestId('invite-done').click();
  await p.goto(`${BASE}/invitations`);
  await p.locator('table tbody tr a').first().waitFor();
  await shot(p, `${theme}-12-invitations`);
  await p.getByTestId('expiry').filter({ visible: true }).first().hover();
  await p.locator('[data-slot="tooltip-content"]').waitFor();
  await shot(p, `${theme}-97-invitations-expiry`);
  await p.mouse.move(0, 0);
  await p.locator('table tbody tr').first().locator('a').first().click();
  await p.waitForURL(/\/invitations\/[^/]+$/);
  const invitationId = p.url().split('/').pop();
  await shot(p, `${theme}-13-invitation`);
  await p.goto(`${BASE}/invitations/create`);
  await p.getByTestId('pageCreate').waitFor();
  await shot(p, `${theme}-14-invitation-create`);
  // Made, the link is shown once, to copy, before anything else.
  await p.locator('#field-user_id').click();
  await p.locator('#field-user_id').fill('grace');
  await p.getByRole('option', { name: /grace/i }).first().click();
  await p.getByRole('button', { name: /^create$/i }).click();
  await p.getByTestId('created-value').waitFor();
  await shot(p, `${theme}-59-invitation-link`);
  await p.getByRole('button', { name: /^done$/i }).click();
  await p.waitForURL((u) => u.pathname === '/invitations');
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
  // The same link in the operator's own browser: whose session this is, first.
  await p.goto(`${BASE}/invitation/${invitationId}`);
  await p.getByTestId('invitation-other-session').waitFor();
  await shot(p, `${theme}-98-invitation-other-session`);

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
  // An InputOTP of letters and digits: the dash the device prints is not typed.
  await p.getByTestId('device-code').fill(pair.user_code.replace(/[^A-Za-z0-9]/g, ''));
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
  // A snippet per AI client; switching tabs is not copying, so the next step still asks.
  await p.getByTestId('key-client-curl').click();
  await p.getByTestId('key-client-snippet').getByText(/curl/).first().waitFor();
  await shot(p, `${theme}-99-key-snippets`);
  // Done before copying asks first: the key is never shown again.
  await p.getByTestId('key-done').click();
  await p.getByTestId('key-close-question').waitFor();
  await shot(p, `${theme}-45b-key-close-question`);
  await p.getByTestId('key-close-anyway').click();
  await p.getByTestId('key').first().waitFor();
  await shot(p, `${theme}-46-account-connections`, { fullPage: true });
  await p.getByTestId('key-open').first().click();
  await p.getByTestId('key-inspector').waitFor();
  await p.getByTestId('key-inspector').evaluate((element) => element.scrollIntoView({ block: 'center' }));
  await shot(p, `${theme}-100-key-inspector`);
  await p.keyboard.press('Escape');

  // The sign-in journal: everything above left a row in it.
  await p.goto(`${BASE}/journal`);
  // An activity feed (list-2), grouped by day; each entry opens its event
  // in the inspector beside it.
  const entries = p.getByTestId('activity-entry');
  await entries.first().waitFor();
  await shot(p, `${theme}-47-journal`);
  await p.getByTestId('list-range').click();
  await p.getByRole('option', { name: 'Last 24 hours' }).click();
  await p.waitForURL(/range=24h/);
  await entries.first().waitFor();
  await shot(p, `${theme}-101-journal-range`);
  // The wrong password typed at the start of this theme.
  const refused = entries.filter({ hasText: /wrong password/ }).first();
  await refused.evaluate((element) => element.scrollIntoView({ block: 'center' }));
  await shot(p, `${theme}-102-journal-reason`);
  await refused.getByRole('button').first().click();
  await p.getByTestId('entry-inspector').waitFor();
  await p.waitForURL(/event=/);
  await p.evaluate(() => window.scrollTo(0, 0));
  await shot(p, `${theme}-103-journal-inspector`);
  // The same event on a page of its own.
  await p.goto(`${BASE}/journal/${new URL(p.url()).searchParams.get('event')}`);
  await p.getByTestId('pageShow').waitFor();
  await shot(p, `${theme}-48-journal-event`);
  await p.goto(`${BASE}/users`);
  // Newest first, so the operator, made first, is searched for rather than paged to.
  await p.getByRole('searchbox').fill('operator@');
  // The row's link, not the same address in the sidebar's user menu.
  await p.locator('table').getByRole('link', { name: /operator/i }).first().click();
  await p.waitForURL(/\/users\/[^/]+$/);
  await p.getByRole('tab', { name: /sign-in journal/i }).click();
  await shot(p, `${theme}-49-user-journal`);
  await p.getByRole('tab', { name: /access keys/i }).click();
  await p.getByTestId('related-keys').waitFor();
  await shot(p, `${theme}-104-user-keys`);
  // A member of staff's page: their calls, from the journal the operator reads.
  await p.goto(`${BASE}/users`);
  await p.getByRole('searchbox').fill('staff@');
  await p.locator('table').getByRole('link', { name: /staff@example\.com/i }).first().click();
  await p.waitForURL(/\/users\/[^/]+$/);
  const staffPage = p.url();
  // The Calls tab is offered only where the role reading people also reads
  // everybody's calls; `up agent` gives the journal to staff and managers,
  // not to the operator, so the walk says it was not offered rather than
  // waiting for a tab that cannot appear.
  const callsOffered = await p
    .getByTestId('tab-calls')
    .waitFor({ timeout: 5000 })
    .then(() => true, () => false);
  if (callsOffered) {
    await p.getByTestId('tab-calls').click();
    await p.getByTestId('subject-calls-chart').waitFor();
    await p.getByTestId('subject-calls-newest').locator('tbody tr').first().waitFor();
    await shot(p, `${theme}-105-user-calls`, { fullPage: true });
  } else {
    console.log(`${theme}: a person's Calls tab is not offered to the operator on this stand; 105 and 129 skipped`);
  }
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
  await fp.getByTestId('password-submit').click();
  await fp.getByTestId('password-new-error').waitFor();
  await shot(fp, `${theme}-41-password-same`);
  await firstday.close();

  const phone = await context(theme, 390, 844);
  const mp = await phone.newPage();
  await signIn(mp);
  await mp.goto(`${BASE}/users`);
  await mp.getByText('ada@example.test').filter({ visible: true }).first().waitFor();
  await shot(mp, `${theme}-20-mobile-users`);
  if (callsOffered) {
    await mp.goto(staffPage);
    await mp.getByTestId('tab-calls').click();
    await mp.getByTestId('subject-calls-chart').waitFor();
    await shot(mp, `${theme}-129-mobile-user-calls`, { fullPage: true });
  }
  // The account's keys at phone width, one opened.
  await mp.goto(`${BASE}/account`);
  await mp.getByTestId('key-open').first().click();
  await mp.getByTestId('key-inspector').waitFor();
  await shot(mp, `${theme}-130-mobile-key-inspector`);
  await phone.close();

  // The agent screens, as each person who has them.
  {
    const { ctx: sc, page: sp } = await as('staff@example.com', theme);
    await sp.goto(`${BASE}/agent`);
    await sp.getByTestId('overview-knowledge').waitFor();
    await sp.getByTestId('overview-chart').waitFor();
    await shot(sp, `${theme}-87-overview-staff`, { fullPage: true });
    await sp.goto(`${BASE}/agent/knowledge`);
    await sp.getByTestId('knowledge-examples').locator('tbody tr').first().waitFor();
    await shot(sp, `${theme}-25-knowledge`, { fullPage: true });
    await sp.getByTestId('knowledge-examples').locator('tbody tr', { hasText: /which pets have we sold/i }).first().click();
    await sp.getByTestId('call-dialog').waitFor();
    await shot(sp, `${theme}-26-knowledge-call`);
    await sp.keyboard.press('Escape');
    await sp.getByTestId('call-dialog').waitFor({ state: 'detached' });
    await sp.getByRole('tab', { name: /^Rules/ }).click();
    await sp.getByTestId('knowledge-rule').first().waitFor();
    // The first rule shown whole, when it is longer than its first paragraph.
    const whole = sp.getByTestId('knowledge-rule').first().getByRole('button', { name: 'Show all' });
    if (await whole.count()) await whole.click();
    await shot(sp, `${theme}-27-knowledge-rules`, { fullPage: true });
    await sp.getByRole('tab', { name: /^Skills/ }).click();
    await sp.getByTestId('knowledge-skills').locator('tbody tr').first().waitFor();
    await shot(sp, `${theme}-88-knowledge-skills`);
    await sp.getByTestId('knowledge-skills').locator('tbody tr', { hasText: /sell-a-pet/ }).first().click();
    await sp.getByTestId('skill-dialog').getByText('Selling a pet').waitFor();
    await shot(sp, `${theme}-55-knowledge-skill`);
    await sp.getByTestId('skill-files').getByRole('tab', { name: 'references/what-a-sale-needs.md' }).click();
    await sp.getByTestId('skill-dialog').getByText('What a sale needs').waitFor();
    await shot(sp, `${theme}-56-knowledge-skill-file`);
    await sp.keyboard.press('Escape');
    await sp.getByTestId('skill-dialog').waitFor({ state: 'detached' });
    await sp.getByRole('tab', { name: /^Data/ }).click();
    await sp.getByTestId('knowledge-schema').locator('tbody tr').first().waitFor();
    await shot(sp, `${theme}-89-knowledge-data`, { fullPage: true });
    // Try a question, as a link from another screen would open it; then a
    // second question asked on the screen, so the visit's list has two.
    await sp.goto(`${BASE}/agent/knowledge?try=${encodeURIComponent('Which pets cost more than 100 dollars?')}`);
    await sp.getByTestId('knowledge-try-examples').waitFor();
    await sp.getByTestId('knowledge-try-input').fill('Which pets have we sold?');
    await sp.getByRole('button', { name: 'Try', exact: true }).click();
    await sp.getByTestId('knowledge-try-history').getByRole('listitem').nth(1).waitFor();
    await sp.getByTestId('knowledge-try-examples').waitFor();
    await shot(sp, `${theme}-90-knowledge-try`, { fullPage: true });
    await sp.goto(`${BASE}/agent/memory`);
    await sp.getByTestId('memory-list').waitFor();
    await shot(sp, `${theme}-28-memory`, { fullPage: true });
    await sp.getByRole('tab', { name: /^Facts/ }).click();
    await sp.getByTestId('memory-facts').waitFor();
    await shot(sp, `${theme}-91-memory-facts`, { fullPage: true });
    await sp.getByRole('tab', { name: /^Questions/ }).click();
    await sp.getByTestId('memory-list').getByRole('button', { name: /^Which pets cost more/ }).click();
    await sp.getByTestId('memory-inspector').getByTestId('memory-question').waitFor();
    await shot(sp, `${theme}-92-memory-inspector`);
    await sp.goto(`${BASE}/agent/numbers`);
    await sp.getByTestId('numbers-table').waitFor();
    await shot(sp, `${theme}-30-numbers`, { fullPage: true });
    // A period, compared with the one before it.
    await sp.getByTestId('numbers-range').click();
    await sp.getByRole('option', { name: 'Last 7 days' }).click();
    await sp.getByTestId('numbers-comparison').first().waitFor();
    await sp.getByTestId('numbers-table').waitFor();
    await shot(sp, `${theme}-106-numbers-range`, { fullPage: true });
    // A value in the table narrows the numbers to it, said by a chip.
    await sp.getByTestId('numbers-narrow').first().click();
    await sp.getByTestId('numbers-chips').getByTestId('filter-chip').first().waitFor();
    await sp.getByTestId('numbers-table').waitFor();
    await shot(sp, `${theme}-107-numbers-filter-chip`);
    await sp.getByTestId('numbers-add-filter').click();
    await sp.getByTestId('numbers-add-filter-popover').getByRole('list').getByRole('button').first().waitFor();
    await shot(sp, `${theme}-108-numbers-add-filter`);
    await sp.keyboard.press('Escape');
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
    await mg.goto(`${BASE}/agent`);
    await mg.getByTestId('pending-banner').waitFor();
    await mg.getByTestId('overview-unanswered-list').waitFor();
    await mg.getByTestId('overview-tools').locator('tbody tr').first().waitFor();
    await shot(mg, `${theme}-86-overview`, { fullPage: true });
    await mg.goto(`${BASE}/agent/approvals`);
    await mg.getByTestId('approvals-inbox').locator('tbody tr').first().waitFor();
    await shot(mg, `${theme}-31-approvals-inbox`);
    await mg.getByTestId('approvals-inbox').getByRole('button', { name: /^approve/i }).first().click();
    await mg.getByTestId('approve-dialog').waitFor();
    await shot(mg, `${theme}-93-approvals-confirm`);
    await mg.getByTestId('approve-dialog').getByRole('button', { name: 'Cancel' }).click();
    await mg.getByTestId('approve-dialog').waitFor({ state: 'detached' });
    await mg.getByTestId('approvals-inbox').locator('tbody tr').first().click();
    await mg.getByTestId('approvals-inspector').waitFor();
    await shot(mg, `${theme}-94-approvals-inspector`);
    await mg.keyboard.press('Escape');
    await mg.getByTestId('approvals-inbox').getByRole('button', { name: /^reject/i }).first().click();
    await mg.getByTestId('reject-reason').fill('Bella is reserved for Saturday’s show.');
    await shot(mg, `${theme}-32-approvals-reject`);
    await mg.keyboard.press('Escape');
    await mg.getByTestId('reject-dialog').waitFor({ state: 'detached' });
    await mg.goto(`${BASE}/agent/knowledge`);
    await mg.getByText('Your role is not given this screen').waitFor();
    await shot(mg, `${theme}-36-agent-not-offered`);
    await mc.close();
  }
  {
    const { ctx: pc, page: pp } = await as('staff@example.com', theme, 390, 844);
    await pp.goto(`${BASE}/agent/knowledge`);
    await pp.getByTestId('knowledge-examples').locator('li:visible, tbody tr:visible').first().waitFor();
    await shot(pp, `${theme}-37-mobile-knowledge`, { fullPage: true });
    await pp.goto(`${BASE}/agent/numbers`);
    await pp.getByTestId('numbers-table').waitFor();
    await shot(pp, `${theme}-39-mobile-numbers`, { fullPage: true });
    await pc.close();
    const { ctx: qc, page: qp } = await as('manager@example.com', theme, 390, 844);
    await qp.goto(`${BASE}/agent`);
    await qp.getByTestId('overview-unanswered-list').waitFor();
    await shot(qp, `${theme}-95-mobile-overview`, { fullPage: true });
    await qp.goto(`${BASE}/agent/approvals`);
    await qp.getByTestId('approvals-inbox').locator('li:visible, tbody tr:visible').first().waitFor();
    await shot(qp, `${theme}-38-mobile-approvals`, { fullPage: true });
    await qp.goto(`${BASE}/agent/calls`);
    await qp.getByTestId('journal-calls').locator('li:visible, tbody tr:visible').first().waitFor();
    await shot(qp, `${theme}-54-mobile-calls`, { fullPage: true });
    await qp.getByTestId('journal-filters').click();
    await qp.getByTestId('journal-filters-sheet').getByTestId('filter-tool-search').waitFor();
    await shot(qp, `${theme}-128-mobile-calls-filters`);
    await qp.keyboard.press('Escape');
    await qp.goto(`${BASE}/agent/unanswered`);
    await qp.getByTestId('unanswered-table').locator('li:visible, tbody tr:visible').first().waitFor();
    await shot(qp, `${theme}-56-mobile-unanswered`, { fullPage: true });
    await qc.close();
  }
  {
    // The journal: every call above was journalled, a second or so after it.
    const { ctx: jc, page: jp } = await as('manager@example.com', theme);
    await jp.goto(`${BASE}/agent/calls`);
    await jp.getByTestId('journal-calls').locator('tbody tr').first().waitFor();
    await shot(jp, `${theme}-50-calls`, { fullPage: true });
    // A row opens the call whole in the inspector beside the table.
    await jp.getByTestId('journal-calls').locator('tbody tr').first().click();
    await jp.getByTestId('journal-inspector').waitFor();
    await shot(jp, `${theme}-61-calls-inspector`);
    // The filters sheet, offered what was called in the window; one tool picked.
    await jp.goto(`${BASE}/agent/calls`);
    await jp.getByTestId('journal-calls').locator('tbody tr').first().waitFor();
    await jp.getByTestId('journal-filters').click();
    const sheet = jp.getByTestId('journal-filters-sheet');
    await sheet.getByTestId('filter-tool-search').waitFor();
    await sheet.getByTestId('filter-tool-search').click();
    await jp.getByRole('option', { name: 'mark_pet_sold', exact: true }).click();
    await sheet.getByTestId('filter-surface-select').waitFor();
    await shot(jp, `${theme}-109-calls-filters`);
    await sheet.getByRole('button', { name: 'Apply' }).click();
    await sheet.waitFor({ state: 'detached' });
    await jp.getByTestId('journal-chips').waitFor();
    await jp.getByTestId('journal-calls').locator('tbody tr').first().waitFor();
    await shot(jp, `${theme}-110-calls-chips`);
    // One person's calls of that tool, then the same address opened fresh, as a link would.
    await jp.getByTestId('journal-calls').getByTestId('only-person').first().click();
    await jp.waitForURL(/subject=/);
    await jp.goto(jp.url());
    await jp.getByTestId('journal-chips').getByTestId('filter-chip').nth(1).waitFor();
    await jp.getByTestId('journal-calls').locator('tbody tr').first().waitFor();
    await shot(jp, `${theme}-111-calls-deep-link`);
    // Totals as a dashboard, counted per person.
    await jp.goto(`${BASE}/agent/calls?view=totals`);
    await jp.getByTestId('journal-by').click();
    await jp.getByRole('option', { name: 'Person' }).click();
    await jp.getByTestId('journal-tiles').waitFor();
    await jp.getByTestId('journal-daily-chart').waitFor();
    await jp.getByTestId('journal-groups').locator('tbody tr').first().waitFor();
    await shot(jp, `${theme}-112-calls-totals-dashboard`, { fullPage: true });
    await jp.goto(`${BASE}/agent/calls`);
    await jp.getByTestId('journal-calls').locator('tbody tr').first().waitFor();
    await jp.getByTestId('journal-calls').locator('tbody tr').first().click();
    await jp.getByTestId('journal-inspector').waitFor();
    await jp.getByRole('tab', { name: 'Totals' }).click();
    await jp.getByTestId('journal-groups').waitFor();
    await shot(jp, `${theme}-51-calls-totals`, { fullPage: true });
    await jp.getByRole('tab', { name: 'Settings' }).click();
    await jp.getByTestId('journal-settings').waitFor();
    await shot(jp, `${theme}-52-calls-settings`);
    await jp.goto(`${BASE}/agent/unanswered`);
    await jp.getByTestId('unanswered-table').locator('tbody tr').first().waitFor();
    await shot(jp, `${theme}-55-unanswered`, { fullPage: true });
    await jp.getByTestId('unanswered-daily-chart').waitFor();
    await jp.getByTestId('unanswered-who').locator('tbody tr').nth(1).waitFor();
    await jp.getByTestId('unanswered-daily').evaluate((element) => element.scrollIntoView({ block: 'start' }));
    await shot(jp, `${theme}-113-unanswered-charts`);
    await jp.getByTestId('unanswered-table').locator('tbody tr').first().click();
    await jp.getByTestId('unanswered-inspector').waitFor();
    await shot(jp, `${theme}-62-unanswered-inspector`);
    await jc.close();
    const { ctx: sc2, page: sp2 } = await as('staff@example.com', theme);
    await sp2.goto(`${BASE}/agent/calls`);
    await sp2.getByTestId('journal-calls').locator('tbody tr').first().waitFor();
    await shot(sp2, `${theme}-53-calls-own`, { fullPage: true });
    await sc2.close();
  }
  // Servers and Connections, as staff: not connected, the question the
  // engine's /connect/<name> sends the person to, connected through the stub
  // provider, and the disconnect question — confirmed, so the next theme
  // starts from not connected again.
  for (const kind of [
    { screen: 'servers', name: 'jira', prefix: 'server', keys: ['63-servers', '64-server-not-connected', '65-server-connect-confirm', '66-server-connected', '67-server-disconnect'] },
    { screen: 'connections', name: 'salesforce', prefix: 'connection', keys: ['70-connections', '71-connection-not-connected', '72-connection-connect-confirm', '73-connection-connected', '74-connection-disconnect'] },
  ]) {
    const { ctx: cc, page: cp } = await as('staff@example.com', theme);
    const list = cp.getByTestId(`${kind.screen}-list`);
    const row = list.getByRole('button', { name: new RegExp(`^${kind.name}`) });
    await cp.goto(`${BASE}/agent/${kind.screen}`);
    await row.waitFor();
    await shot(cp, `${theme}-${kind.keys[0]}`);
    if (kind.screen === 'servers') {
      // The count and the declared-in badge, its tooltip saying how it changes.
      await cp.getByTestId('servers-count').waitFor();
      await cp.getByTestId('servers-declared').hover();
      await cp.locator('[data-slot="tooltip-content"]').waitFor();
      await shot(cp, `${theme}-114-servers-header`);
      await cp.mouse.move(0, 0);
      // github's week, from the journal (see the failed call seeded above).
      await list.getByRole('button', { name: /^github/ }).click();
      await cp.getByTestId('server-outcomes').waitFor();
      await shot(cp, `${theme}-116-server-stats`, { fullPage: true });
    }
    await row.click();
    await cp.getByTestId(`${kind.prefix}-connect`).waitFor();
    await shot(cp, `${theme}-${kind.keys[1]}`, { fullPage: true });
    if (kind.screen === 'servers') {
      await cp.getByTestId('server-tool-arguments-toggle').first().click();
      await cp.getByTestId('server-tool-argument-list').first().waitFor();
      await shot(cp, `${theme}-115-server-tool-arguments`, { fullPage: true });
    }
    await cp.goto(`${BASE}/connect/${kind.name}`);
    await cp.getByTestId('connect-confirm').waitFor();
    await cp.getByTestId('connect-confirm-person').waitFor();
    await shot(cp, `${theme}-${kind.keys[2]}`);
    await cp.getByTestId('connect-confirm-continue').click();
    await cp.waitForURL(new RegExp(`connected=${kind.name}`));
    await cp.getByTestId('connect-outcome').waitFor();
    await cp.getByTestId(`${kind.prefix}-connected`).waitFor();
    await shot(cp, `${theme}-${kind.keys[3]}`, { fullPage: true });
    if (kind.screen === 'servers') {
      // The person's own accounts on their account page: jira connected, salesforce not.
      await cp.goto(`${BASE}/account`);
      await cp.getByTestId('connected-accounts-list').waitFor();
      await cp.getByTestId('connected-accounts').evaluate((element) => element.scrollIntoView({ block: 'start' }));
      await shot(cp, `${theme}-117-account-connected-accounts`);
      await cp.goto(`${BASE}/agent/${kind.screen}`);
      await row.click();
      await cp.getByTestId(`${kind.prefix}-connected`).waitFor();
    }
    await cp.getByTestId(`${kind.prefix}-disconnect`).click();
    const dialog = cp.getByTestId(`${kind.prefix}-disconnect-dialog`);
    await dialog.waitFor();
    await shot(cp, `${theme}-${kind.keys[4]}`);
    await dialog.getByRole('button', { name: new RegExp(`^disconnect ${kind.name}`, 'i') }).click();
    await dialog.waitFor({ state: 'detached' });
    await cp.getByTestId(`${kind.prefix}-connect`).waitFor();
    await cc.close();
  }
  {
    const { ctx: mc2, page: mp2 } = await as('staff@example.com', theme, 390, 844);
    for (const [screen, name, list, detail] of [
      ['servers', 'jira', '68-mobile-servers', '69-mobile-server'],
      ['connections', 'salesforce', '75-mobile-connections', '76-mobile-connection'],
    ]) {
      await mp2.goto(`${BASE}/agent/${screen}`);
      const row = mp2.getByTestId(`${screen}-list`).getByRole('button', { name: new RegExp(`^${name}`) });
      await row.waitFor();
      await shot(mp2, `${theme}-${list}`, { fullPage: true });
      await row.click();
      await mp2.getByTestId(`${screen}-list-back`).waitFor();
      await shot(mp2, `${theme}-${detail}`, { fullPage: true });
    }
    await mc2.close();
  }
  {
    const { ctx: oc2, page: op2 } = await as(EMAIL, theme);
    await op2.goto(`${BASE}/settings/provisioning`);
    await op2.getByTestId('provisioning-groups').waitFor();
    await op2.getByTestId('provisioning-activity-table').waitFor();
    await shot(op2, `${theme}-77-provisioning`, { fullPage: true });
    await op2.getByTestId('provisioning-steps-toggle').click();
    await op2.getByTestId('provisioning-steps').waitFor();
    await op2.getByTestId('provisioning-setup').evaluate((element) => element.scrollIntoView({ block: 'start' }));
    await shot(op2, `${theme}-118-provisioning-steps`);
    await op2.getByTestId('provisioning-activity').evaluate((element) => element.scrollIntoView({ block: 'start' }));
    await shot(op2, `${theme}-119-provisioning-activity`);
    await op2.goto(`${BASE}/settings/assistants`);
    await op2.getByTestId('assistants-steps-claude-code').waitFor();
    await shot(op2, `${theme}-120-settings-assistants`, { fullPage: true });
    for (const [client, label, key] of [
      ['claude-desktop', 'Claude Desktop', '121-settings-assistants-desktop'],
      ['cursor', 'Cursor', '122-settings-assistants-cursor'],
      ['other', 'Other clients', '123-settings-assistants-other'],
    ]) {
      await op2.getByTestId('assistants-clients').getByRole('tab', { name: label }).click();
      await op2.getByTestId(`assistants-steps-${client}`).waitFor();
      await shot(op2, `${theme}-${key}`, { fullPage: true });
    }
    await op2.goto(`${BASE}/settings/sign-in`);
    await op2.getByTestId('sign-in-facts').waitFor();
    await shot(op2, `${theme}-124-settings-sign-in`, { fullPage: true });
    await oc2.close();
    const { ctx: oc3, page: op3 } = await as(EMAIL, theme, 390, 844);
    await op3.goto(`${BASE}/settings/assistants`);
    await op3.getByTestId('assistants-steps-claude-code').waitFor();
    await shot(op3, `${theme}-125-mobile-settings-assistants`, { fullPage: true });
    await op3.goto(`${BASE}/settings/sign-in`);
    await op3.getByTestId('sign-in-facts').waitFor();
    await shot(op3, `${theme}-126-mobile-settings-sign-in`, { fullPage: true });
    await op3.goto(`${BASE}/settings/provisioning`);
    await op3.getByTestId('provisioning-activity-table').waitFor();
    await shot(op3, `${theme}-127-mobile-provisioning`, { fullPage: true });
    await oc3.close();
  }
}

// Approved, and not sent: the engine records why on the request (an MCP
// server the person who asked has not connected). Nothing a screen does makes
// that state on this stand, so it is written to the request still waiting
// (Bella's), in the stand's database — after every other screen that shows it
// waiting. Needs PG_CONTAINER and E2E_DATABASE, as e2e/stack.sh names them.
if (process.env.PG_CONTAINER) {
  execFileSync('docker', [
    'exec',
    process.env.PG_CONTAINER,
    'psql', '-U', 'postgres', '-d', process.env.E2E_DATABASE ?? 'e2e_donat', '-v', 'ON_ERROR_STOP=1', '-c',
    `update donat.approval_request set not_made = '{"code":"upstream-not-connected","message":"The person who asked has not connected their account at jira, so nothing was sent. They can connect it and ask again."}'::jsonb where status = 'pending'`,
  ]);
  for (const theme of ['light', 'dark']) {
    const { ctx, page } = await as('staff@example.com', theme);
    await page.goto(`${BASE}/agent/approvals`);
    await page.getByTestId('approval-not-made').waitFor();
    await shot(page, `${theme}-78-approvals-not-sent`, { fullPage: true });
    await ctx.close();
  }
} else {
  console.warn('PG_CONTAINER is not set: the "approved, and not sent" state is not shot.');
}
await browser.close();

// Only what was shot: a state this stand could not make is left out, not drawn broken.
const taken = SCREENS.filter(([key]) => existsSync(`${OUT}/light-${key}.png`));
writeFileSync(
  `${OUT}/manifest.json`,
  JSON.stringify(taken.map(([key, title, note, group]) => ({ key, title, note, group })), null, 2),
);
console.log(`${taken.length * 2} screenshots in ${OUT}`);
