import type { ReactElement } from 'react';
import {
  CodeBlock,
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockTitle,
} from '@/components/ui/code-block';

/**
 * A long text column on a record's page — what a check printed, a file's
 * content — as the kit's code block (code-block): its title, a copy button,
 * and the lines as they were written. A details row would fold its line
 * breaks into one wrapped paragraph and squeeze it into the side column;
 * here it keeps its lines and the page's width.
 */
export function LongText({ title, value }: { title: string; value: string }): ReactElement {
  return (
    <CodeBlock data-testid="long-text">
      <CodeBlockHeader>
        <CodeBlockTitle>{title}</CodeBlockTitle>
        <CodeBlockActions>
          <CodeBlockCopyButton value={value} />
        </CodeBlockActions>
      </CodeBlockHeader>
      <CodeBlockContent>{value}</CodeBlockContent>
    </CodeBlock>
  );
}

/** The first line of a long text, for a list cell that has room for one. */
export function firstLine(value: string): string {
  const line = value.split('\n').find((candidate) => candidate.trim() !== '') ?? '';
  return value.includes('\n') ? `${line} …` : line;
}
