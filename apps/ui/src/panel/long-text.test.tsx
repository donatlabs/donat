import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { LongText, firstLine } from './long-text';

describe('a long text', () => {
  it('keeps its lines on the record page, with a title and a copy button', () => {
    const output = 'migrate: 2 applied\nvalidate: refused\n  column stock does not exist';
    render(<LongText title="What the check said" value={output} />);
    const block = screen.getByTestId('long-text');
    expect(block.textContent).toContain('What the check said');
    // The line breaks survive: the text is the value as written.
    expect(block.textContent).toContain('validate: refused');
    expect(block.querySelector('pre, code')?.textContent).toBe(output);
    expect(screen.getByRole('button')).toBeTruthy();
  });

  it('is its first line in a list cell, marked when there is more', () => {
    expect(firstLine('one line')).toBe('one line');
    expect(firstLine('\nmigrate: 2 applied\nvalidate: ok')).toBe('migrate: 2 applied …');
  });
});
