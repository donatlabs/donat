import type { ReactElement, ReactNode } from 'react';
import type { ResourceDef } from '@refinest/core';
import { CheckIcon, ClockIcon, InfoIcon, MinusIcon, type LucideIcon } from 'lucide-react';
import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import type { Presentation, StatusTone } from '../stands/types';
import { useStand } from '../stands/stand-context';
import { fieldsOf, optionLabel, recordName } from './resource-meta';

/**
 * The pieces every record is drawn with, on the "Donat" blocks they come
 * from: the status badge and the avatar-and-two-lines name cell of the table
 * block (table-1), the yes/no badge, and the summary tile of the account
 * block (account-1). The section card is `SectionCard`, in `page.tsx`.
 */

/** What the stand declared about presenting this resource; `{}` when nothing. */
export function usePresentation(resource: string): Presentation {
  const { stand } = useStand();
  return stand.resources.find((entry) => entry.name === resource)?.presentation ?? {};
}

/** The record's name and the line under it, as the presentation declares them. */
export function recordTitles(
  record: Record<string, unknown>,
  def: ResourceDef | undefined,
  presentation: Presentation,
): { title: string; subtitle?: string } {
  const fields = fieldsOf(def);
  const pick = (field?: string) => {
    const value = field ? record[field] : undefined;
    if (value === undefined || value === null || value === '') return undefined;
    // A field with declared options (an invitation's purpose) is said in its words.
    return optionLabel(fields.find((meta) => meta.name === field) ?? {}, value);
  };
  // A relation names the record through the related row (shown by the
  // caller); as text — labels, a missing relation — it is the line under it
  // or the display field, never the related row's raw id.
  const byRelation =
    presentation.title !== undefined &&
    fields.find((field) => field.name === presentation.title)?.kind === 'relation';
  const title = byRelation
    ? (pick(presentation.subtitle) ?? recordName(record, def))
    : (pick(presentation.title) ?? recordName(record, def));
  const subtitle = pick(presentation.subtitle);
  // Named by a related row, the record's title on screen is that row's name,
  // so the line under it is still worth saying even when it is also the
  // textual fallback (an invitation's purpose under the person it is for).
  const relationNames =
    byRelation && record[presentation.title!] !== undefined && record[presentation.title!] !== null && record[presentation.title!] !== '';
  return { title, subtitle: subtitle && (relationNames || subtitle !== title) ? subtitle : undefined };
}

export function initials(name: string): string {
  const words = name.replace(/@.*/, '').split(/[\s._-]+/).filter(Boolean);
  return ((words[0]?.[0] ?? '?') + (words[1]?.[0] ?? words[0]?.[1] ?? '')).toUpperCase();
}

export function RecordAvatar({ name, size = 'sm' }: { name: string; size?: 'sm' | 'lg' }): ReactElement {
  return (
    <Avatar
      size={size === 'lg' ? 'lg' : 'sm'}
      aria-hidden="true"
      className={size === 'lg' ? 'size-14 rounded-xl after:rounded-xl' : undefined}
    >
      <AvatarFallback className={size === 'lg' ? 'rounded-xl text-base font-medium' : undefined}>
        {initials(name)}
      </AvatarFallback>
    </Avatar>
  );
}

const TONES: Record<StatusTone, { icon: LucideIcon | null; variant: 'outline' | 'destructive'; className?: string }> = {
  positive: { icon: CheckIcon, variant: 'outline' },
  waiting: { icon: ClockIcon, variant: 'outline', className: 'text-muted-foreground' },
  negative: { icon: InfoIcon, variant: 'destructive' },
  // Ended, off, not served: a dash, never table-1's ✗ — an ended key or a
  // routine sign-out is not a failure.
  neutral: { icon: MinusIcon, variant: 'outline', className: 'text-muted-foreground' },
  // An event worth naming, with no judgement on it: the word alone.
  info: { icon: null, variant: 'outline' },
};

/**
 * A state, as the table block (table-1) draws a status: an icon and a word.
 * The tone gives the look and a default icon; `icon` overrides it (a Send
 * for "Sent", a shield for "Refused") and `null` draws none. A screen keeps
 * one map from its states to label, tone and icon, and draws every one of
 * them through here, so a tile, a row and a detail say it the same way.
 */
export function StatusBadge({
  label,
  tone,
  icon,
  className,
  testId,
}: {
  label: string;
  tone: StatusTone;
  icon?: LucideIcon | null;
  className?: string;
  testId?: string;
}): ReactElement {
  const style = TONES[tone];
  const Icon = icon === undefined ? style.icon : icon;
  return (
    <Badge variant={style.variant} className={cn(style.className, className)} data-testid={testId}>
      {Icon ? <Icon /> : null}
      {label}
    </Badge>
  );
}

/**
 * Yes or no, the one way: a filled badge with a check, or a muted outline
 * with a dash. A boolean field, a served operation, a setting.
 */
export function YesNoBadge({
  value,
  yes = 'Yes',
  no = 'No',
  testId,
}: {
  value: boolean;
  yes?: string;
  no?: string;
  testId?: string;
}): ReactElement {
  return value ? (
    <Badge variant="secondary" data-testid={testId}>
      <CheckIcon data-icon="inline-start" />
      {yes}
    </Badge>
  ) : (
    <Badge variant="outline" className="text-muted-foreground" data-testid={testId}>
      <MinusIcon data-icon="inline-start" />
      {no}
    </Badge>
  );
}

/** One fact at a glance: the account block's summary tile. */
export function SummaryTile({
  icon: Icon,
  title,
  children,
  detail,
}: {
  icon: LucideIcon;
  title: string;
  children: ReactNode;
  detail?: string;
}): ReactElement {
  return (
    <Card>
      <CardHeader>
        <CardDescription className="flex items-center gap-2">
          <Icon className="size-4" />
          {title}
        </CardDescription>
      </CardHeader>
      <CardContent className="flex flex-1 flex-col gap-2">
        <div className="min-w-0 truncate text-lg font-medium tracking-tight text-foreground">{children}</div>
        {detail ? <p className="text-xs text-pretty text-muted-foreground">{detail}</p> : null}
      </CardContent>
    </Card>
  );
}
