import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';
import { AGENT_SCREENS } from './panel/agent';

/**
 * The panel's look is the "Donat" design system and nothing else
 * (knowledgebase/platform/decisions/005). These are the mistakes that keep a
 * screen compiling and passing its behaviour tests while it quietly stops
 * looking like the system — so they are refused here, mechanically.
 *
 * `src/components/ui` is the installed system itself and is exempt: it is
 * changed in DS Manager and reinstalled, never by hand.
 */

const root = __dirname;

function sources(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return path.endsWith(join('components', 'ui')) ? [] : sources(path);
    return /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
  });
}

const files = sources(root).map((path) => ({ path: relative(root, path), text: readFileSync(path, 'utf8') }));

/**
 * How many lines of each file match, outside the files a rule permits. A
 * gate compares this to its allowlist exactly, so the list can only shrink:
 * fixing a screen without removing it from the list fails too.
 */
function countByFile(pattern: RegExp, permitted: string[] = []): Record<string, number> {
  const counts: Record<string, number> = {};
  for (const { path, text } of files) {
    if (permitted.includes(path)) continue;
    const n = text.split('\n').filter((line) => pattern.test(line)).length;
    if (n > 0) counts[path] = n;
  }
  return counts;
}

function offenders(pattern: RegExp): string[] {
  return files.flatMap(({ path, text }) =>
    text.split('\n').flatMap((line, index) => (pattern.test(line) ? [`${path}:${index + 1}: ${line.trim()}`] : [])),
  );
}

