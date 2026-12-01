import type { ReactElement, ReactNode } from 'react';
import type { ResourceDef } from '@refinest/core';
import { useApp, useRelatedRecord } from '@refinest/react';
import { CheckIcon, ClockIcon, InfoIcon, MinusIcon, type LucideIcon } from 'lucide-react';
import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Card, CardContent, CardDescription, CardHeader } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import type { Presentation, StatusTone } from '../stands/types';
import { useStand } from '../stands/stand-context';
import { fieldsOf, formatDateTime, optionLabel, recordName } from './resource-meta';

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
    const meta = fields.find((candidate) => candidate.name === field);
    // A time is said as a person reads it, as its column says it.
    if (meta?.kind === 'dateTime') return formatDateTime(value);
    // A field with declared options (an invitation's purpose) is said in its words.
    return optionLabel(meta ?? {}, value);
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

/**
 * The record a row is named by, when the presentation titles it by a relation
 * that has a value (an invitation, by the person it is for).
 */
export function titleRelation(
  record: Record<string, unknown>,
  def: ResourceDef | undefined,
  presentation: Presentation,
): { to: string; id: string } | undefined {
  const field = presentation.title ? fieldsOf(def).find((meta) => meta.name === presentation.title) : undefined;
  const value = field ? record[field.name] : undefined;
  if (field?.kind !== 'relation' || !field.to || value === undefined || value === null || value === '') return undefined;
  return { to: field.to, id: String(value) };
}

/**
 * A related record's name, read through the page's batched relation lookup
 * (the same one its name cell already asked); `undefined` until it is read,
 * or when it cannot be.
 */
export function useRelatedName(to: string | undefined, id: string | undefined): string | undefined {
  const app = useApp();
  // The hook is called either way (hooks are); with no key it asks nothing,
  // but it still wants a resource that exists, so a row named by no relation
  // passes the first one registered.
  const resource = to ?? app.registry.list()[0]?.name ?? '';
  const { record, error } = useRelatedRecord(resource, to && id ? id : null);
  const { stand } = useStand();
  if (!to || !id || error || !record) return undefined;
  // Named as that resource's own list names it (a user by their name, not
  // their address), else by its display field.
  const presentation = stand.resources.find((entry) => entry.name === to)?.presentation ?? {};
  return recordTitles(record as Record<string, unknown>, app.registry.get(to), presentation).title || undefined;
}

/**
 * What a row is called aloud — a checkbox's and a menu's label, a delete
 * dialog's list: its title, or, for a row named by a relation, that record's
 * name with the row's own line ("Ada Lovelace, Password recovery"). A row
 * named by its purpose alone does not say whose it is.
 */
export function useRecordLabel(
  record: Record<string, unknown>,
  def: ResourceDef | undefined,
  presentation: Presentation,
): string {
  const relation = titleRelation(record, def, presentation);
  const related = useRelatedName(relation?.to, relation?.id);
  const { title } = recordTitles(record, def, presentation);
  return related ? [related, title].filter(Boolean).join(', ') : title;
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
