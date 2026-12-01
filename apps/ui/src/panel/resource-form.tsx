import { useMemo, useState, type FormEvent, type ReactElement } from 'react';
import { Button } from '@/components/ui/button';
import { Checkbox } from '@/components/ui/checkbox';
import { DialogFooter } from '@/components/ui/dialog';
import {
  Field,
  FieldContent,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Textarea } from '@/components/ui/textarea';
import { Spinner } from '@/components/ui/spinner';
import { FormError } from '@/components/auth-card';
import { RelationPicker } from './relation';
import { FieldValue } from './field-value';
import { failureMessage } from './notify';
import { isEmpty, type FieldMeta } from './resource-meta';

/**
 * The form a record is created or edited through, as the body and footer of
 * the "Donat" dialog block (dialog-1): a `FieldGroup` of labelled fields with
 * their description and error, then Cancel and the action on the muted
 * footer. `RecordFormDialog` owns the dialog around it.
 *
 * What it sends is decided here and nowhere else:
 * - **create** sends only what somebody typed, so a column with a database
 *   default gets it;
 * - **edit** sends every field this role may update, an untouched one as it
 *   was and an emptied one as `null` (never `""`), and nothing it may not —
 *   a create-only field (an email that names the account) is shown, read-only,
 *   instead of offered and then silently dropped.
 */
/**
 * What an edit sends for one field: a field somebody changed, or one the
 * record came with, cleared to null (false for a yes/no). A write-only value
 * left empty is not sent at all: it was never read, so empty means "keep
 * what was written", never "erase it".
 */
export function editedValue(
  field: Pick<FieldMeta, 'kind' | 'writeOnly'>,
  value: unknown,
  touched: boolean,
  inRecord: boolean,
): { send: boolean; value?: unknown } {
  if (field.writeOnly && isEmpty(value)) return { send: false };
  if (!touched && !inRecord) return { send: false };
  return { send: true, value: isEmpty(value) ? (field.kind === 'boolean' ? false : null) : value };
}

