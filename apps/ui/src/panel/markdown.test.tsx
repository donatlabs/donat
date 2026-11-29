import { describe, expect, it } from 'vitest';
import { render } from '@testing-library/react';
import { Markdown, parseMarkdown } from './markdown';

/**
 * A rule's body is the deployment's markdown, shown to whoever may read it.
 * It is drawn as text: no HTML it carries becomes an element, and nothing in
 * it becomes a link.
 */
describe('Markdown', () => {
  it('draws raw HTML as the text it is', () => {
    const { container } = render(
      <Markdown source={'Hello <img src=x onerror="alert(1)"> and <script>alert(2)</script>'} />,
    );
    expect(container.querySelector('img, script')).toBeNull();
    expect(container.textContent).toContain('<img src=x onerror="alert(1)">');
    expect(container.textContent).toContain('<script>alert(2)</script>');
  });

  it('makes no link, whatever the text points at', () => {
    const { container } = render(
      <Markdown source={'[click](javascript:alert(1)) and <https://example.com> and https://example.com'} />,
    );
    expect(container.querySelector('a, [href]')).toBeNull();
    expect(container.textContent).toContain('javascript:alert(1)');
  });

  it('still draws the code and bold it knows', () => {
    const { container } = render(<Markdown source={'A pet is **sold** when `status` says so.'} />);
    expect(container.querySelector('strong')?.textContent).toBe('sold');
    expect(container.querySelector('code')?.textContent).toBe('status');
  });

  it('parses blocks without losing text', () => {
    expect(parseMarkdown('First paragraph.\n\nSecond paragraph.').length).toBe(2);
  });
});
