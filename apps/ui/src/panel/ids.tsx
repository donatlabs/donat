import { useEffect, useRef, useState, type MouseEvent, type ReactElement } from 'react';
import { CheckIcon, CopyIcon, EyeIcon, EyeOffIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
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
 * to copy by hand instead.
 */
export function CopyButton({
  value,
  label = 'Copy',
  className,
  testId,
}: {
  value: string;
  /** What is copied, for assistive technology: "Copy request id". */
  label?: string;
  className?: string;
  testId?: string;
}): ReactElement {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon-xs"
      aria-label={copied ? 'Copied' : label}
      className={cn('shrink-0 text-muted-foreground hover:text-foreground', className)}
      data-testid={testId}
      onClick={async (event) => {
        own(event);
        try {
          await navigator.clipboard.writeText(value);
          setCopied(true);
          clearTimeout(timer.current);
          timer.current = setTimeout(() => setCopied(false), COPIED_FOR_MS);
        } catch {
          notify.info('Copy this', value);
        }
      }}
    >
      {copied ? <CheckIcon /> : <CopyIcon />}
      <span className="sr-only" aria-live="polite">
        {copied ? 'Copied' : ''}
      </span>
    </Button>
  );
}

const CHIP = 'min-w-0 truncate rounded-md bg-muted px-1.5 py-0.5 font-mono text-xs text-foreground';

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

/** What a hidden secret shows: as many dots as a short secret has, never its length. */
export const MASK = '••••••••••••';

/**
 * A secret: masked until revealed (the eye toggle says which it is with
 * `aria-pressed`), and copyable either way — settings-11's signing secret.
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
      <CopyButton value={value} label={`Copy ${label}`} />
    </span>
  );
}
