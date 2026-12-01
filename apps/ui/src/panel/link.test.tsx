import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { ExternalLink } from './link';

describe('an address outside the panel', () => {
  it('opens in a new tab and tells the page nothing about where it came from', () => {
    const href = 'https://buy.stripe.com/test_team?client_reference_id=6a1c0000-0000-4000-8000-0000000000a1';
    render(<ExternalLink href={href} />);
    const link = screen.getByRole('link');
    expect(link.getAttribute('href')).toBe(href);
    expect(link.getAttribute('target')).toBe('_blank');
    expect(link.getAttribute('rel')).toBe('noopener noreferrer');
    expect(link.textContent).toBe(href);
  });

  it('is text, not a link, when the value is not an https address', () => {
    render(<ExternalLink href="javascript:alert(1)" />);
    expect(screen.queryByRole('link')).toBeNull();
    expect(screen.getByText('javascript:alert(1)')).toBeTruthy();
  });
});
