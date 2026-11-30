import { describe, expect, it } from 'vitest';
import { render, screen } from '@testing-library/react';
import { Badge } from '@/components/ui/badge';
import { Page, PageHeader, Section, SectionCard } from './page';

describe('Page', () => {
  it('is one centred max-w-6xl column with the blocks’ padding', () => {
    render(<Page testId="page">x</Page>);
    const page = screen.getByTestId('page');
    for (const name of ['mx-auto', 'max-w-6xl', 'px-4', 'py-6', 'sm:px-6', 'lg:px-8']) {
      expect(page.className).toContain(name);
    }
  });

  it('runs the width of the shell for the record page alone', () => {
    render(
      <Page testId="page" width="full">
        x
      </Page>,
    );
    expect(screen.getByTestId('page').className).not.toContain('max-w-6xl');
    expect(screen.getByTestId('page').className).not.toContain('mx-auto');
  });
});

describe('PageHeader', () => {
  it('has the one h1, a badge beside it, a capped line and actions', () => {
    render(
      <PageHeader
        title="Calls"
        badge={<Badge variant="secondary">Your rows</Badge>}
        description="Every call made into this deployment."
        actions={<button type="button">Export</button>}
      />,
    );
    const title = screen.getByRole('heading', { level: 1, name: 'Calls' });
    expect(title.parentElement?.textContent).toContain('Your rows');
    expect(screen.getByText('Every call made into this deployment.').className).toContain('max-w-2xl');
    expect(screen.getByRole('button', { name: 'Export' })).toBeTruthy();
    expect(title.closest('header')?.className).toContain('sm:flex-row');
  });
});

describe('Section', () => {
  it('is a section named by its h2', () => {
    render(
      <Section id="journal-calls" title="Calls" description="Newest first." actions={<button type="button">Range</button>}>
        <p>rows</p>
      </Section>,
    );
    expect(screen.getByRole('region', { name: 'Calls' })).toBeTruthy();
    expect(screen.getByRole('heading', { level: 2, name: 'Calls' }).className).toContain('heading-sm');
  });
});

describe('SectionCard', () => {
  it('is the ruled card head: h2 heading-xs, a badge, a line and an action', () => {
    render(
      <SectionCard
        title="SCIM endpoint"
        badge={<Badge variant="outline">On</Badge>}
        description="Where your provider sends people."
        action={<button type="button">Copy</button>}
        testId="card"
      >
        <p>body</p>
      </SectionCard>,
    );
    const heading = screen.getByRole('heading', { level: 2, name: 'SCIM endpoint' });
    expect(heading.className).toContain('heading-xs');
    const header = screen.getByTestId('card').querySelector('[data-slot="card-header"]');
    expect(header?.classList.contains('border-b')).toBe(true);
    expect(header?.className).toContain('max-sm:grid-cols-1!');
    expect(header?.textContent).toContain('On');
    expect(screen.getByText('body').closest('[data-slot="card-content"]')).not.toBeNull();
  });

  it('puts a flush body straight under the head', () => {
    render(
      <SectionCard title="Keys" flush testId="card">
        <ul data-testid="list" />
      </SectionCard>,
    );
    expect(screen.getByTestId('list').parentElement).toBe(screen.getByTestId('card'));
  });

  it('draws a head with no body without the rule (settings-9’s collapsed card)', () => {
    render(<SectionCard title="Password" description="Last changed in March." testId="card" />);
    const header = screen.getByTestId('card').querySelector('[data-slot="card-header"]');
    expect(header?.classList.contains('border-b')).toBe(false);
    expect(header?.className).toContain('max-sm:grid-cols-1!');
  });
});