export function ResourceForm({
  mode,
  fields,
  record,
  submitLabel,
  onSubmit,
  onCancel,
  locked = [],
}: {
  mode: 'create' | 'edit';
  fields: FieldMeta[];
  record?: Record<string, unknown>;
  submitLabel: string;
  /**
   * Fields already decided by where the form was opened from (the person an
   * invitation is for, opened from that person's page): shown, sent, not
   * offered for change.
   */
  locked?: string[];
  onSubmit: (values: Record<string, unknown>) => Promise<void>;
  onCancel: () => void;
}): ReactElement {
  const [values, setValues] = useState<Record<string, unknown>>(() => ({ ...(record ?? {}) }));
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [formError, setFormError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);
  // Fields somebody changed in this form. An edit sends these and the ones
  // the record came with — never a field it was not read with, which a
  // `null` would otherwise wipe (a write-only secret, say).
  const [touched, setTouched] = useState<ReadonlySet<string>>(() => new Set());

  // A create form has no record yet, so a field whose visibility depends on
  // one (e.g. "Blocked", which only an existing account can be) sees none.
  const visibilityValues = mode === 'create' ? undefined : values;
  const shown = useMemo(
    () =>
      fields.filter((field) => {
        if (!field.isVisible(visibilityValues)) return false;
        if (mode === 'create') return !field.system && field.write !== 'update' && field.write !== 'never';
        // What the engine generated (an id, a timestamp) is on the record's
        // page; a form is for what a person can change, and what names it.
        return !field.system;
      }),
    [fields, mode, visibilityValues],
  );
  const writable = (field: FieldMeta): boolean =>
    !locked.includes(field.name) &&
    !field.system &&
    field.write !== 'never' &&
    field.write !== (mode === 'create' ? 'update' : 'create');

  function change(name: string, value: unknown): void {
    setValues((prev) => ({ ...prev, [name]: value }));
    setTouched((prev) => (prev.has(name) ? prev : new Set(prev).add(name)));
    // An error is about the value that was refused. Once it changes, the
    // sentence no longer describes anything on the screen.
    setErrors((prev) => {
      if (!(name in prev)) return prev;
      const next = { ...prev };
      delete next[name];
      return next;
    });
    setFormError(null);
  }

  function validate(): Record<string, string> {
    const found: Record<string, string> = {};
    for (const field of shown) {
      if (!writable(field)) continue;
      const value = values[field.name];
      if (isEmpty(value)) {
        // A write-only value is asked for when the record is made; an edit
        // that leaves it empty keeps what was written.
        if (field.required && !(field.writeOnly && mode !== 'create')) found[field.name] = `${field.label} is required.`;
        continue;
      }
      if (field.kind === 'email' && !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(String(value).trim())) {
        found[field.name] = 'That is not an email address.';
        continue;
      }
      const message = field.validate?.(value, values);
      if (message) found[field.name] = message;
    }
    return found;
  }

  function payload(): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    for (const name of locked) {
      if (!isEmpty(values[name])) out[name] = values[name];
    }
    for (const field of shown) {
      if (!writable(field)) continue;
      const value = values[field.name];
      if (mode === 'create') {
        if (!isEmpty(value)) out[field.name] = value;
      } else {
        const sent = editedValue(field, value, touched.has(field.name), record !== undefined && field.name in record);
        if (sent.send) out[field.name] = sent.value;
      }
    }
    return out;
  }

  async function submit(event: FormEvent): Promise<void> {
    event.preventDefault();
    const found = validate();
    setErrors(found);
    const firstInvalid = shown.find((field) => field.name in found);
    if (firstInvalid) {
      setFormError('Some fields need attention.');
      // Where the person has to look next, for a keyboard and a screen reader.
      document.getElementById(inputId(firstInvalid))?.focus();
      return;
    }
    setSubmitting(true);
    setFormError(null);
    try {
      await onSubmit(payload());
    } catch (error) {
      setFormError(failureMessage(error, 'The engine refused the change.'));
    } finally {
      setSubmitting(false);
    }
  }

  const body = (
    <FieldGroup className="gap-4">
      {shown.map((field) =>
        writable(field) ? (
          <FieldInput
            key={field.name}
            field={field}
            value={values[field.name]}
            error={errors[field.name]}
            disabled={submitting}
            onChange={(value) => change(field.name, value)}
          />
        ) : (
          <ReadOnlyField
            key={field.name}
            field={field}
            value={values[field.name]}
            locked={locked.includes(field.name)}
          />
        ),
      )}
    </FieldGroup>
  );
  // A refusal is said the one way the panel says one (FormError).
  const error = <FormError testId="form-error">{formError}</FormError>;
  const buttons = (
    <>
      <Button type="button" variant="outline" onClick={onCancel} disabled={submitting}>
        Cancel
      </Button>
      <Button type="submit" disabled={submitting}>
        {submitting ? <Spinner data-icon="inline-start" /> : null}
        {submitLabel}
      </Button>
    </>
  );

  return (
    <form noValidate onSubmit={(event) => void submit(event)} className="grid gap-4">
      {body}
      {error}
      <DialogFooter>{buttons}</DialogFooter>
    </form>
  );
}

function inputId(field: FieldMeta): string {
  return `field-${field.name}`;
}

/** A field this role cannot write in this form: its value, said plainly. */
function ReadOnlyField({
  field,
  value,
  locked = false,
}: {
  field: FieldMeta;
  value: unknown;
  locked?: boolean;
}): ReactElement {
  return (
    <Field>
      <FieldLabel>{field.label}</FieldLabel>
      <div className="text-sm text-muted-foreground">
        <FieldValue field={field} value={value} />
      </div>
      <FieldDescription>
        {locked
          ? 'Set by where you opened this from.'
          : field.system
            ? 'Set by the engine.'
            : 'Set when the record was created; it cannot be changed.'}
      </FieldDescription>
    </Field>
  );
}

