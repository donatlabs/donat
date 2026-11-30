import { Fragment, useEffect, useRef, useState, type MouseEvent, type ReactElement, type ReactNode } from 'react';
import { CheckIcon, CopyIcon, EyeIcon, EyeOffIcon, type LucideIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { InputGroup, InputGroupAddon, InputGroupInput } from '@/components/ui/input-group';
import { Tooltip, TooltipContent, TooltipTrigger } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { notify } from './notify';

/**
 * Identifiers, secrets and anything else a person copies rather than reads —
 * drawn the way settings-11 draws its endpoint URL and signing secret: a
 * monospace chip cut by CSS (never by `.slice()` in code), the whole value a
 * hover away, a copy button that turns into a check, and for a secret a
 * reveal toggle.
 *
 * Every button here stops its click from reaching the row it sits in: copying
 * an id never opens the record.
 */

/** How long the check stays after a copy. */
export const COPIED_FOR_MS = 1500;

/** Keep a click inside a clickable row or a link to itself. */
function own(event: MouseEvent): void {
  event.stopPropagation();
  event.preventDefault();
}

/**
 * Copy `value`; the icon turns into a check for a moment and the change is
 * announced. A page with no clipboard (plain HTTP) shows the value in a toast
 * to copy by hand instead — unless it is `secret`, which is never printed
 * anywhere it was not asked to be shown: the toast then says how to copy it.
 */
export function CopyButton({
  value,
  label = 'Copy',
  text,
  icon: Icon = CopyIcon,
  variant = 'outline',
  size = 'default',
  secret,
  className,
  testId,
}: {
  value: string;
  /** What is copied, for assistive technology: "Copy request id". */
  label?: string;
  /**
   * Words on the button — "Copy link" in a header's actions — instead of the
   * bare icon beside a value; they read "Copied" for a moment after a copy.
   * With words the button takes `variant` and `size`; without, it is the
   * small ghost icon every value carries.
   */
  text?: string;
  /** The icon before a copy, with words: a link's, say. */
  icon?: LucideIcon;
  variant?: 'outline' | 'ghost' | 'secondary';
  size?: 'default' | 'sm';
  /** A secret's name ("invitation"): the fallback never shows the value. */
  secret?: string;
  className?: string;
  testId?: string;
}): ReactElement {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const worded = text !== undefined;
  return (
    <Button
      type="button"
      variant={worded ? variant : 'ghost'}
      size={worded ? size : 'icon-xs'}
      // With words, they are its name ("Copied" for a moment after a copy).
      aria-label={worded ? undefined : copied ? 'Copied' : label}
      title={worded ? label : undefined}
      className={cn(!worded && 'shrink-0 text-muted-foreground hover:text-foreground', className)}
      data-testid={testId}
      onClick={async (event) => {
        own(event);
        try {
          await navigator.clipboard.writeText(value);
          setCopied(true);
          clearTimeout(timer.current);
          timer.current = setTimeout(() => setCopied(false), COPIED_FOR_MS);
        } catch {
          if (secret) notify.info(`This browser would not copy it. Show the ${secret}, then select it and copy it.`);
          else notify.info('Copy this', value);
        }
      }}
    >
      {worded ? (
        <>
          {copied ? <CheckIcon data-icon="inline-start" /> : <Icon data-icon="inline-start" />}
          {copied ? 'Copied' : text}
        </>
      ) : copied ? (
        <CheckIcon />
      ) : (
        <Icon />
      )}
      <span className="sr-only" aria-live="polite">
        {copied ? 'Copied' : ''}
      </span>
    </Button>
  );
}

const CHIP = 'min-w-0 truncate rounded-md bg-muted px-1.5 py-0.5 font-mono text-xs text-foreground';

/**
 * An address or an account name read whole, never split inside a word: it
 * wraps only after an "@" and before a ".", and each piece between stays on
 * one line — "operator@" / "example.com", never "operator@example.co" / "m",
 * and "acct-staff" never "acct" / "-staff". `break-all` and `break-words`
 * cut wherever the line ends; this is for text a person reads, where an id
 * that may be cut is an `IdValue` instead.
 */
export function Unbroken({ value, className, testId }: { value: string; className?: string; testId?: string }): ReactElement {
  const pieces = value.split(/(?<=@)|(?=\.)/);
  return (
    <span className={cn('break-normal', className)} data-testid={testId}>
      {pieces.map((piece, index) => (
        <Fragment key={index}>
          {index > 0 ? <wbr /> : null}
          <span className="whitespace-nowrap">{piece}</span>
        </Fragment>
      ))}
    </span>
  );
}

/**
 * An identifier: monospace, cut by CSS at about `max` characters, the whole
 * value in a tooltip, and a copy button. A subject that is an email is still
 * readable; nothing is ever cut to its first eight characters in code.
 */
export function IdValue({
  value,
  label = 'id',
  max = 15,
  copy = true,
  className,
  testId,
}: {
  value: string;
  /** What this id is, for the copy button's name: "Copy request id". */
  label?: string;
  /** About how many characters show before the cut. */
  max?: number;
  copy?: boolean;
  className?: string;
  testId?: string;
}): ReactElement {
  return (
    <span className={cn('inline-flex max-w-full min-w-0 items-center gap-0.5 align-middle', className)}>
      <Tooltip>
        <TooltipTrigger
          render={<code className={CHIP} style={{ maxWidth: `${max + 2}ch` }} data-testid={testId} />}
        >
          {value}
        </TooltipTrigger>
        <TooltipContent className="max-w-sm font-mono break-all">{value}</TooltipContent>
      </Tooltip>
      {copy ? <CopyButton value={value} label={`Copy ${label}`} /> : null}
    </span>
  );
}

/**
 * A value to copy whole — a URL, a command — in one truncated monospace line
 * with its copy button: settings-11's endpoint URL.
 */
export function CopyableValue({
  value,
  label = 'value',
  className,
  testId,
}: {
  value: string;
  label?: string;
  className?: string;
  testId?: string;
}): ReactElement {
  return (
    <span className={cn('flex min-w-0 items-center gap-1', className)}>
      <code className={CHIP} title={value} data-testid={testId}>
        {value}
      </code>
      <CopyButton value={value} label={`Copy ${label}`} />
    </span>
  );
}

/**
 * A value made once and handed over now — a sign-in link, a new invitation's
 * link: dialog-1's copy-link row. A labelled read-only field holding the
 * whole value (selected on focus, so it can be copied by hand where the page
 * has no clipboard) and `CopyButton` at its end. Every dialog that shows such
 * a value once draws it through this, so they all look and copy alike.
 */
export function CopyField({
  id,
  label,
  value,
  copyLabel,
  icon: Icon,
  description,
  testId,
}: {
  /** The input's id, for its label. */
  id: string;
  /** The field's label: "Link". */
  label: string;
  value: string;
  /** The copy button's name: "Copy the link". */
  copyLabel: string;
  icon?: LucideIcon;
  /** Under the field: how long it works, who it is for. */
  description?: ReactNode;
  /** On the input, whose value is the whole thing. */
  testId?: string;
}): ReactElement {
  return (
    <Field>
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      <InputGroup>
        {Icon ? (
          <InputGroupAddon>
            <Icon aria-hidden="true" />
          </InputGroupAddon>
        ) : null}
        <InputGroupInput
          id={id}
          readOnly
          value={value}
          className="font-mono text-xs"
          data-testid={testId}
          onFocus={(event) => event.currentTarget.select()}
        />
        <InputGroupAddon align="inline-end">
          <CopyButton value={value} label={copyLabel} testId={testId ? `${testId}-copy` : undefined} />
        </InputGroupAddon>
      </InputGroup>
      {description ? <FieldDescription>{description}</FieldDescription> : null}
    </Field>
  );
}

/** What a hidden secret shows: as many dots as a short secret has, never its length. */
export const MASK = '••••••••••••';

/**
 * A secret: masked until revealed (the eye toggle says which it is with
 * `aria-pressed`), and copyable either way — settings-11's signing secret.
 *
 * Copying while masked puts it on the clipboard and nowhere else; asking for
 * Show first would draw it on screen every time it is copied. What it never
 * does is print it where nobody asked to see it: with no clipboard, the
 * fallback says to show it and copy it by hand, without the value.
 */
export function SecretValue({
  value,
  label = 'secret',
  className,
  testId,
}: {
  value: string;
  label?: string;
  className?: string;
  testId?: string;
}): ReactElement {
  const [revealed, setRevealed] = useState(false);
  return (
    <span className={cn('flex min-w-0 items-center gap-1', className)}>
      <code className={CHIP} data-testid={testId}>
        {revealed ? value : MASK}
      </code>
      <Button
        type="button"
        variant="ghost"
        size="icon-xs"
        aria-label={revealed ? `Hide ${label}` : `Show ${label}`}
        aria-pressed={revealed}
        className="shrink-0 text-muted-foreground hover:text-foreground"
        onClick={(event) => {
          own(event);
          setRevealed((shown) => !shown);
        }}
      >
        {revealed ? <EyeOffIcon /> : <EyeIcon />}
      </Button>
      <CopyButton value={value} label={`Copy ${label}`} secret={label} />
    </span>
  );
}
