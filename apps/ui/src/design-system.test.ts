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
 * A colour that is not a token: a palette class (`text-red-500`, a gradient's
 * `from-sky-400`, `shadow-zinc-900`), `white` or `black` as a class, or a
 * colour value (`#fff`, `rgb(`, `rgba(`, `hsl(`, `hsla(`, `oklch(`).
 */
const PALETTE =
  'red|green|blue|yellow|amber|emerald|sky|slate|gray|zinc|neutral|stone|orange|lime|violet|purple|pink|rose|indigo|cyan|teal|fuchsia';
const COLOURED = 'text|bg|border|ring|fill|stroke|from|via|to|shadow|outline|divide|decoration|placeholder|caret|accent';
const RAW_COLOUR = new RegExp(
  `\\b(?:${COLOURED})-(?:(?:${PALETTE})-\\d{2,3}|white|black)\\b|#[0-9a-fA-F]{3,8}\\b(?![\\w-])|\\b(?:rgba?|hsla?|oklch)\\(`,
);

/**
 * A cut in code of something that must be shown whole or not at all: the
 * first characters of a subject, an id, a timestamp or an ISO date, by
 * `.slice(0, n)`, `.substring(0, n)` or `.substr(0, n)`.
 */
const CUT = /([\w$.?()[\]]+)\.(?:slice|substring|substr)\(0,\s*\d+\)/g;
/** What the cut thing is called: the last name in the expression before the cut. */
const CUT_SUBJECT = /^(?:subject|id|uuid|iso|date|toISOString)$|(?:Subject|Id|_id|Uuid|_at|At|Date|Iso|ISO)$/;

function isCut(line: string): boolean {
  return [...line.matchAll(CUT)].some((match) => {
    const names = (match[1] ?? '').match(/[A-Za-z_$][\w$]*/g) ?? [];
    return CUT_SUBJECT.test(names.at(-1) ?? '');
  });
}