/** `2026-11-29T09:30:00Z` ⇄ the value a `datetime-local` input shows. */
function toLocalInput(value: unknown): string {
  if (isEmpty(value)) return '';
  const date = new Date(String(value));
  if (Number.isNaN(date.getTime())) return '';
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function FieldInput({
  field,
  value,
  error,
  disabled,
  onChange,
}: {
  field: FieldMeta;
  value: unknown;
  error?: string;
  disabled: boolean;
  onChange: (value: unknown) => void;
}): ReactElement {
  const id = inputId(field);
  const descriptionId = field.description ? `${id}-description` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const describedBy = [descriptionId, errorId].filter(Boolean).join(' ') || undefined;
  const label = (
    <FieldLabel htmlFor={id}>
      {field.label}
      {field.required ? (
        <span className="text-muted-foreground" aria-hidden="true">
          *
        </span>
      ) : null}
    </FieldLabel>
  );
  const description = field.description ? (
    <FieldDescription id={descriptionId}>{field.description}</FieldDescription>
  ) : null;
  const errorText = error ? <FieldError id={errorId}>{error}</FieldError> : null;

  if (field.kind === 'boolean') {
    return (
      <Field orientation="horizontal" data-invalid={Boolean(error) || undefined}>
        <Checkbox
          id={id}
          checked={Boolean(value)}
          onCheckedChange={(checked) => onChange(checked === true)}
          disabled={disabled}
          aria-describedby={describedBy}
        />
        <FieldContent>
          {label}
          {description}
          {errorText}
        </FieldContent>
      </Field>
    );
  }

  let control: ReactElement;
  if (field.kind === 'relation' && field.to) {
    control = (
      <RelationPicker
        id={id}
        to={field.to}
        value={value}
        onChange={onChange}
        disabled={disabled}
        invalid={Boolean(error)}
        describedBy={describedBy}
      />
    );
  } else if (field.kind === 'text') {
    control = (
      <Textarea
        id={id}
        name={field.name}
        rows={8}
        className="font-mono text-xs"
        value={value === undefined || value === null ? '' : String(value)}
        onChange={(event) => onChange(event.target.value)}
        disabled={disabled}
        required={field.required}
        aria-invalid={Boolean(error) || undefined}
        aria-describedby={describedBy}
      />
    );
  } else if (field.kind === 'dateTime') {
    control = (
      <Input
        id={id}
        type="datetime-local"
        value={toLocalInput(value)}
        onChange={(event) =>
          onChange(event.target.value ? new Date(event.target.value).toISOString() : null)
        }
        disabled={disabled}
        aria-invalid={Boolean(error) || undefined}
        aria-describedby={describedBy}
      />
    );
  } else {
    control = (
      <Input
        id={id}
        name={field.name}
        type={
          field.kind === 'email'
            ? 'email'
            : field.kind === 'number'
              ? 'number'
              : field.kind === 'secret'
                ? 'password'
                : 'text'
        }
        inputMode={field.kind === 'number' ? 'decimal' : undefined}
        autoComplete={field.kind === 'email' || field.kind === 'secret' ? 'off' : undefined}
        spellCheck={field.kind === 'id' || field.kind === 'secret' ? false : undefined}
        value={value === undefined || value === null ? '' : String(value)}
        onChange={(event) =>
          onChange(
            field.kind === 'number'
              ? event.target.value === ''
                ? null
                : Number(event.target.value)
              : event.target.value,
          )
        }
        disabled={disabled}
        required={field.required}
        aria-invalid={Boolean(error) || undefined}
        aria-describedby={describedBy}
      />
    );
  }

  return (
    <Field data-invalid={Boolean(error) || undefined}>
      {label}
      {control}
      {description}
      {errorText}
    </Field>
  );
}
