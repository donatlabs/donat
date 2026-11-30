import type { ReactElement, ReactNode } from 'react';
import { LockIcon } from 'lucide-react';
import { Badge } from '@/components/ui/badge';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';

/**
 * Read-only, said once per declared thing: an outline badge with a lock and
 * the file (or the environment) it is declared in, beside a page's title
 * (section-header-3's badge) or a card's (settings-11's card head). How it
 * changes — always with a deploy — is in its tooltip, and said to assistive
 * technology with the badge, so nobody has to hover to learn it.
 *
 * It replaces the page-wide "set at deploy time" notes: a screen's first
 * screenful is its content, and what cannot be changed here says so where it
 * is drawn. Nothing in the panel edits a declaration, so a badge never sits
 * beside a control that would.
 */
export function DeclaredIn({
  file,
  how = 'It changes with a deploy, never here.',
  className,
  testId,
}: {
  /** What declares it: `mcp.yaml`, `scim.yaml`, `DONAT_AUTH_*`. */
  file: string;
  /** How it changes, in one sentence: the tooltip. */
  how?: ReactNode;
  className?: string;
  testId?: string;
}): ReactElement {
  return (
    <Tooltip>
      <TooltipTrigger
        render={
          <Badge
            variant="outline"
            tabIndex={0}
            className={cn('font-normal text-muted-foreground', className)}
            data-testid={testId ?? 'declared-in'}
          />
        }
      >
        <LockIcon aria-hidden="true" />
        Declared in <span className="font-mono text-foreground">{file}</span>
        <span className="sr-only">. {how}</span>
      </TooltipTrigger>
      <TooltipContent className="max-w-xs text-pretty">{how}</TooltipContent>
    </Tooltip>
  );
}
