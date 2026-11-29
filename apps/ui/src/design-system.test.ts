import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';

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
      /^(pages\/[^/]+\.tsx|panel\/resource-(list|show|form)\.tsx|panel\/agent-(knowledge|memory|numbers|approvals)\.tsx|components\/auth-card\.tsx|layout\/app-shell\.tsx)$/.test(path),
    );
    expect(screens.length).toBeGreaterThan(12);
    // A block name as DS Manager lists it (`list_blocks`): category, dash, number.
    const block =
      /\b(?:account|app-shell|card|description-list|dialog|empty-section|form|list|navbar|page-header|section|section-header|settings|sign-in|sign-up|table|table-header|view|workspace)-\d+\b/;
    const unnamed = screens.filter(({ text }) => !block.test(text)).map(({ path }) => path);
    expect(unnamed).toEqual([]);
  });
});
