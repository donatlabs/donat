import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { Trash2Icon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { CardContent, CardFooter } from '@/components/ui/card';
import { Field, FieldError, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupInput } from '@/components/ui/input-group';
import { Skeleton } from '@/components/ui/skeleton';
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from '@/components/ui/table';
import { mcpErrorMessage } from '../data/mcp-client';
import { useMcpClient, useToolCall } from './agent';
import { ConfirmDialog } from './confirm';
import { notify } from './notify';
import { SectionCard } from './page';
import { StatusBadge } from './presentation';
import { ErrorState, RetryButton } from './states';

/**
 * The configuration's data: the databases a deployment reads and their
 * tables, and the secrets its declarations read. Built from the settings
 * block settings-7 — cards with a ruled head, a table of names with a badge
 * each, a field row to add one and the action at its end — as the Editors
 * card above them is.
 *
 * Through the engine's configuration tools only, as the editor's own agent
 * would call them: `config_tables`, `config_add_source` and
 * `config_drop_table` for databases (written to the draft, served once
 * published; a drop asks first in dialog-1, with the rows it destroys), `config_secrets`,
 * `config_set_secret` and `config_delete_secret` for secrets (kept at once,
 * sealed, never shown again — not even here).
 */

interface SourceTables {
  source: string;
  tables: { table: string; owned: boolean; columns: string[] }[];
}

interface Kept {
  variable: string;
  updated_by: string;
  updated_at: string;
}

/** A source name: lower-case letters, digits and `_`, from a letter. */
const SOURCE_NAME = /^[a-z][a-z0-9_]*$/;
/** A variable name: upper-case letters, digits and `_`, from a letter. */
const VARIABLE = /^[A-Z][A-Z0-9_]*$/;

/** Who did it, by role: the engine journals "<person id> as <role>". */
function byRole(actor: string): string {
  const role = actor.split(' as ').pop();
  return role && role !== actor ? role : actor;
}

export function DatabasesCard({ changed, onChanged }: { changed: number; onChanged: () => void }): ReactElement {
  const tables = useToolCall<{ sources: SourceTables[] }>('config_tables', {});
  const { reload } = tables;
  // The draft changed: what it declares is read again.
  useEffect(() => {
    if (changed > 0) reload();
  }, [changed, reload]);
  const client = useMcpClient();
  const [name, setName] = useState('');
  const [variable, setVariable] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [dropping, setDropping] = useState<{ source: string; table: string } | null>(null);
  const [rows, setRows] = useState('');

  if (tables.status === 'failed') {
    return (
      <ErrorState
        title="The databases could not be read"
        description={tables.message}
        action={<RetryButton onRetry={tables.reload} />}
      />
    );
  }
  const sources = tables.status === 'ready' ? tables.data.sources : null;

  const connect = async (event: FormEvent) => {
    event.preventDefault();
    if (!SOURCE_NAME.test(name)) {
      setProblem('A database name is lower-case letters, digits and _, starting with a letter.');
      return;
    }
    if (!VARIABLE.test(variable)) {
      setProblem('The variable is upper-case letters, digits and _, starting with a letter — keep the address as a secret below first.');
      return;
    }
    setProblem(null);
    setSaving(true);
    try {
      await client.callTool('config_add_source', { name, url_variable: variable });
      notify.success(`${name} added to the draft`, 'Its tables are read once the draft is published.');
      setName('');
      setVariable('');
      onChanged();
    } catch (error) {
      setProblem(mcpErrorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const drop = async () => {
    if (!dropping) return;
    const confirm = Number(rows);
    if (!Number.isInteger(confirm) || confirm < 0) {
      throw new Error('Say how many rows the table holds — a whole number, 0 or more.');
    }
    await client.callTool('config_drop_table', { source: dropping.source, table: dropping.table, confirm });
    notify.success(
      `${dropping.table} is dropped in the draft`,
      'Publish it: the table goes once its row count is still what you said.',
    );
    setDropping(null);
    onChanged();
  };

  return (
    <SectionCard
      title="Databases"
      description="The databases this deployment reads and the tables it declares in each. A table the configuration created has its columns here; a tracked one keeps the shape its database gives it."
      testId="configuration-databases"
    >
      <CardContent className="flex flex-col gap-4 py-4">
        {sources === null ? (
          <Skeleton className="h-5 w-56" aria-busy="true" />
        ) : (
          <div className="overflow-x-auto">
            <Table className="w-full">
              <TableHeader>
                <TableRow>
                  <TableHead>Table</TableHead>
                  <TableHead>Kind</TableHead>
                  <TableHead className="hidden sm:table-cell">Columns</TableHead>
                  <TableHead className="text-right">
                    <span className="sr-only">Drop</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {sources.flatMap((source) => [
                  <TableRow key={`source-${source.source}`} data-testid={`source-${source.source}`}>
                    <TableCell colSpan={4} className="bg-muted/40 text-sm font-medium whitespace-normal">
                      {source.source}
                      <span className="ml-2 text-muted-foreground">
                        {source.tables.length === 1 ? '1 table' : `${source.tables.length} tables`}
                      </span>
                    </TableCell>
                  </TableRow>,
                  ...source.tables.map((table) => (
                    <TableRow key={`${source.source}.${table.table}`} data-testid={`table-${source.source}-${table.table}`}>
                      <TableCell className="font-mono text-sm whitespace-normal break-all">{table.table}</TableCell>
                      <TableCell>
                        <StatusBadge label={table.owned ? 'Created here' : 'Tracked'} tone={table.owned ? 'positive' : 'neutral'} />
                      </TableCell>
                      <TableCell className="hidden text-sm whitespace-normal text-muted-foreground sm:table-cell">
                        {table.owned ? table.columns.join(', ') : 'As the database has them'}
                      </TableCell>
                      <TableCell className="text-right">
                        {/* Only what the configuration created is dropped from here. */}
                        {table.owned ? (
                          <Button
                            variant="ghost"
                            size="icon"
                            aria-label={`Drop ${table.table}`}
                            onClick={() => {
                              setRows('');
                              setDropping({ source: source.source, table: table.table });
                            }}
                          >
                            <Trash2Icon />
                          </Button>
                        ) : null}
                      </TableCell>
                    </TableRow>
                  )),
                ])}
              </TableBody>
            </Table>
          </div>
        )}
        <form onSubmit={connect} className="flex max-w-2xl flex-col gap-2" data-testid="configuration-connect">
          <Field data-invalid={problem ? true : undefined}>
            <FieldLabel htmlFor="configuration-source-name">Connect a database</FieldLabel>
            <div className="flex flex-col gap-2 sm:flex-row">
              <InputGroup className="sm:w-40">
                <InputGroupInput
                  id="configuration-source-name"
                  aria-label="Database name"
                  placeholder="crm"
                  value={name}
                  autoComplete="off"
                  onChange={(event) => setName(event.target.value)}
                />
              </InputGroup>
              <InputGroup className="flex-1">
                <InputGroupInput
                  aria-label="Variable holding its address"
                  placeholder="APP_CRM_DATABASE_URL"
                  value={variable}
                  autoComplete="off"
                  onChange={(event) => setVariable(event.target.value)}
                />
              </InputGroup>
              <Button type="submit" variant="outline" disabled={!name || !variable || saving}>
                Connect
              </Button>
            </div>
            {problem ? <FieldError>{problem}</FieldError> : null}
          </Field>
        </form>
      </CardContent>
      <CardFooter className="border-t">
        <p className="text-sm text-muted-foreground">
          A database is only read until a table there is granted more. Nothing is installed in it.
        </p>
      </CardFooter>
      <ConfirmDialog
        open={dropping !== null}
        onOpenChange={(open) => !open && setDropping(null)}
        title={dropping ? `Drop ${dropping.table}?` : ''}
        description="Its rows are destroyed when the draft is published and cannot be brought back. Say how many it holds: if the database says another number, publishing is refused and tells you the real one."
        actionLabel={dropping ? `Drop ${dropping.table}` : 'Drop'}
        confirmText={dropping?.table}
        onConfirm={drop}
        testId="configuration-drop-table"
      >
        <Field>
          <FieldLabel htmlFor="configuration-drop-rows">Rows it holds</FieldLabel>
          <Input
            id="configuration-drop-rows"
            inputMode="numeric"
            value={rows}
            autoComplete="off"
            onChange={(event) => setRows(event.target.value)}
          />
        </Field>
      </ConfirmDialog>
    </SectionCard>
  );
}

export function SecretsCard(): ReactElement {
  const secrets = useToolCall<{ secrets: Kept[] }>('config_secrets', {});
  const client = useMcpClient();
  const [variable, setVariable] = useState('');
  const [value, setValue] = useState('');
  const [problem, setProblem] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [deleting, setDeleting] = useState<string | null>(null);

  if (secrets.status === 'failed') {
    return (
      <ErrorState
        title="The secrets could not be read"
        description={secrets.message}
        action={<RetryButton onRetry={secrets.reload} />}
      />
    );
  }
  const rows = secrets.status === 'ready' ? secrets.data.secrets : null;

  const keep = async (event: FormEvent) => {
    event.preventDefault();
    if (!VARIABLE.test(variable)) {
      setProblem('A variable is upper-case letters, digits and _, starting with a letter.');
      return;
    }
    setProblem(null);
    setSaving(true);
    try {
      await client.callTool('config_set_secret', { variable, value });
      notify.success(`${variable} kept`, 'Every serving process reads it within half a minute.');
      setVariable('');
      setValue('');
      secrets.reload();
    } catch (error) {
      setProblem(mcpErrorMessage(error));
    } finally {
      setSaving(false);
    }
  };

  const remove = async (name: string) => {
    await client.callTool('config_delete_secret', { variable: name });
    notify.success(`${name} no longer kept`, 'A declaration that reads it gets no value from it.');
    setDeleting(null);
    secrets.reload();
  };

  return (
    <SectionCard
      title="Secrets"
      description="API keys, tokens and addresses the declarations read by a variable's name. A value is sealed when it is kept and never shown again — not here, not to an assistant."
      testId="configuration-secrets"
    >
      <CardContent className="flex flex-col gap-4 py-4">
        {rows === null ? (
          <Skeleton className="h-5 w-56" aria-busy="true" />
        ) : rows.length === 0 ? (
          <p className="text-sm text-muted-foreground">No secret is kept yet.</p>
        ) : (
          <div className="overflow-x-auto">
            <Table className="w-full">
              <TableHeader>
                <TableRow>
                  <TableHead>Variable</TableHead>
                  <TableHead className="hidden sm:table-cell">Written</TableHead>
                  <TableHead className="text-right">
                    <span className="sr-only">Delete</span>
                  </TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {rows.map((row) => (
                  <TableRow key={row.variable} data-testid={`secret-${row.variable}`}>
                    <TableCell className="font-mono text-sm whitespace-normal break-all">
                      {row.variable}
                      {/* At phone width when it was written sits under the name. */}
                      <div className="font-sans text-xs text-muted-foreground sm:hidden">by {byRole(row.updated_by)}</div>
                    </TableCell>
                    <TableCell className="hidden text-sm text-muted-foreground sm:table-cell">
                      {row.updated_at.replace('T', ' ').replace('Z', ' UTC')}
                      <div className="text-xs">by {byRole(row.updated_by)}</div>
                    </TableCell>
                    <TableCell className="text-right">
                      <Button variant="ghost" size="icon" aria-label={`Delete ${row.variable}`} onClick={() => setDeleting(row.variable)}>
                        <Trash2Icon />
                      </Button>
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </div>
        )}
        <form onSubmit={keep} className="flex max-w-2xl flex-col gap-2" data-testid="configuration-keep-secret">
          <Field data-invalid={problem ? true : undefined}>
            <FieldLabel htmlFor="configuration-secret-variable">Keep a secret</FieldLabel>
            <div className="flex flex-col gap-2 sm:flex-row">
              <InputGroup className="sm:w-64">
                <InputGroupInput
                  id="configuration-secret-variable"
                  aria-label="Variable"
                  placeholder="APP_STRIPE_KEY"
                  value={variable}
                  autoComplete="off"
                  onChange={(event) => setVariable(event.target.value)}
                />
              </InputGroup>
              <InputGroup className="flex-1">
                <InputGroupInput
                  aria-label="Value"
                  type="password"
                  placeholder="Value"
                  value={value}
                  autoComplete="new-password"
                  onChange={(event) => setValue(event.target.value)}
                />
              </InputGroup>
              <Button type="submit" variant="outline" disabled={!variable || !value || saving}>
                Keep
              </Button>
            </div>
            {problem ? <FieldError>{problem}</FieldError> : null}
          </Field>
        </form>
      </CardContent>
      <ConfirmDialog
        open={deleting !== null}
        onOpenChange={(open) => !open && setDeleting(null)}
        title={deleting ? `Stop keeping ${deleting}?` : ''}
        description="A declaration that reads this variable gets no value from it any more, on every serving process within half a minute. The value cannot be shown or brought back; keep it again to restore it."
        actionLabel={deleting ? `Delete ${deleting}` : 'Delete'}
        onConfirm={() => (deleting ? remove(deleting) : undefined)}
        testId="configuration-delete-secret"
      />
    </SectionCard>
  );
}
