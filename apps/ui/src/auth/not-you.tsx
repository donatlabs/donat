import { useState, type ReactElement } from 'react';
import { textLinkClass } from '@/panel/link';
import { useAuth } from './auth-context';
import { endThisSession } from './login-api';

/**
 * "Not you? Sign out" — sign-in-11's line under a form that acts as somebody.
 *
 * A screen that says "wants to act as ada@…" owes a way out to whoever is not
 * Ada. Signing out here ends this browser's session only, then goes to sign
 * in and comes back to `returnTo` — the same consent request, the same device
 * code — as whoever signs in next. Where the engine cannot be asked, it falls
 * back to signing out the ordinary way.
 *
 * A button (it does something) drawn as the panel's text link.
 */
export function NotYou({ returnTo, testId }: { returnTo: string; testId?: string }): ReactElement {
  const auth = useAuth();
  const [busy, setBusy] = useState(false);
  return (
    <p>
      Not you?{' '}
      <button
        type="button"
        className={textLinkClass}
        data-testid={testId}
        disabled={busy}
        onClick={async () => {
          setBusy(true);
          try {
            await endThisSession();
            auth.signIn(returnTo);
          } catch {
            auth.signOut();
          }
        }}
      >
        Sign out
      </button>
    </p>
  );
}
