import { useState, type ComponentProps, type ReactElement } from 'react';
import { EyeIcon, EyeOffIcon } from 'lucide-react';
import { Field, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { InputGroup, InputGroupAddon, InputGroupButton, InputGroupInput } from '@/components/ui/input-group';
import { cn } from '@/lib/utils';

/**
 * A password field with a way to see what was typed: sign-in-1 builds its
 * inputs from `InputGroup` so an addon fits, and the addon here is a reveal
 * toggle (`InputGroupButton size="icon-xs"`, Eye / EyeOff) that says which
 * state it is in with `aria-pressed`.
 *
 * Being able to read a password back is what lets the new-password forms ask
 * for it once (signup, invitation, the forced change); the account page still
 * asks twice, as settings-9 does, where a mistyped one has no link to fall
 * back on.
 *
 * Everything but `type` goes to the input itself — `id`, `value`,
 * `autoComplete`, `aria-invalid`, `data-testid` — so a label and a test find
 * it as they would a plain `Input`. `className` sizes the group (`h-10` in the
 * frame outside the shell).
 */
export function PasswordInput({
  className,
  ...props
}: Omit<ComponentProps<'input'>, 'type'>): ReactElement {
  const [shown, setShown] = useState(false);
  return (
    <InputGroup className={className}>
      <InputGroupInput type={shown ? 'text' : 'password'} className="h-full" {...props} />
      <InputGroupAddon align="inline-end">
        <InputGroupButton
          size="icon-xs"
          aria-label={shown ? 'Hide password' : 'Show password'}
          aria-pressed={shown}
          aria-controls={props.id}
          className="text-muted-foreground hover:text-foreground"
          onClick={() => setShown((now) => !now)}
        >
          {shown ? <EyeOffIcon /> : <EyeIcon />}
        </InputGroupButton>
      </InputGroupAddon>
    </InputGroup>
  );
}

/**
 * The account a password form is for, as a read-only field a password manager
 * reads (`autoComplete="username"`): without one, a browser offering to save
 * the new password cannot tell whose it is.
 *
 * Shown (`visible`) where saying whose account it is helps the person too — an
 * invitation, the forced change — and present but not drawn where the page
 * already says it (the account page).
 */
export function UsernameField({
  id,
  value,
  label = 'Email',
  visible = true,
  className,
}: {
  id: string;
  value: string;
  label?: string;
  visible?: boolean;
  className?: string;
}): ReactElement {
  if (!visible) {
    return <input type="email" autoComplete="username" value={value} readOnly hidden data-testid={id} />;
  }
  return (
    <Field>
      <FieldLabel htmlFor={id}>{label}</FieldLabel>
      <Input
        id={id}
        type="email"
        autoComplete="username"
        readOnly
        value={value}
        className={cn('bg-muted/50 text-muted-foreground', className)}
        data-testid={id}
      />
    </Field>
  );
}