/** Every line of a screen that cuts a subject, an id or a date. */
function cuts(): string[] {
  return files.flatMap(({ path, text }) =>
    text.split('\n').flatMap((line, index) => (isCut(line) ? [`${path}:${index + 1}: ${line.trim()}`] : [])),
  );
}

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
    expect(offenders(RAW_COLOUR)).toEqual([]);
  });

  it('knows a raw colour in every spelling a screen could use', () => {
    for (const raw of [
      'text-red-500',
      'bg-white',
      'text-black/70',
      'border-white/10',
      'from-sky-400',
      'to-emerald-600',
      'via-slate-200',
      'shadow-black/5',
      'shadow-zinc-900',
      'divide-gray-200',
      'outline-white',
      "color: 'rgb(0 0 0)'",
      'rgba(0,0,0,.5)',
      'hsl(210 40% 50%)',
      'oklch(0.7 0.1 200)',
      '#fff',
    ]) {
      expect(RAW_COLOUR.test(raw), raw).toBe(true);
    }
    for (const token of ['text-muted-foreground', 'bg-background', 'shadow-sm', 'border-destructive/30', 'bg-muted/40', 'ring-ring/50']) {
      expect(RAW_COLOUR.test(token), token).toBe(false);
    }
  });

  /**
   * CLAUDE.md, "The Design System Is the Reference": a screen names the
   * DS Manager block it follows, so a reviewer can open it and compare.
   */
  it('names, on every screen, the design-system block it follows', () => {
    const screens = files.filter(({ path }) =>
      /^(pages\/[^/]+\.tsx|panel\/resource-(list|show|form)\.tsx|panel\/agent-[a-z]+\.tsx|components\/auth-card\.tsx|layout\/app-(shell|breadcrumbs)\.tsx|panel\/(page|states|presentation|table|pager|time-window|confirm|inspector|ids|when|person|refresh|provisioning|connectors-view|record-dialog|people|declared|settings-parts|settings-sign-in|settings-assistants|filters|stacked-bars|subject-calls|client-snippets)\.tsx)$/.test(path),
    );
    expect(screens.length).toBeGreaterThan(12);
    // The screens a review found it did not cover, by name, so a rename that
    // drops one out of the pattern is noticed.
    const covered = screens.map(({ path }) => path);
    for (const path of [
      'panel/provisioning.tsx',
      'panel/settings-sign-in.tsx',
      'panel/settings-assistants.tsx',
      'panel/declared.tsx',
      'panel/connectors-view.tsx',
      'panel/record-dialog.tsx',
      'panel/people.tsx',
      'panel/filters.tsx',
      'panel/stacked-bars.tsx',
      'panel/subject-calls.tsx',
      'panel/client-snippets.tsx',
      'pages/account-connections.tsx',
    ]) {
      expect(covered).toContain(path);
    }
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
  it('never cuts a subject, an id or a date in code, at any length', () => {
    // An id is an `IdValue` (cut by CSS, copied whole); a moment is a `<When>`
    // (the reader's day, not the UTC date a cut ISO string gives). Any cut:
    // `.slice(0, 8)` and `.slice(0, 10)` were the ones seen, not the only ones.
    expect(cuts()).toEqual([]);
  });

  it('knows a cut of a subject, an id or a date however it is spelt', () => {
    for (const cut of [
      'call.subject.slice(0, 8)',
      'row.id.slice(0, 12)',
      'String(record.id).slice(0, 6)',
      'question.user_id.substring(0, 4)',
      'requestId.substr(0, 7)',
      'call.started_at.slice(0, 10)',
      'key.createdAt.slice(0, 16)',
      'new Date().toISOString().slice(0, 19)',
      'iso.slice(0, 10)',
      'date.slice(0, 5)',
    ]) {
      expect(isCut(cut), cut).toBe(true);
    }
    for (const fine of [
      'name.slice(0, 2)',
      'letters.slice(0, 4)',
      'cube.measures.slice(0, 4)',
      'columns.slice(0, 3)',
      'ids.slice(1)',
      'revisions.slice(0, 3)',
      'candidates.slice(0, 5)',
    ]) {
      expect(isCut(fine), fine).toBe(false);
    }
  });

  it('prints dates and numbers in the reader’s locale, never a fixed one', () => {
    // `format.ts` is the one policy: `formatWhen`, `formatNumber`, `<When>`.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {};
    expect(countByFile(/['"]en-US['"]/)).toEqual(ALLOWED_UNTIL_PHASE_2);
  });

  it('keeps each agent screen to itself: one never imports another', () => {
    // What two screens share lives in `agent.tsx` or a primitive, not in one of them.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
    };
    const imports = Object.fromEntries(
      Object.entries(countByFile(/from '\.\/agent-[a-z]+'/)).filter(([path]) => /^panel\/agent-[a-z]+\.tsx$/.test(path)),
    );
    expect(imports).toEqual(ALLOWED_UNTIL_PHASE_2);
  });

  it('mounts an agent screen only from the routes: no module but app.tsx imports one', () => {
    // A primitive that borrowed a helper from a screen (a person's calls
    // reading the Calls screen's formatting) pulled the whole screen into the
    // generic list and record; what is shared lives in a module that is not a
    // screen (`call-outcomes.ts`, `unanswered-reasons.ts`, `agent.tsx`).
    const imports = countByFile(/from '(?:\.\/|\.\.\/panel\/|\.\/panel\/)agent-[a-z]+'/, ['app.tsx']);
    expect(imports).toEqual({});
  });

  it('fills the window only in the frame outside the shell (`min-h-svh` in auth-card.tsx)', () => {
    // WrongRole, the last screen outside the shell with a frame of its own, is drawn through AuthCard.
    expect(countByFile(/\bmin-h-svh\b/, ['components/auth-card.tsx'])).toEqual({});
  });

  it('announces a refusal only through FormError, and a failed load only through ErrorState', () => {
    // `role="alert"` is FormError's (components/auth-card.tsx) and
    // ErrorState's (panel/states.tsx); every other refusal is one of them.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
    };
    expect(countByFile(/role=["']alert["']/, ['components/auth-card.tsx', 'panel/states.tsx'])).toEqual(
      ALLOWED_UNTIL_PHASE_2,
    );
  });

  it('draws a ruled card head only through SectionCard', () => {
    // settings-11's right-hand card head is `SectionCard` (panel/page.tsx); a
    // hand-ruled `<h2 border-b>` strip or `CardHeader border-b` is a copy of it.
    const ALLOWED_UNTIL_PHASE_2: Record<string, number> = {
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
