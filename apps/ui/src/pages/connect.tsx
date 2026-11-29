import { useEffect, useState, type ReactElement } from 'react';
import { useLocation } from 'react-router';
import { SendIcon, ShieldCheckIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import {
  Item,
  ItemContent,
  ItemDescription,
  ItemGroup,
  ItemMedia,
  ItemTitle,
} from '@/components/ui/item';
import { Spinner } from '@/components/ui/spinner';
import { Alert, AlertDescription } from '@/components/ui/alert';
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

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-in block (sign-in-1) frame, with an outlined Item list.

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
      // A session good only for choosing a new password chooses it first.
      if (session.passwordChangeRequired) {
        window.location.assign(
          `/password?redirect=${encodeURIComponent(`${location.pathname}${location.search}`)}`,
        );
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

  if (stage.kind === 'refused') {
    return (
      <AuthCard title="This application cannot be connected" testId="connect-refused">
        <Alert variant="destructive">
          <AlertDescription data-testid="connect-refused-reason">{stage.message}</AlertDescription>
        </Alert>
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
          <strong className="font-medium text-foreground" data-testid="connect-client">{request.clientName ?? 'An application'}</strong>{' '}
          wants to act as <strong className="font-medium text-foreground" data-testid="connect-who">{who}</strong>.
        </>
      }
      testId="connect"
    >
      <FormError testId="connect-error">{error}</FormError>
      <ItemGroup className="gap-2">
        <Item variant="outline" size="sm" role="listitem">
          <ItemMedia variant="icon">
            <SendIcon aria-hidden="true" />
          </ItemMedia>
          <ItemContent>
            <ItemDescription>Its answer will be sent to</ItemDescription>
            <ItemTitle className="line-clamp-none break-all" data-testid="connect-destination">
              {request.redirectAddress}
            </ItemTitle>
          </ItemContent>
        </Item>
        {session.role && (
          <Item variant="outline" size="sm" role="listitem">
            <ItemMedia variant="icon">
              <ShieldCheckIcon aria-hidden="true" />
            </ItemMedia>
            <ItemContent>
              <ItemDescription>It will act under the role</ItemDescription>
              <ItemTitle data-testid="connect-role">{session.role}</ItemTitle>
            </ItemContent>
          </Item>
        )}
      </ItemGroup>
      <p className="text-sm text-muted-foreground">
        It will be able to do what you can do here, and nothing your role is not granted. The name
        above is what the application calls itself; check where its answer is going before you
        allow it.
      </p>
      <div className="flex flex-col gap-2">
        <Button
          type="button"
          className="w-full"
          data-testid="connect-allow"
          disabled={busy}
          onClick={() => decide(true)}
        >
          {busy && <Spinner data-icon="inline-start" />}
          {busy ? 'Connecting…' : 'Allow'}
        </Button>
        <Button
          type="button"
          variant="outline"
          className="w-full"
          data-testid="connect-deny"
          disabled={busy}
          onClick={() => decide(false)}
        >
          Deny
        </Button>
      </div>
    </AuthCard>
  );
}
