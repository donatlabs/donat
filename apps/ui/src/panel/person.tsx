import type { ReactElement } from 'react';
import { useApp, useRelatedRecord } from '@refinest/react';
import { Link } from 'react-router';
import { Skeleton } from '@/components/ui/skeleton';
import { useStand } from '../stands/stand-context';
import type { StandResource } from '../stands/types';
import { IdValue } from './ids';
import { useCanRead } from './readable';
import { RecordAvatar, recordTitles } from './presentation';

/**
 * Who did something, drawn the one way: the table block's (table-1) name cell
 * — an avatar, the name, the address under it — when the stand declares the
 * resource its sessions' subjects are records of (`presentation.subjects`)
 * and the role may read that table; otherwise the role and the subject as
 * an {@link IdValue}. Never a subject cut to eight characters.
 *
 * Whether the role may read it is the engine's per-role schema's answer
 * (`useCanRead`), asked once a session — never a lookup tried and refused,
 * which the engine would journal as a refused query for every page. A role
 * that may read it gets every person on a page in one batched request (the
 * relation aggregator's `_in`), and a refusal is not asked again.
 *
 * A call with no subject (nobody signed in) says so.
 */
export function PersonCell({
  subject,
  role,
  detail,
  href,
  testId,
}: {
  subject: string | null | undefined;
  role?: string | null;
  /**
   * A word about the row the person is named in, said after the address on
   * the second line (an invitation's "First sign-in").
   */
  detail?: string;
  /** The person's record, when the name should lead to it (a record's details). */
  href?: string;
  testId?: string;
}): ReactElement {
  const { stand } = useStand();
  const people = stand.resources.find((resource) => resource.presentation?.subjects);
  if (!subject) {
    return (
      <span className="text-muted-foreground" data-testid={testId}>
        {role ? `${role} · nobody signed in` : 'nobody signed in'}
      </span>
    );
  }
  if (!people) return <RoleAndSubject subject={subject} role={role} detail={detail} testId={testId} />;
  return (
    <ReadablePerson people={people} subject={subject} role={role} detail={detail} href={href} testId={testId} />
  );
}

/** The person looked up only when the role may read people at all. */
function ReadablePerson(props: {
  people: StandResource;
  subject: string;
  role?: string | null;
  detail?: string;
  href?: string;
  testId?: string;
}): ReactElement {
  const readable = useCanRead(props.people);
  if (readable === undefined) return <Skeleton className="h-8 w-40" aria-busy="true" />;
  if (!readable) {
    return <RoleAndSubject subject={props.subject} role={props.role} detail={props.detail} testId={props.testId} />;
  }
  return <ResolvedPerson {...props} />;
}

function RoleAndSubject({
  subject,
  role,
  detail,
  testId,
}: {
  subject: string;
  role?: string | null;
  detail?: string;
  testId?: string;
}): ReactElement {
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-muted-foreground" data-testid={testId}>
      {role ? <span className="shrink-0">{role}</span> : null}
      {role ? <span aria-hidden="true">·</span> : null}
      <IdValue value={subject} label="subject" />
      {detail ? <span aria-hidden="true">·</span> : null}
      {detail ? <span className="shrink-0">{detail}</span> : null}
    </span>
  );
}

/** The subject looked up as a record; the role and id when it is not one the role may read. */
function ResolvedPerson({
  people,
  subject,
  role,
  detail,
  href,
  testId,
}: {
  people: StandResource;
  subject: string;
  role?: string | null;
  detail?: string;
  href?: string;
  testId?: string;
}): ReactElement {
  const app = useApp();
  const { record, isLoading, error } = useRelatedRecord(people.name, subject);
  if (isLoading) return <Skeleton className="h-8 w-40" aria-busy="true" />;
  const row = !error && record ? (record as Record<string, unknown>) : undefined;
  const pick = (field?: string) => {
    const value = field && row ? row[field] : undefined;
    return value === undefined || value === null || value === '' ? undefined : String(value);
  };
  // Named the way their own page titles them: the presentation's title (a
  // name), else the display field (an address) — never the bare subject for
  // somebody who simply has no name.
  const name = row
    ? [recordTitles(row, app.registry.get(people.name), people.presentation ?? {}).title].find(
        (title) => title && title !== subject,
      )
    : undefined;
  if (!row || !name) return <RoleAndSubject subject={subject} role={role} detail={detail} testId={testId} />;
  const address = pick(people.presentation?.subtitle);
  return (
    <span className="flex min-w-0 items-center gap-3" data-testid={testId} title={subject}>
      <RecordAvatar name={name} />
      <span className="flex min-w-0 flex-col">
        {href ? (
          <Link to={href} className="truncate font-medium hover:underline hover:underline-offset-4">
            {name}
          </Link>
        ) : (
          <span className="truncate font-medium">{name}</span>
        )}
        <span className="truncate text-xs text-muted-foreground">
          {[address !== name ? address : undefined, role, detail].filter(Boolean).join(' · ')}
        </span>
      </span>
    </span>
  );
}
