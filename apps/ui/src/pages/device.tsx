import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useLocation, useSearchParams } from 'react-router';
import { CircleCheckIcon, CircleXIcon, MonitorSmartphoneIcon, ShieldCheckIcon } from 'lucide-react';
import { Alert, AlertDescription } from '@/components/ui/alert';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldLabel } from '@/components/ui/field';
import { Input } from '@/components/ui/input';
import { Item, ItemContent, ItemDescription, ItemGroup, ItemMedia, ItemTitle } from '@/components/ui/item';
import { Spinner } from '@/components/ui/spinner';
import { AuthCard, FormError } from '../components/auth-card';
import { useAuth } from '../auth/auth-context';
import { answerDevice, lookupDevice, normaliseUserCode, type DeviceRequest } from '../auth/account-api';
import { LoginRefusal, explainFailure } from '../auth/login-api';
import type { SessionState } from '../auth/session';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): the sign-in block (sign-in-1) frame, with an outlined Item list, as /connect.

type Stage =
  | { kind: 'loading' }
  /** Signed in; no code yet, or the one in the link did not check out. */
  | { kind: 'enter'; session: SessionState; refusal?: string }
  | { kind: 'ready'; session: SessionState; request: DeviceRequest }
  | { kind: 'answered'; status: 'approved' | 'denied'; clientName: string };

/**
 * Connecting a device that has no browser: `/device?user_code=XXXX-XXXX`
 * (ADR api-surfaces/022).
 *
 * An agent on a server, over SSH or in CI shows a short code and this address.
 * The person opens it wherever they are signed in, sees which application is
 * asking — the same three facts as the consent screen at `/connect` — and
 * allows or denies. The application, still waiting on its own machine, then
 * receives a session of the person's, ended like any other connection from
 * the account page.
 *
 * The page never says which of "no such code", "already used" and "expired"
 * it was: the engine does not tell it, so that a typed guess learns nothing.
 */
