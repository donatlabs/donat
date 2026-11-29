import type { ReactElement, ReactNode } from 'react';
import type { ResourceDef } from '@refinest/core';
import {
  CalendarIcon,
  CheckIcon,
  ClockIcon,
  HashIcon,
  InfoIcon,
  Link2Icon,
  ToggleLeftIcon,
  XIcon,
  type LucideIcon,
} from 'lucide-react';
import { Avatar, AvatarFallback } from '@/components/ui/avatar';
import { Badge } from '@/components/ui/badge';
import { Card, CardAction, CardContent, CardDescription, CardHeader, CardTitle } from '@/components/ui/card';
import { cn } from '@/lib/utils';
import type { Presentation, StatusTone } from '../stands/types';
import { useStand } from '../stands/stand-context';
import { fieldsOf, recordName, type FieldKind } from './resource-meta';

/**
 * The pieces every record is drawn with, on the "Donat" blocks they come
 * from: the status badge and the avatar-and-two-lines name cell of the table
 * block (table-1), the summary tile and the section card of the account block
 * (account-1).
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
  const pick = (field?: string) => {
    const value = field ? record[field] : undefined;
    return value === undefined || value === null || value === '' ? undefined : String(value);
  };
  // A relation names the record through the related row (shown by the
  // caller); as text — labels, a missing relation — it is the line under it
  // or the display field, never the related row's raw id.
  const byRelation =
    presentation.title !== undefined &&
    fieldsOf(def).find((field) => field.name === presentation.title)?.kind === 'relation';
  const title = byRelation
    ? (pick(presentation.subtitle) ?? recordName(record, def))
    : (pick(presentation.title) ?? recordName(record, def));
  const subtitle = pick(presentation.subtitle);
  return { title, subtitle: subtitle && subtitle !== title ? subtitle : undefined };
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

const TONES: Record<StatusTone, { icon: LucideIcon; variant: 'outline' | 'destructive'; className?: string }> = {
  positive: { icon: CheckIcon, variant: 'outline' },
  waiting: { icon: ClockIcon, variant: 'outline', className: 'text-muted-foreground' },
  negative: { icon: InfoIcon, variant: 'destructive' },
  neutral: { icon: XIcon, variant: 'outline', className: 'text-muted-foreground' },
};

/** A record's state, as the table block draws a status: an icon and a word. */
export function StatusBadge({ label, tone }: { label: string; tone: StatusTone }): ReactElement {
  const style = TONES[tone];
  const Icon = style.icon;
  return (
    <Badge variant={style.variant} className={cn(style.className)}>
      <Icon />
      {label}
    </Badge>
  );
}

const KIND_ICONS: Record<FieldKind, LucideIcon> = {
  string: HashIcon,
  email: HashIcon,
  number: HashIcon,
  boolean: ToggleLeftIcon,
  dateTime: CalendarIcon,
  relation: Link2Icon,
};

export function kindIcon(kind: FieldKind): LucideIcon {
  return KIND_ICONS[kind];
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

/**
 * A titled section card: the account block's card head (title and a muted
 * line above a rule, an action to the right) over its body.
 */
export function SectionCard({
  id,
  title,
  description,
  action,
  children,
  flush = false,
}: {
  id?: string;
  title: string;
  description?: string;
  action?: ReactNode;
  children: ReactNode;
  /** The body is a list that runs to the card's edges. */
  flush?: boolean;
}): ReactElement {
  return (
    <Card id={id} className={cn('scroll-mt-6', flush && 'gap-0 py-0')}>
      <CardHeader className={cn('border-b', flush && 'py-4 [.border-b]:pb-4')}>
        <CardTitle>
          <h2>{title}</h2>
        </CardTitle>
        {description ? <CardDescription>{description}</CardDescription> : null}
        {action ? <CardAction>{action}</CardAction> : null}
      </CardHeader>
      {flush ? children : <CardContent className="pt-6">{children}</CardContent>}
    </Card>
  );
}

/** One label/value row inside a flush section card: the description-list block (description-list-1). */
export function DetailRow({ label, children }: { label: string; children: ReactNode }): ReactElement {
  return (
    <div className="grid grid-cols-1 gap-x-6 gap-y-1 px-6 py-4 md:grid-cols-12">
      <dt className="col-span-4 text-sm font-medium text-foreground">{label}</dt>
      <dd className="col-span-8 min-w-0 text-sm break-words text-muted-foreground">{children}</dd>
    </div>
  );
}
