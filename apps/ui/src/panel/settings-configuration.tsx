import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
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

export function ConfigurationSettingsScreen(): ReactElement {
  // A save changes the draft: the draft card reads it again.
  const [saved, setSaved] = useState(0);
  return (
    <Page testId="settings-configuration">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      <EditorsCard onSaved={() => setSaved((n) => n + 1)} />
      <DraftCard saved={saved} />
    </Page>
  );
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

function DraftCard({ saved }: { saved: number }): ReactElement {
  const diff = useToolCall<{ changes: Change[] }>('config_diff', {});
  const { reload } = diff;
  useEffect(() => {
    if (saved > 0) reload();
  }, [saved, reload]);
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
    </SectionCard>
  );
}
