import { useEffect, useState, type ReactElement } from 'react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Spinner } from '@/components/ui/spinner';
import { AuthCard, FormError } from '../components/auth-card';
import { explainFailure, loadLoginOptions, type LoginOptions } from './login-api';

/**
 * What the engine's login offers, as a screen waits for it.
 *
 * Signing in and registering both begin by asking the engine what this
 * deployment allows, and both have the same three things to say before there
 * is an answer worth a form: still asking, no login here at all, and could not
 * ask. They are said once, here.
 */

export type Offer =
  | { kind: 'loading' }
  /** The engine serves no login: its callers bring their own tokens. */
  | { kind: 'off' }
  | { kind: 'failed'; message: string }
  | { kind: 'ready'; options: LoginOptions };

/** Fetches what the engine offers, once per mount and again on request. */
export function useLoginOptions(): { offer: Offer; retry: () => void } {
  const [offer, setOffer] = useState<Offer>({ kind: 'loading' });
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setOffer({ kind: 'loading' });
    loadLoginOptions()
      .then((options) => {
        if (!cancelled) setOffer(options ? { kind: 'ready', options } : { kind: 'off' });
      })
      .catch((cause: unknown) => {
        if (!cancelled) setOffer({ kind: 'failed', message: explainFailure(cause) });
      });
    return () => {
      cancelled = true;
    };
  }, [attempt]);

  return { offer, retry: () => setAttempt((n) => n + 1) };
}

/** What every screen outside the shell shows while, or instead of, its form. */
export function OfferFallback({
  offer,
  retry,
}: {
  offer: Exclude<Offer, { kind: 'ready' }>;
  retry: () => void;
}): ReactElement {
  if (offer.kind === 'loading') {
    return (
      <AuthCard title="donat">
        <p
          className="flex items-center justify-center gap-2 text-sm text-muted-foreground"
          role="status"
          aria-live="polite"
        >
          <Spinner />
          Loading…
        </p>
      </AuthCard>
    );
  }
  if (offer.kind === 'off') {
    return (
      <AuthCard title="No login here" testId="login-off">
        <Alert role="status">
          <AlertDescription>
            The login is not configured on this deployment. Its engine accepts tokens that
            something else issues, so signing in happens wherever those come from, not on this
            page.
          </AlertDescription>
        </Alert>
      </AuthCard>
    );
  }
  return (
    <AuthCard title="donat">
      <FormError testId="login-unavailable">{offer.message}</FormError>
      <Button type="button" variant="outline" className="w-full" onClick={retry}>
        Try again
      </Button>
    </AuthCard>
  );
}
