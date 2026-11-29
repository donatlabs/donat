import type { ReactElement, ReactNode } from 'react';
import { cn } from '@/lib/utils';

/**
 * The little Markdown the engine's knowledge text uses — headings, paragraphs,
 * lists, `code` and **bold** — drawn as elements, never as HTML.
 *
 * The rules a deployment writes for its agents come back from
 * `get_instructions` as one Markdown text. It is the deployment's prose and is
 * shown as prose; nothing in it is parsed as markup the browser would run,
 * because nothing is handed to the browser as HTML at all.
 */

type Block =
  | { kind: 'heading'; level: number; text: string }
  | { kind: 'list'; ordered: boolean; items: string[] }
  | { kind: 'paragraph'; text: string };

export function parseMarkdown(source: string): Block[] {
  const blocks: Block[] = [];
  let paragraph: string[] = [];
  let list: { ordered: boolean; items: string[] } | null = null;
  const flush = () => {
    if (paragraph.length) blocks.push({ kind: 'paragraph', text: paragraph.join(' ') });
    if (list) blocks.push({ kind: 'list', ...list });
    paragraph = [];
    list = null;
  };
  for (const raw of source.split('\n')) {
    const line = raw.trim();
    const heading = /^(#{1,6})\s+(.*)$/.exec(line);
    const bullet = /^[-*]\s+(.*)$/.exec(line);
    const numbered = /^\d+[.)]\s+(.*)$/.exec(line);
    if (!line) {
      flush();
    } else if (heading) {
      flush();
      blocks.push({ kind: 'heading', level: heading[1]!.length, text: heading[2]! });
    } else if (bullet || numbered) {
      const ordered = Boolean(numbered);
      if (paragraph.length || (list && list.ordered !== ordered)) flush();
      list ??= { ordered, items: [] };
      list.items.push((bullet ?? numbered)![1]!);
    } else if (list && raw.startsWith('  ')) {
      // A wrapped list item continues on an indented line.
      list.items[list.items.length - 1] += ` ${line}`;
    } else {
      if (list) flush();
      paragraph.push(line);
    }
  }
  flush();
  return blocks;
}

/** `code` and **bold** inside one line of prose. */
export function inline(text: string): ReactNode[] {
  const out: ReactNode[] = [];
  const pattern = /(`[^`]+`|\*\*[^*]+\*\*)/g;
  let last = 0;
  for (const match of text.matchAll(pattern)) {
    const at = match.index ?? 0;
    if (at > last) out.push(text.slice(last, at));
    const token = match[0];
    out.push(
      token.startsWith('`') ? (
        <code key={at} className="rounded bg-muted px-1 py-0.5 font-mono text-xs text-foreground">
          {token.slice(1, -1)}
        </code>
      ) : (
        <strong key={at} className="font-medium text-foreground">
          {token.slice(2, -2)}
        </strong>
      ),
    );
    last = at + token.length;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

export function Markdown({ source, className }: { source: string; className?: string }): ReactElement {
  return (
    <div className={cn('flex flex-col gap-3 text-sm leading-relaxed text-pretty text-muted-foreground', className)}>
      {parseMarkdown(source).map((block, index) => {
        if (block.kind === 'heading') {
          return (
            <h3 key={index} className={cn('mb-0 text-sm font-medium text-foreground', index > 0 && 'pt-2')}>
              {inline(block.text)}
            </h3>
          );
        }
        if (block.kind === 'list') {
          const List = block.ordered ? 'ol' : 'ul';
          return (
            <List key={index} className={cn('flex flex-col gap-1 pl-5', block.ordered ? 'list-decimal' : 'list-disc')}>
              {block.items.map((item, itemIndex) => (
                <li key={itemIndex}>{inline(item)}</li>
              ))}
            </List>
          );
        }
        return <p key={index}>{inline(block.text)}</p>;
      })}
    </div>
  );
}
