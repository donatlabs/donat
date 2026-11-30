import type { ReactElement } from 'react';
import { useRelatedRecord } from '@refinest/react';
import { Link } from 'react-router';
import { Skeleton } from '@/components/ui/skeleton';
import { useStand } from '../stands/stand-context';
import type { StandResource } from '../stands/types';
import { IdValue } from './ids';
import { useCanRead } from './readable';
import { RecordAvatar } from './presentation';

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
  href,
  testId,
}: {
  subject: string | null | undefined;
  role?: string | null;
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
  if (!people) return <RoleAndSubject subject={subject} role={role} testId={testId} />;
  return <ReadablePerson people={people} subject={subject} role={role} href={href} testId={testId} />;
}

/** The person looked up only when the role may read people at all. */
function ReadablePerson(props: {
  people: StandResource;
  subject: string;
  role?: string | null;
  href?: string;
  testId?: string;
}): ReactElement {
  const readable = useCanRead(props.people);
  if (readable === undefined) return <Skeleton className="h-8 w-40" aria-busy="true" />;
  if (!readable) return <RoleAndSubject subject={props.subject} role={props.role} testId={props.testId} />;
  return <ResolvedPerson {...props} />;
}

function RoleAndSubject({
  subject,
  role,
  testId,
}: {
  subject: string;
  role?: string | null;
  testId?: string;
}): ReactElement {
  return (
    <span className="flex min-w-0 items-center gap-1.5 text-muted-foreground" data-testid={testId}>
      {role ? <span className="shrink-0">{role}</span> : null}
      {role ? <span aria-hidden="true">·</span> : null}
      <IdValue value={subject} label="subject" />
    </span>
  );
}

/** The subject looked up as a record; the role and id when it is not one the role may read. */
function ResolvedPerson({
  people,
  subject,
  role,
  href,
  testId,
}: {
  people: StandResource;
  subject: string;
  role?: string | null;
  href?: string;
  testId?: string;
}): ReactElement {
  const { record, isLoading, error } = useRelatedRecord(people.name, subject);
  if (isLoading) return <Skeleton className="h-8 w-40" aria-busy="true" />;
  const row = !error && record ? (record as Record<string, unknown>) : undefined;
  const pick = (field?: string) => {
    const value = field && row ? row[field] : undefined;
    return value === undefined || value === null || value === '' ? undefined : String(value);
  };
  const name = pick(people.presentation?.title) ?? pick(people.definition?.displayField);
  if (!row || !name) return <RoleAndSubject subject={subject} role={role} testId={testId} />;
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
          {[address !== name ? address : undefined, role].filter(Boolean).join(' · ')}
        </span>
      </span>
    </span>
  );
}
