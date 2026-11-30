import { useEffect, useState, type ReactElement } from 'react';
import { LogInIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { AuthCard, AuthOutcome, FormError } from '../components/auth-card';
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

/**
 * What every screen outside the shell shows while, or instead of, its form —
 * under the title that screen will have (`title`), so the heading does not
 * change from a placeholder to the real one once the answer arrives.
 */
export function OfferFallback({
  offer,
  retry,
  title,
}: {
  offer: Exclude<Offer, { kind: 'ready' }>;
  retry: () => void;
  title: string;
}): ReactElement {
  if (offer.kind === 'loading') {
    return <AuthCard title={title} loading />;
  }
  if (offer.kind === 'off') {
    // Nowhere to send anybody: signing in happens wherever the tokens come from.
    return (
      <AuthOutcome
        icon={LogInIcon}
        title="No login here"
        testId="login-off"
        description="The login is not configured on this deployment. Its engine accepts tokens that something else issues, so signing in happens wherever those come from, not on this page."
      />
    );
  }
  return (
    <AuthCard title={title}>
      <FormError testId="login-unavailable">{offer.message}</FormError>
      <Button type="button" variant="outline" size="lg" className="w-full" onClick={retry}>
        Try again
      </Button>
    </AuthCard>
  );
}
