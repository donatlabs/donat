import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { SendIcon } from 'lucide-react';
import { StatusBadge, YesNoBadge } from './presentation';

/** A badge's icon is lucide's svg, named by its class: `lucide-check`, `lucide-x`. */
const iconOf = (testId: string) => screen.getByTestId(testId).querySelector('svg')?.getAttribute('class') ?? '';

describe('StatusBadge', () => {
  it('draws each tone’s own icon, and neutral is no longer a cross', () => {
    render(
      <>
        <StatusBadge label="Active" tone="positive" testId="positive" />
        <StatusBadge label="Waiting" tone="waiting" testId="waiting" />
        <StatusBadge label="Revoked" tone="neutral" testId="neutral" />
        <StatusBadge label="Failed" tone="negative" testId="negative" />
      </>,
    );
    expect(iconOf('positive')).toContain('lucide-check');
    expect(iconOf('waiting')).toContain('lucide-clock');
    expect(iconOf('neutral')).toContain('lucide-minus');
    expect(iconOf('neutral')).not.toContain('lucide-x');
    expect(screen.getByTestId('negative').getAttribute('data-variant')).toBe('destructive');
  });

  it('draws an info state as the word alone', () => {
    render(<StatusBadge label="Signed out everywhere" tone="info" testId="info" />);
    expect(screen.getByTestId('info').querySelector('svg')).toBeNull();
    expect(screen.getByTestId('info').textContent).toBe('Signed out everywhere');
  });

  it('takes the screen’s own icon, or none', () => {
    render(
      <>
        <StatusBadge label="Sent" tone="waiting" icon={SendIcon} testId="sent" />
        <StatusBadge label="Plain" tone="positive" icon={null} testId="plain" />
      </>,
    );
    expect(iconOf('sent')).toContain('lucide-send');
    expect(screen.getByTestId('plain').querySelector('svg')).toBeNull();
  });
});

describe('YesNoBadge', () => {
  it('is a filled check for yes and a muted dash for no', () => {
    render(
      <>
        <YesNoBadge value testId="yes" />
        <YesNoBadge value={false} testId="no" />
        <YesNoBadge value yes="Served" testId="served" />
      </>,
    );
    expect(screen.getByTestId('yes').textContent).toBe('Yes');
    expect(iconOf('yes')).toContain('lucide-check');
    expect(screen.getByTestId('no').textContent).toBe('No');
    expect(iconOf('no')).toContain('lucide-minus');
    expect(screen.getByTestId('served').textContent).toBe('Served');
  });
});
