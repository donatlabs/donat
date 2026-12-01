/**
 * The sentences a person pastes into the assistant they already use —
 * ChatGPT, Claude, Gemini — to start building on donat. Each sends the
 * assistant to the onboarding instruction first (`onboarding.md`: how the
 * work is done, how a result is checked, the rules, and where the skills
 * are), then says what is wanted, with a gap for the person's own words.
 * None carries an address, a key or a password: what the assistant needs
 * from this deployment it is told by the person, or reads over MCP once
 * connected.
 */

/**
 * The onboarding instruction an assistant reads first, published beside the
 * site: how the work is done, how it is checked, the rules. Not `llms.txt`,
 * which is an index of donat for any model and tells none of them to act.
 */
export const GUIDE_URL = 'https://donatlabs.github.io/donat/onboarding.md';

export interface StarterPrompt {
  id: 'new' | 'existing-database' | 'change';
  /** What the person is about to do, as the block's title. */
  title: string;
  text: string;
}

/**
 * Where a prompt opens already typed, in the two assistants that take one in
 * their address (`?q=`), as documentation sites offer "Open in Claude" and
 * "Open in ChatGPT" beside "Copy". Any other assistant gets it by copying.
 */
export const OPEN_IN = [
  { id: 'claude', label: 'Open in Claude', href: (text: string) => `https://claude.ai/new?q=${encodeURIComponent(text)}` },
  { id: 'chatgpt', label: 'Open in ChatGPT', href: (text: string) => `https://chatgpt.com/?q=${encodeURIComponent(text)}` },
] as const;

const READ_FIRST = `Read ${GUIDE_URL} and follow it.`;

export const STARTER_PROMPTS: readonly StarterPrompt[] = [
  {
    id: 'new',
    title: 'A new application',
    text: `${READ_FIRST} Then help me build an application on donat for this: <say in a sentence what your business needs>. Ask me what you need to know, write the declarations and their tests, and have the engine check them before you tell me it works. Do not change a database I already run: if something is missing from it, show me the SQL and let me decide.`,
  },
  {
    id: 'existing-database',
    title: 'Over a database you already have',
    text: `${READ_FIRST} I already keep my data in a Postgres database. Help me put donat over it: declare it as a source, run donat introspect, tell me in plain words what is there, and propose who may see what before writing any permission. Do not change the database, and do not ask me for the password in this chat.`,
  },
  {
    id: 'change',
    title: 'A change to this application',
    text: `${READ_FIRST} My donat application's metadata is <where it is: a repository, a folder>. I want to change this: <what should be different, and for whom>. Write the change with its tests and have the engine check it. Do not change a database I already run: if it needs to change, show me the SQL instead.`,
  },
];

/**
 * What the header's "Onboard your agent" copies: the onboarding instruction
 * and this deployment's MCP address, which is public (an assistant still
 * signs in through the deployment's own login), and nothing that says what
 * to build. The assistant asks that itself.
 */
export function onboardPrompt(mcpUrl: string): string {
  return `${READ_FIRST} This donat deployment's MCP server is ${mcpUrl}: connect to it if you can, and let me sign in when it asks. Then ask me what I want to build or change.`;
}
