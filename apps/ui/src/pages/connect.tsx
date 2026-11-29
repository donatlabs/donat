import { useEffect, useState, type ReactElement } from 'react';
import { useLocation } from 'react-router';
import { Button } from '@refinest/ui-shadcn';
import { AuthCard, FormError } from '../components/auth-card';
import { useAuth } from '../auth/auth-context';
import {
  ConnectRefusal,
  decideConnection,
  describeConnection,
  explainConnectFailure,
  type ConnectionRequest,
} from '../auth/connect-api';
import type { SessionState } from '../auth/session';

/**
 * Letting an application act as you: `/connect`.
 *
 * An agent's MCP client that is told to sign in sends the person here. The
 * engine has already checked that the application is registered and that its
 * answer would go to an address it registered; what is left is the one
 * decision nobody else can make — whether this person wants that application
 * to act as them.
 *
 * So the screen says three things before it offers a button: who is asking,
 * where the answer will be sent, and who the application would be acting as.
 * The name is whatever the application chose to call itself, which is why the
 * address is shown beside it and is the thing to judge by.
 *
 * Approving does not share a password or this browser's session. The
 * application receives a session of its own for the same account: it can do
 * what this person can do here, under their role, until they are signed out
 * of everything or blocked — and nothing their role is not granted.
 *
 * Outside the guarded shell, because it has to work as a page of its own: the
 * person arrives by a link from another program. It still needs them signed
 * in, and sends them to sign in first — and back — when they are not.
 */

type Stage =
  | { kind: 'loading' }
  /**
   * `search` is the request the engine described — the one on screen. It is
   * what the person's answer is sent about, whatever the address bar has
   * become since.
   */
  | { kind: 'ready'; request: ConnectionRequest; session: SessionState; search: string }
  /** The request cannot be approved by anybody; `message` says why. */
  | { kind: 'refused'; message: string };

export default function ConnectPage(): ReactElement {
  const auth = useAuth();
  const location = useLocation();
  const [stage, setStage] = useState<Stage>({ kind: 'loading' });
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    let cancelled = false;
    // A different request is a different question: nothing described for the
    // last one stays on screen to be answered.
    setStage({ kind: 'loading' });
    const search = location.search;
    (async () => {
      const session = await auth.session();
      if (cancelled) return;
      if (!session.authenticated) {
        // Sign in first, and come back to exactly this request.
        auth.signIn(`${location.pathname}${location.search}`);
        return;
      }
      try {
        const request = await describeConnection(search);
        if (!cancelled) setStage({ kind: 'ready', request, session, search });
      } catch (cause: unknown) {
        if (!cancelled) setStage({ kind: 'refused', message: explainConnectFailure(cause) });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [auth, location.pathname, location.search]);

  if (stage.kind === 'loading') {
    return (
      <AuthCard title="Connect an application">
        <p className="text-center text-muted-foreground text-sm">Loading…</p>
      </AuthCard>
    );
  }

  if (stage.kind === 'refused') {
    return (
      <AuthCard title="This application cannot be connected" testId="connect-refused">
        <p className="text-muted-foreground text-sm" data-testid="connect-refused-reason">
          {stage.message}
        </p>
      </AuthCard>
    );
  }

  const { request, session, search } = stage;
  const who = session.user?.email ?? session.user?.name ?? 'your account';

  const decide = async (approve: boolean) => {
    setError('');
    setBusy(true);
    try {
      // The engine says where to go: the application's own address, with a
      // code for it or with the refusal.
      window.location.assign(await decideConnection(search, approve));
    } catch (cause: unknown) {
      if (cause instanceof ConnectRefusal && cause.code === 'login_required') {
        // The session ended while the screen was open.
        auth.signIn(`${location.pathname}${location.search}`);
        return;
      }
      setError(explainConnectFailure(cause));
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title="Connect an application"
      description={
        <>
          <strong data-testid="connect-client">{request.clientName ?? 'An application'}</strong>{' '}
          wants to act as <strong data-testid="connect-who">{who}</strong>.
        </>
      }
      testId="connect"
    >
      <FormError testId="connect-error">{error}</FormError>
      <dl className="space-y-2 text-sm">
        <div>
          <dt className="text-muted-foreground">Its answer will be sent to</dt>
          <dd className="font-medium" data-testid="connect-destination">
            {request.redirectAddress}
          </dd>
        </div>
        {session.role && (
          <div>
            <dt className="text-muted-foreground">It will act under the role</dt>
            <dd className="font-medium" data-testid="connect-role">
              {session.role}
            </dd>
          </div>
        )}
      </dl>
      <p className="text-muted-foreground text-xs">
        It will be able to do what you can do here, and nothing your role is not granted. The name
        above is what the application calls itself; check where its answer is going before you
        allow it.
      </p>
      <div className="flex gap-2">
        <Button
          type="button"
          variant="outline"
          className="flex-1"
          data-testid="connect-deny"
          disabled={busy}
          onClick={() => decide(false)}
        >
          Deny
        </Button>
        <Button
          type="button"
          className="flex-1"
          data-testid="connect-allow"
          disabled={busy}
          onClick={() => decide(true)}
        >
          {busy ? 'Connecting…' : 'Allow'}
        </Button>
      </div>
    </AuthCard>
  );
}
