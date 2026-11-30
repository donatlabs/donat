import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { TooltipProvider } from '@/components/ui/tooltip';
import { DeclaredIn } from './declared';

/** The one way a screen says something is declared, not edited here. */
describe('DeclaredIn', () => {
  it('names the file in code, with a lock, and says how it changes to assistive technology too', () => {
    render(
      <TooltipProvider>
        <DeclaredIn file="mcp.yaml" how="Reviewed with donat mcp pin." />
      </TooltipProvider>,
    );
    const badge = screen.getByTestId('declared-in');
    expect(badge.className).toContain('rounded');
    expect(badge.querySelector('.lucide-lock')).not.toBeNull();
    expect(badge.querySelector('.font-mono')?.textContent).toBe('mcp.yaml');
    expect(badge.textContent).toBe('Declared in mcp.yaml. Reviewed with donat mcp pin.');
    // Reachable by keyboard, so its tooltip opens without a pointer.
    expect(badge.getAttribute('tabindex')).toBe('0');
  });

  it('says it changes with a deploy when nothing more is said', () => {
    render(
      <TooltipProvider>
        <DeclaredIn file="scim.yaml" testId="mine" />
      </TooltipProvider>,
    );
    expect(screen.getByTestId('mine').textContent).toContain('It changes with a deploy, never here.');
  });
});