export function DevicePage(): ReactElement {
  const auth = useAuth();
  const location = useLocation();
  const [query] = useSearchParams();
  const [stage, setStage] = useState<Stage>({ kind: 'loading' });
  const [code, setCode] = useState(query.get('user_code') ?? '');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  useEffect(() => {
    let cancelled = false;
    (async () => {
      const session = await auth.session();
      if (cancelled) return;
      if (!session.authenticated) {
        auth.signIn(`${location.pathname}${location.search}`);
        return;
      }
      if (session.passwordChangeRequired) {
        window.location.assign(`/password?redirect=${encodeURIComponent(`${location.pathname}${location.search}`)}`);
        return;
      }
      const given = query.get('user_code');
      if (!given) {
        setStage({ kind: 'enter', session });
        return;
      }
      try {
        const request = await lookupDevice(given);
        if (!cancelled) setStage({ kind: 'ready', session, request });
      } catch (cause: unknown) {
        if (!cancelled) setStage({ kind: 'enter', session, refusal: explainFailure(cause) });
      }
    })();
    return () => {
      cancelled = true;
    };
    // The code in the link is read once; a typed one goes through `check`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [auth]);

  if (stage.kind === 'loading') {
    return (
      <AuthCard title="Connect a device">
        <p className="flex items-center justify-center gap-2 text-sm text-muted-foreground" role="status">
          <Spinner />
          Loading…
        </p>
      </AuthCard>
    );
  }

  if (stage.kind === 'answered') {
    const approved = stage.status === 'approved';
    return (
      <AuthCard
        title={approved ? 'The device is connected' : 'The device was turned away'}
        testId="device-answered"
      >
        <Alert>
          {approved ? <CircleCheckIcon /> : <CircleXIcon />}
          <AlertDescription data-testid="device-status">
            {approved
              ? `${stage.clientName} now acts as you. Go back to it; it will carry on by itself. You can end the connection from your account at any time.`
              : `${stage.clientName} was not connected. Nothing was shared with it.`}
          </AlertDescription>
        </Alert>
      </AuthCard>
    );
  }

  if (stage.kind === 'enter') {
    const check = async (event: FormEvent) => {
      event.preventDefault();
      setError('');
      setBusy(true);
      try {
        const request = await lookupDevice(code);
        setStage({ kind: 'ready', session: stage.session, request });
      } catch (cause: unknown) {
        setError(explainFailure(cause));
      } finally {
        setBusy(false);
      }
    };
    return (
      <AuthCard
        title="Connect a device"
        description="Type the code the device shows you. It is eight letters and digits, like ABCD-2345."
        testId="device"
      >
        {stage.refusal && !error ? (
          <Alert variant="destructive">
            <AlertDescription id="device-refused" data-testid="device-refused">
              {stage.refusal}
            </AlertDescription>
          </Alert>
        ) : null}
        <form onSubmit={(event) => void check(event)} noValidate className="flex flex-col gap-4">
          <Field>
            <FieldLabel htmlFor="device-code">Code</FieldLabel>
            <Input
              id="device-code"
              autoComplete="off"
              autoCapitalize="characters"
              spellCheck={false}
              autoFocus
              placeholder="XXXX-XXXX"
              className="font-mono tracking-widest uppercase"
              data-testid="device-code"
              value={code}
              aria-invalid={error || stage.refusal ? true : undefined}
              aria-describedby={error ? 'device-error' : stage.refusal ? 'device-refused' : undefined}
              onChange={(event) => {
                setCode(event.target.value);
                setError('');
                // The refusal was about the code in the link; this is another one.
                if (stage.refusal) setStage({ kind: 'enter', session: stage.session });
              }}
            />
            <FieldDescription>Only type a code a device of yours is showing you right now.</FieldDescription>
          </Field>
          <FormError testId="device-error">{error}</FormError>
          <Button type="submit" className="w-full" disabled={busy || normaliseUserCode(code).length < 9} data-testid="device-check">
            {busy ? <Spinner data-icon="inline-start" /> : null}
            Continue
          </Button>
        </form>
      </AuthCard>
    );
  }

  const { request, session } = stage;
  const who = session.user?.email ?? session.user?.name ?? 'your account';
  const decide = async (approve: boolean) => {
    setError('');
    setBusy(true);
    try {
      const status = await answerDevice(request.userCode, approve);
      setStage({ kind: 'answered', status, clientName: request.clientName });
    } catch (cause: unknown) {
      // Signed out while the page was open: sign in, and come back to this code.
      if (cause instanceof LoginRefusal && cause.code === 'login_required') {
        auth.signIn(`/device?user_code=${encodeURIComponent(request.userCode)}`);
        return;
      }
      setError(explainFailure(cause));
      setBusy(false);
    }
  };

  return (
    <AuthCard
      title="Connect a device"
      description={
        <>
          <strong className="font-medium text-foreground" data-testid="device-client">
            {request.clientName}
          </strong>{' '}
          wants to act as <strong className="font-medium text-foreground" data-testid="device-who">{who}</strong>.
        </>
      }
      testId="device"
    >
      <FormError testId="device-error">{error}</FormError>
      <ItemGroup className="gap-2">
        <Item variant="outline" size="sm" role="listitem">
          <ItemMedia variant="icon">
            <MonitorSmartphoneIcon aria-hidden="true" />
          </ItemMedia>
          <ItemContent>
            <ItemDescription>The code on the device</ItemDescription>
            <ItemTitle className="font-mono tracking-widest" data-testid="device-user-code">
              {request.userCode}
            </ItemTitle>
          </ItemContent>
        </Item>
        {session.role ? (
          <Item variant="outline" size="sm" role="listitem">
            <ItemMedia variant="icon">
              <ShieldCheckIcon aria-hidden="true" />
            </ItemMedia>
            <ItemContent>
              <ItemDescription>It will act under the role</ItemDescription>
              <ItemTitle data-testid="device-role">{session.role}</ItemTitle>
            </ItemContent>
          </Item>
        ) : null}
      </ItemGroup>
      <p className="text-sm text-muted-foreground">
        Allow it only if the device in front of you shows this same code. It will be able to do what
        you can do here, and nothing your role is not granted.
      </p>
      <div className="flex flex-col gap-2">
        <Button type="button" className="w-full" data-testid="device-allow" disabled={busy} onClick={() => void decide(true)}>
          {busy ? <Spinner data-icon="inline-start" /> : null}
          {busy ? 'Connecting…' : 'Allow'}
        </Button>
        <Button type="button" variant="outline" className="w-full" data-testid="device-deny" disabled={busy} onClick={() => void decide(false)}>
          Deny
        </Button>
      </div>
    </AuthCard>
  );
}
