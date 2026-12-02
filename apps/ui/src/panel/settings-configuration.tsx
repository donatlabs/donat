import { useEffect, useRef, useState, type FormEvent, type ReactElement } from 'react';
import { PlusIcon, XIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { CardContent, CardFooter } from '@/components/ui/card';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { InputGroup, InputGroupInput } from '@/components/ui/input-group';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { useAuth } from '@/auth/auth-context';
import { mcpErrorMessage } from '../data/mcp-client';
import { useMcpClient, useToolCall } from './agent';
import { ConfirmDialog } from './confirm';
import { DatabasesCard, SecretsCard } from './settings-configuration-data';
import { notify } from './notify';
import { Page, PageHeader, SectionCard } from './page';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';

/**
 * Configuration: who may change this deployment's configuration, and what
 * its draft changes (ADR platform/010). Built from the settings block
 * settings-7 — cards with a ruled head, the Teams card's table of names with
 * a badge each, a field to add one, and a footer with its note and Save —
 * inside settings-1's sections.
 *
 * Shown only to a role the served configuration names as an editor: the
 * engine lists `config_editors` to that role alone, and the settings nav
 * offers this section by that tool. Everything here goes through the engine's
 * configuration tools with the person's own session, as their agent's would:
 * `config_editors` and `config_set_editors` for the editors, `config_diff`
 * for what the draft changes. Saving writes the draft; nothing is served
 * differently until the draft is published.
 *
 * Publishing (`config_publish`) queues the draft as a release for the
 * applier, which checks it against the database and makes it current or
 * refuses it with the reason; the Releases card (`config_releases`, the same
 * settings-7 table) says which, and publishes an earlier release again
 * (`config_republish`) behind dialog-1's confirmation.
 *
 * Between them, the databases and their tables and the kept secrets
 * (`settings-configuration-data.tsx`).
 */

const TITLE = 'Configuration';
const DESCRIPTION =
  'Who may change this deployment’s databases, tables and permissions, and what the draft changes. Changes are saved to the draft and take effect when it is published.';

/** The settings nav offers this section to a role listed this tool. */
export const CONFIGURATION_TOOL = 'config_editors';

/** A role name the engine accepts: lower-case letters, digits and `_`, from a letter. */
const ROLE_NAME = /^[a-z][a-z0-9_]*$/;

interface Editors {
  served: string[];
  draft: string[];
}

interface Change {
  path: string;
  kind: 'added' | 'changed' | 'deleted';
}

const KIND_LABEL: Record<Change['kind'], string> = { added: 'Added', changed: 'Changed', deleted: 'Deleted' };

interface Release {
  number: number;
  state: 'queued' | 'applied' | 'refused';
  current: boolean;
  outcome: string | null;
  created_by: string;
  created_at: string;
}

export function ConfigurationSettingsScreen(): ReactElement {
  // A save, a publication: the cards below read the draft and the releases again.
  const [changed, setChanged] = useState(0);
  const touched = () => setChanged((n) => n + 1);
  return (
    <Page testId="settings-configuration">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      <EditorsCard onSaved={touched} />
      <DatabasesCard changed={changed} onChanged={touched} />
      <SecretsCard />
      <DraftCard changed={changed} onPublished={touched} />
      <ReleasesCard changed={changed} onPublished={touched} />
    </Page>
  );
}

/** While a release waits for the applier, how often the screen asks what it decided. */
const WAITING_LOOK_MS = 3000;

/** Read the releases again every few seconds while one waits for the applier. */
function useWhileWaiting(waiting: boolean, refresh: () => void, onDecided: () => void): void {
  const wasWaiting = useRef(waiting);
  useEffect(() => {
    if (wasWaiting.current && !waiting) onDecided();
    wasWaiting.current = waiting;
    if (!waiting) return;
    const timer = window.setInterval(refresh, WAITING_LOOK_MS);
    return () => window.clearInterval(timer);
  }, [waiting, refresh, onDecided]);
}

/** Read `call` again whenever `changed` moves past its first value. */
function useReloadOn(changed: number, reload: () => void): void {
  useEffect(() => {
    if (changed > 0) reload();
  }, [changed, reload]);
}

function EditorsCard({ onSaved }: { onSaved: () => void }): ReactElement {
  const editors = useToolCall<Editors>('config_editors', {});
  const client = useMcpClient();
  const own = useOwnRole();
  const [chosen, setChosen] = useState<string[] | null>(null);
  const [adding, setAdding] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  const loaded = editors.status === 'ready' ? editors.data : null;
  // What the draft says, until the person changes it here.
  useEffect(() => {
    if (loaded) setChosen(loaded.draft);
  }, [loaded]);

  if (editors.status === 'failed') {
    return (
      <ErrorState
        title="Who edits the configuration could not be read"
        description={editors.message}
        action={<RetryButton onRetry={editors.reload} />}
      />
    );
  }
  if (!loaded || !chosen) {
    return (
      <SectionCard title="Editors" description="Loading…">
        <CardContent className="flex flex-col gap-3 py-4" aria-busy="true">
          <Skeleton className="h-5 w-40" />
          <Skeleton className="h-5 w-32" />
        </CardContent>
      </SectionCard>
    );
  }

  const unchanged = chosen.length === loaded.draft.length && chosen.every((role, i) => role === loaded.draft[i]);
  const losesOwnAccess = own !== null && loaded.served.includes(own) && !chosen.includes(own);

  const add = (event: FormEvent) => {
    event.preventDefault();
    const role = adding.trim();
    if (!ROLE_NAME.test(role)) {
      setProblem('A role name is lower-case letters, digits and _, starting with a letter.');
      return;
    }
    setProblem(null);
    setAdding('');
    if (!chosen.includes(role)) setChosen([...chosen, role]);
  };

  const save = async () => {
    setSaving(true);
    try {
      await client.callTool('config_set_editors', { editors: chosen });
      notify.success('Saved to the draft', 'The editors change when the draft is published.');
      editors.reload();
      onSaved();
    } catch (error) {
      notify.error('The editors could not be saved', mcpErrorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  return (
    <SectionCard
      title="Editors"
      description="The roles whose people may change the configuration, from this screen or through their AI assistant. Everyone with one of these roles gets the same access."
      testId="configuration-editors"
    >
      <CardContent className="flex flex-col gap-4 py-4">
        <div className="overflow-x-auto">
          <Table className="w-full">
            <TableHeader>
              <TableRow>
                <TableHead>Role</TableHead>
                <TableHead>Status</TableHead>
                <TableHead className="text-right">
                  <span className="sr-only">Remove</span>
                </TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {chosen.map((role) => {
                const now = loaded.served.includes(role);
                return (
                  <TableRow key={role} data-testid={`editor-${role}`}>
                    <TableCell className="font-medium">
                      {role}
                      {role === own ? <span className="ml-2 text-sm text-muted-foreground">(you)</span> : null}
                    </TableCell>
                    <TableCell>
                      <StatusBadge
                        label={now ? 'Editor now' : 'After publishing'}
                        tone={now ? 'positive' : 'waiting'}
                      />
                    </TableCell>
                    <TableCell className="text-right">
                      <Button
                        variant="ghost"
                        size="icon"
                        aria-label={`Remove ${role}`}
                        disabled={chosen.length === 1}
                        onClick={() => setChosen(chosen.filter((other) => other !== role))}
                      >
                        <XIcon />
                      </Button>
                    </TableCell>
                  </TableRow>
                );
              })}
              {loaded.served
                .filter((role) => !chosen.includes(role))
                .map((role) => (
                  <TableRow key={role} data-testid={`editor-${role}`}>
                    <TableCell className="font-medium text-muted-foreground line-through">{role}</TableCell>
                    <TableCell>
                      <StatusBadge label="Removed after publishing" tone="neutral" />
                    </TableCell>
                    <TableCell className="text-right">
                      <Button variant="ghost" size="sm" onClick={() => setChosen([...chosen, role])}>
                        Keep
                      </Button>
                    </TableCell>
                  </TableRow>
                ))}
            </TableBody>
          </Table>
        </div>
        <form onSubmit={add} className="max-w-md">
          <Field data-invalid={problem ? true : undefined}>
            <FieldLabel htmlFor="configuration-add-editor">Add a role</FieldLabel>
            <div className="flex gap-2">
              <InputGroup className="flex-1">
                <InputGroupInput
                  id="configuration-add-editor"
                  value={adding}
                  placeholder="analyst"
                  autoComplete="off"
                  aria-invalid={problem ? true : undefined}
                  onChange={(event) => setAdding(event.target.value)}
                />
              </InputGroup>
              <Button type="submit" variant="outline" disabled={!adding.trim()}>
                <PlusIcon />
                Add
              </Button>
            </div>
            {problem ? <FieldError>{problem}</FieldError> : null}
          </Field>
        </form>
        {losesOwnAccess ? (
          <FieldDescription className="text-destructive" data-testid="configuration-own-access">
            Your role is not in the list: once the draft is published you can no longer change the configuration.
          </FieldDescription>
        ) : null}
      </CardContent>
      <CardFooter className="flex flex-col items-start justify-between gap-3 border-t md:flex-row md:items-center">
        <p className="text-sm text-muted-foreground">Saved to the draft; takes effect when the draft is published.</p>
        <Button onClick={save} disabled={unchanged || saving}>
          Save
        </Button>
      </CardFooter>
    </SectionCard>
  );
}

/** The role the person's session acts as; `null` until it is read. */
function useOwnRole(): string | null {
  const auth = useAuth();
  const [role, setRole] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    void auth.session().then(
      (session) => live && setRole(session.role ?? null),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [auth]);
  return role;
}

function DraftCard({ changed, onPublished }: { changed: number; onPublished: () => void }): ReactElement {
  const diff = useToolCall<{ changes: Change[] }>('config_diff', {});
  const releases = useToolCall<{ releases: Release[] }>('config_releases', {});
  const client = useMcpClient();
  const [publishing, setPublishing] = useState(false);
  useReloadOn(changed, diff.reload);
  useReloadOn(changed, releases.reload);
  if (diff.status === 'failed') {
    return (
      <ErrorState
        title="What the draft changes could not be read"
        description={diff.message}
        action={<RetryButton onRetry={diff.reload} />}
      />
    );
  }
  const changes = diff.status === 'ready' ? diff.data.changes : null;
  const waiting =
    releases.status === 'ready' ? releases.data.releases.find((release) => release.state === 'queued') : undefined;

  const publish = async () => {
    setPublishing(true);
    try {
      const queued = await client.callTool<{ release: number }>('config_publish', {});
      notify.success(`Published as release ${queued.release}`, 'The applier checks it against the database, then it is served.');
      onPublished();
    } catch (error) {
      notify.error('The draft could not be published', mcpErrorMessage(error));
    } finally {
      setPublishing(false);
    }
  };

  return (
    <SectionCard
      title="Draft"
      description="What the draft changes from the configuration being served."
      testId="configuration-draft"
    >
      <CardContent className="py-4">
        {changes === null ? (
          <Skeleton className="h-5 w-56" aria-busy="true" />
        ) : changes.length === 0 ? (
          <p className="text-sm text-muted-foreground">The draft is the same as what is served.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table className="w-full">
              <TableHeader>
                <TableRow>
                  <TableHead>Document</TableHead>
                  <TableHead className="text-right">Change</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {changes.map((change) => (
                  <TableRow key={change.path}>
                    <TableCell className="font-mono text-sm whitespace-normal break-all">{change.path}</TableCell>
                    <TableCell className="text-right">
                      <StatusBadge label={KIND_LABEL[change.kind]} tone="info" />
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
      </CardContent>
      <CardFooter className="flex flex-col items-start justify-between gap-3 border-t md:flex-row md:items-center">
        <p className="text-sm text-muted-foreground" data-testid="configuration-publish-note">
          {waiting
            ? `Release ${waiting.number} is waiting for the applier; the draft can change again once it is decided.`
            : 'Publishing hands the draft to the applier, which checks it against the database before it is served.'}
        </p>
        <Button onClick={publish} disabled={!changes || changes.length === 0 || Boolean(waiting) || publishing}>
          Publish
        </Button>
      </CardFooter>
    </SectionCard>
  );
}

/**
 * Who published a release, as a person reads it: the engine journals
 * "<person id> as <role>", and the id is not something to read — the role is.
 */
function publisher(createdBy: string): string {
  const role = createdBy.split(' as ').pop();
  return role && role !== createdBy ? role : createdBy;
}

const STATE_BADGE: Record<Release['state'], { label: string; tone: 'positive' | 'waiting' | 'negative' | 'neutral' }> = {
  queued: { label: 'Waiting for the applier', tone: 'waiting' },
  applied: { label: 'Applied', tone: 'neutral' },
  refused: { label: 'Refused', tone: 'negative' },
};

function ReleasesCard({ changed, onPublished }: { changed: number; onPublished: () => void }): ReactElement {
  const releases = useToolCall<{ releases: Release[] }>('config_releases', {});
  const diff = useToolCall<{ changes: Change[] }>('config_diff', {});
  const client = useMcpClient();
  const [again, setAgain] = useState<Release | null>(null);
  useReloadOn(changed, releases.reload);
  useReloadOn(changed, diff.reload);
  // Once the applier decides, the draft and the editors read it too.
  useWhileWaiting(
    releases.status === 'ready' && releases.data.releases.some((release) => release.state === 'queued'),
    releases.refresh,
    onPublished,
  );
  if (releases.status === 'failed') {
    return (
      <ErrorState
        title="The releases could not be read"
        description={releases.message}
        action={<RetryButton onRetry={releases.reload} />}
      />
    );
  }
  const rows = releases.status === 'ready' ? releases.data.releases : null;
  const waiting = rows?.some((release) => release.state === 'queued') ?? false;
  const unpublished = diff.status === 'ready' ? diff.data.changes.length : 0;

  const republish = async (release: Release) => {
    const queued = await client.callTool<{ release: number }>('config_republish', {
      release: release.number,
      discard_draft: unpublished > 0,
    });
    notify.success(`Release ${release.number} published again`, `As release ${queued.release}, waiting for the applier.`);
    setAgain(null);
    onPublished();
  };

  return (
    <SectionCard
      title="Releases"
      description="Each publication, newest first: the one served, the one waiting for the applier, and what the applier refused and why."
      testId="configuration-releases"
    >
      <CardContent className="py-4">
        {rows === null ? (
          <Skeleton className="h-5 w-56" aria-busy="true" />
        ) : (
          <div className="overflow-x-auto">
            <Table className="w-full">
              <TableHeader>
                <TableRow>
                  <TableHead>Release</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead className="hidden text-right sm:table-cell">
                    <span className="sr-only">Publish again</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((release) => {
                  const badge = release.current ? { label: 'Served', tone: 'positive' as const } : STATE_BADGE[release.state];
                  return (
                    <TableRow key={release.number} data-testid={`release-${release.number}`}>
                      <TableCell className="font-medium">
                        {release.number}
                        <div className="text-xs text-muted-foreground">{release.created_at.replace('T', ' ').replace('Z', ' UTC')}</div>
                        <div className="text-xs text-muted-foreground">by {publisher(release.created_by)}</div>
                      </TableCell>
                      <TableCell className="whitespace-normal">
                        <StatusBadge label={badge.label} tone={badge.tone} />
                        {release.state === 'refused' && release.outcome ? (
                          <p className="mt-1 max-w-prose text-sm break-words text-destructive">{release.outcome}</p>
                        ) : null}
                        {/* At phone width the action sits under the state, not in a column off the screen. */}
                        {release.state === 'applied' && !release.current ? (
                          <Button variant="outline" size="sm" className="mt-2 sm:hidden" disabled={waiting} onClick={() => setAgain(release)}>
                            Publish again
                          </Button>
                        ) : null}
                      </TableCell>
                      <TableCell className="hidden text-right sm:table-cell">
                        {release.state === 'applied' && !release.current ? (
                          <Button variant="outline" size="sm" disabled={waiting} onClick={() => setAgain(release)}>
                            Publish again
                          </Button>
                        ) : null}
                      </TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          </div>
        )}
      </CardContent>
      <ConfirmDialog
        open={again !== null}
        onOpenChange={(open) => !open && setAgain(null)}
        title={again ? `Publish release ${again.number} again?` : ''}
        description={
          unpublished > 0
            ? `The applier serves release ${again?.number ?? ''} again once it has checked it. The draft has ${unpublished} unpublished change${unpublished === 1 ? '' : 's'}, which will be discarded.`
            : `The applier serves release ${again?.number ?? ''} again once it has checked it. The release served now stays in the list, to publish again later.`
        }
        actionLabel={`Publish release ${again?.number ?? ''} again`}
        destructive={unpublished > 0}
        onConfirm={() => (again ? republish(again) : undefined)}
        testId="configuration-republish"
      />
    </SectionCard>
  );
}
