import type { ReactElement, ReactNode } from 'react';
import type { LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Item, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from '@/components/ui/item';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { FormError } from '../components/auth-card';

/** One fact the person judges a request by: "Its answer will be sent to …". */
export interface ConsentFact {
  icon: LucideIcon;
  label: string;
  value: ReactNode;
  testId: string;
  /** A code read character by character. */
  mono?: boolean;
}

/**
 * The decision both `/connect` and `/device` ask for — may this application
 * act as you — said one way: the facts as sign-in-11's outlined list
 * (`Item variant="outline"`), the sentence of what allowing means, a refusal
 * of the last answer above the buttons, and Allow over Deny at the frame's
 * size.
 */
export function ConsentSummary({
  facts,
  warning,
  error,
  busy,
  onAllow,
  onDeny,
  testIdPrefix,
}: {
  facts: ConsentFact[];
  warning: ReactNode;
  error: string;
  busy: boolean;
  onAllow: () => void;
  onDeny: () => void;
  /** `connect` → `connect-allow`, `connect-deny`, `connect-error`. */
  testIdPrefix: string;
}): ReactElement {
  return (
    <>
      <ItemGroup className="gap-2">
        {facts.map((fact) => {
          const Icon = fact.icon;
          return (
            <Item key={fact.testId} variant="outline" size="sm" role="listitem">
              <ItemMedia variant="icon">
                <Icon aria-hidden="true" />
              </ItemMedia>
              <ItemContent>
                <ItemDescription>{fact.label}</ItemDescription>
                <ItemTitle
                  className={cn('line-clamp-none break-all', fact.mono && 'font-mono tracking-widest')}
                  data-testid={fact.testId}
                >
                  {fact.value}
                </ItemTitle>
              </ItemContent>
            </Item>
          );
        })}
      </ItemGroup>
      <p className="text-sm text-pretty text-muted-foreground">{warning}</p>
      <FormError testId={`${testIdPrefix}-error`}>{error}</FormError>
      <div className="flex flex-col gap-2">
        <Button type="button" size="lg" className="w-full" data-testid={`${testIdPrefix}-allow`} disabled={busy} onClick={onAllow}>
          {busy ? <Spinner data-icon="inline-start" /> : null}
          {busy ? 'Connecting…' : 'Allow'}
        </Button>
        <Button
          type="button"
          variant="outline"
          size="lg"
          className="w-full"
          data-testid={`${testIdPrefix}-deny`}
          disabled={busy}
          onClick={onDeny}
        >
          Deny
        </Button>
      </div>
    </>
  );
}
