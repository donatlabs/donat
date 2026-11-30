import type { ReactElement } from 'react';
import { REGEXP_ONLY_DIGITS_AND_CHARS } from 'input-otp';
import { InputOTP, InputOTPGroup, InputOTPSeparator, InputOTPSlot } from '@/components/ui/input-otp';

/** A device code is eight letters and digits, shown as `XXXX-XXXX`. */
export const DEVICE_CODE_LENGTH = 8;
const HALF = DEVICE_CODE_LENGTH / 2;

/**
 * What a device code becomes once typed or pasted: its letters and digits,
 * upper case, without the dash or spaces a device shows it with.
 */
export function deviceCodeCharacters(typed: string): string {
  return typed
    .toUpperCase()
    .replace(/[^A-Z0-9]/g, '')
    .slice(0, DEVICE_CODE_LENGTH);
}

/**
 * The code a device shows, entered the way sign-in-11 enters a code: an
 * `InputOTP` in two groups of four with a separator — the `XXXX-XXXX` shape the
 * device prints. Letters and digits only, upper-cased as they are typed; a
 * pasted `abcd-2345` or `ABCD 2345` loses its dash and spaces.
 *
 * `value` is the bare characters (`ABCD2345`); `normaliseUserCode` puts the
 * dash back before it is sent.
 */
export function DeviceCodeInput({
  id,
  value,
  onChange,
  invalid,
  describedBy,
  testId,
  autoFocus,
}: {
  id: string;
  value: string;
  onChange: (value: string) => void;
  invalid?: boolean;
  describedBy?: string;
  testId?: string;
  autoFocus?: boolean;
}): ReactElement {
  const slot = (index: number) => (
    <InputOTPSlot
      key={index}
      index={index}
      aria-invalid={invalid || undefined}
      className="h-12 flex-1 font-mono text-lg font-medium"
    />
  );
  return (
    <InputOTP
      id={id}
      maxLength={DEVICE_CODE_LENGTH}
      pattern={REGEXP_ONLY_DIGITS_AND_CHARS}
      value={value}
      onChange={(next) => onChange(deviceCodeCharacters(next))}
      pasteTransformer={deviceCodeCharacters}
      autoComplete="off"
      autoCapitalize="characters"
      autoFocus={autoFocus}
      aria-invalid={invalid || undefined}
      aria-describedby={describedBy}
      containerClassName="gap-2 sm:gap-3"
      data-testid={testId}
    >
      <InputOTPGroup className="flex-1">{Array.from({ length: HALF }, (_, i) => slot(i))}</InputOTPGroup>
      <InputOTPSeparator />
      <InputOTPGroup className="flex-1">{Array.from({ length: HALF }, (_, i) => slot(HALF + i))}</InputOTPGroup>
    </InputOTP>
  );
}