describe('the design system is the only source of the look', () => {
  it('uses no component kit other than the installed system', () => {
    expect(offenders(/from ['"]@refinest\/ui-shadcn['"]|from ['"]@radix-ui\//)).toEqual([]);
  });

  it('passes buttonVariants through cn, so a variant’s border is not lost to the base class', () => {
    // cva only concatenates: the base `border-transparent` and the outline
    // variant's `border-border` both land in the class list, and the
    // stylesheet's order — not the variant — decides. `cn` merges them.
    expect(offenders(/(?<!cn\()buttonVariants\(/)).toEqual([]);
  });

  it('colours through tokens, never a raw palette class or colour value', () => {
    expect(
      offenders(
        /\b(?:text|bg|border|ring|fill|stroke)-(?:red|green|blue|yellow|amber|emerald|sky|slate|gray|zinc|neutral|stone|orange|lime|violet|purple|pink|rose|indigo|cyan|teal)-\d{2,3}\b|#[0-9a-fA-F]{3,8}\b(?![\w-])|oklch\(/,
      ),
    ).toEqual([]);
  });

  /**
   * CLAUDE.md, "The Design System Is the Reference": a screen names the
   * DS Manager block it follows, so a reviewer can open it and compare.
   */
  it('names, on every screen, the design-system block it follows', () => {
    const screens = files.filter(({ path }) =>
      /^(pages\/[^/]+\.tsx|panel\/resource-(list|show|form)\.tsx|panel\/agent-[a-z]+\.tsx|components\/auth-card\.tsx|layout\/app-(shell|breadcrumbs)\.tsx|panel\/(page|states|presentation|table|pager|time-window|confirm|inspector|ids|when|person|refresh)\.tsx)$/.test(path),
    );
    expect(screens.length).toBeGreaterThan(12);
    // A block name as DS Manager lists it (`list_blocks`): category, dash, number.
    const block =
      /\b(?:account|agent|app-shell|card|description-list|dialog|empty-section|form|list|navbar|page-header|section|section-header|settings|sign-in|sign-up|table|table-header|view|workspace)-\d+\b/;
    const unnamed = screens.filter(({ text }) => !block.test(text)).map(({ path }) => path);
    expect(unnamed).toEqual([]);
  });
});

/**
 * The panel's shared primitives (ui-consistency, phase 1) exist so that every
 * screen says the same thing the same way. These refuse the hand-made copies
 * they replace.
 *
 * Each allowlist names the screens that broke a rule when it was written,
 * with how many lines; the screens' rebuild on the primitives (phase 2)
 * empties them. A list entry that no longer matches fails as well, so a fix
 * takes its entry with it.
 */
describe('every screen uses the shared primitives', () => {
  it('never cuts an id or a date in code (`.slice(0, 8)`, `.slice(0, 10)`)', () => {
    // An id is an `IdValue` (cut by CSS, copied whole); a moment is a `<When>`
    // (the reader's day, not the UTC date a cut ISO string gives).
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
      'panel/agent-approvals.tsx': 1,
      'panel/agent-journal.tsx': 3,
      'panel/agent-memory.tsx': 1,
      'panel/agent-servers.tsx': 1,
      'panel/agent-unanswered.tsx': 2,
    };
    expect(countByFile(/\.slice\(0,\s*(?:8|10)\)/)).toEqual(ALLOWED_UNTIL_PHASE_2);
  });

  it('prints dates and numbers in the reader’s locale, never a fixed one', () => {
    // `format.ts` is the one policy: `formatWhen`, `formatNumber`, `<When>`.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
      'panel/agent-approvals.tsx': 1,
      'panel/agent-journal.tsx': 7,
      'panel/agent-numbers.tsx': 2,
      'panel/agent-unanswered.tsx': 1,
    };
    expect(countByFile(/['"]en-US['"]/)).toEqual(ALLOWED_UNTIL_PHASE_2);
  });

  it('keeps each agent screen to itself: one never imports another', () => {
    // What two screens share lives in `agent.tsx` or a primitive, not in one of them.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
      'panel/agent-connections.tsx': 1,
      'panel/agent-unanswered.tsx': 1,
    };
    const imports = Object.fromEntries(
      Object.entries(countByFile(/from '\.\/agent-[a-z]+'/)).filter(([path]) => /^panel\/agent-[a-z]+\.tsx$/.test(path)),
    );
    expect(imports).toEqual(ALLOWED_UNTIL_PHASE_2);
  });

  it('fills the window only in the frame outside the shell (`min-h-svh` in auth-card.tsx)', () => {
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
      // WrongRole: to be drawn through AuthCard.
      'layout/app-shell.tsx': 1,
    };
    expect(countByFile(/\bmin-h-svh\b/, ['components/auth-card.tsx'])).toEqual(ALLOWED_UNTIL_PHASE_2);
  });

  it('announces a refusal only through FormError, and a failed load only through ErrorState', () => {
    // `role="alert"` is FormError's (components/auth-card.tsx) and
    // ErrorState's (panel/states.tsx); every other refusal is one of them.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
      'pages/account-connections.tsx': 2,
      'pages/account.tsx': 2,
      'panel/agent-knowledge.tsx': 4,
      'panel/resource-form.tsx': 1,
    };
    expect(countByFile(/role=["']alert["']/, ['components/auth-card.tsx', 'panel/states.tsx'])).toEqual(
      ALLOWED_UNTIL_PHASE_2,
    );
  });

  it('draws a ruled card head only through SectionCard', () => {
    // settings-11's right-hand card head is `SectionCard` (panel/page.tsx); a
    // hand-ruled `<h2 border-b>` strip or `CardHeader border-b` is a copy of it.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
      'pages/account.tsx': 1,
      'panel/agent-connections.tsx': 1,
      'panel/agent-servers.tsx': 1,
      'panel/provisioning.tsx': 3,
    };
    expect(countByFile(/<h2[^>]*\bborder-b\b|<CardHeader[^>]*\bborder-b\b/, ['panel/page.tsx'])).toEqual(
      ALLOWED_UNTIL_PHASE_2,
    );
  });

  it('gives every agent screen the sidebar’s name for it', () => {
    // One name: the nav entry, the breadcrumb and the page's h1 say the same word.
    const titles = files
      .filter(({ path }) => /^panel\/agent-[a-z]+\.tsx$/.test(path))
      .map(({ path, text }) => ({
        key: path.replace(/^panel\/agent-|\.tsx$/g, ''),
        title: /const TITLE = '([^']+)'/.exec(text)?.[1],
      }));
    expect(titles).toHaveLength(AGENT_SCREENS.length);
    for (const { key, title } of titles) {
      expect({ key, title }).toEqual({ key, title: AGENT_SCREENS.find((screen) => screen.key === key)?.label });
    }
  });
});
