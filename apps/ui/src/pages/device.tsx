import { useEffect, useState, type FormEvent, type ReactElement } from 'react';
import { useLocation, useSearchParams } from 'react-router';
import { CircleCheckIcon, CircleXIcon, MonitorSmartphoneIcon, ShieldCheckIcon } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Field, FieldDescription, FieldError, FieldLabel } from '@/components/ui/field';
import { Spinner } from '@/components/ui/spinner';
import { AuthCard, AuthOutcome, FormError } from '../components/auth-card';
import { useAuth } from '../auth/auth-context';
import { answerDevice, lookupDevice, normaliseUserCode, type DeviceRequest } from '../auth/account-api';
import { ConsentSummary, type ConsentFact } from '../auth/consent-summary';
import { DEVICE_CODE_LENGTH, DeviceCodeInput, deviceCodeCharacters } from '../auth/device-code-input';
import { LoginRefusal, explainFailure } from '../auth/login-api';
import { NotYou } from '../auth/not-you';
import type { SessionState } from '../auth/session';

// Design reference (CLAUDE.md, "The Design System Is the Reference"): sign-in-11 — the code as an InputOTP in two groups, its icon chip and "Not you? Sign out" line, its outcome once answered — in sign-in-1's form column (AuthCard); the outlined Item list as /connect.

type Stage =
  | { kind: 'loading' }
  /** Signed in; no code yet, or the one in the link did not check out. */
  | { kind: 'enter'; session: SessionState }
  | { kind: 'ready'; session: SessionState; request: DeviceRequest }
  | { kind: 'answered'; status: 'approved' | 'denied'; clientName: string; session: SessionState };

const TITLE = 'Connect a device';

/** The refusal that is about the code itself, as opposed to the engine or the session. */
const aboutTheCode = (cause: unknown): boolean =>
  cause instanceof LoginRefusal && cause.code === 'invalid_user_code';

/**
 * Connecting a device that has no browser: `/device?user_code=XXXX-XXXX`
 * (ADR api-surfaces/022).
 *
 * An agent on a server, over SSH or in CI shows a short code and this address.
 * The person opens it wherever they are signed in, sees which application is
 * asking — the same facts as the consent screen at `/connect` — and allows or
 * denies. The application, still waiting on its own machine, then receives a
 * session of the person's, ended like any other connection from the account
 * page.
 *
 * The page never says which of "no such code", "already used" and "expired"
 * it was: the engine does not tell it, so that a typed guess learns nothing.
 * Whichever it was is said under the code, which is the thing to retype.
 */
export function DevicePage(): ReactElement {
  const auth = useAuth();
  const location = useLocation();
  const [query, setQuery] = useSearchParams();
  const [stage, setStage] = useState<Stage>({ kind: 'loading' });
  const [code, setCode] = useState(deviceCodeCharacters(query.get('user_code') ?? ''));
  const [busy, setBusy] = useState(false);
  // A refusal of the code is the code field's; anything else is the form's.
  const [codeError, setCodeError] = useState('');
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
        if (cancelled) return;
        (aboutTheCode(cause) ? setCodeError : setError)(explainFailure(cause));
        setStage({ kind: 'enter', session });
      }
    })();
    return () => {
      cancelled = true;
    };
    // The code in the link is read once; a typed one goes through `check`.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [auth]);

  if (stage.kind === 'loading') {
    return <AuthCard title={TITLE} icon={MonitorSmartphoneIcon} loading />;
  }

  if (stage.kind === 'answered') {
    const approved = stage.status === 'approved';
    return (
      <AuthOutcome
        icon={approved ? CircleCheckIcon : CircleXIcon}
        title={approved ? 'The device is connected' : 'The device was turned away'}
        testId="device-answered"
        descriptionTestId="device-status"
        description={
          approved
            ? `${stage.clientName} now acts as you. Go back to it; it will carry on by itself. You can end the connection from your account at any time.`
            : `${stage.clientName} was not connected. Nothing was shared with it.`
        }
        action={
          approved
            ? { label: 'Your account', to: '/account#applications', testId: 'device-account' }
            : {
                label: 'Connect another device',
                testId: 'device-another',
                onClick: () => {
                  setCode('');
                  setCodeError('');
                  setError('');
                  // The old code leaves the address too: "Not you?" and a
                  // reload come back to the empty form, not to a code that
                  // was already answered.
                  setQuery(
                    (current) => {
                      const next = new URLSearchParams(current);
                      next.delete('user_code');
                      return next;
                    },
                    { replace: true },
                  );
                  setStage({ kind: 'enter', session: stage.session });
                },
              }
        }
      />
    );
  }

  if (stage.kind === 'enter') {
    const check = async (event: FormEvent) => {
      event.preventDefault();
      setError('');
      setCodeError('');
      setBusy(true);
      try {
        const request = await lookupDevice(code);
        setStage({ kind: 'ready', session: stage.session, request });
      } catch (cause: unknown) {
        (aboutTheCode(cause) ? setCodeError : setError)(explainFailure(cause));
      } finally {
        setBusy(false);
      }
    };
    return (
      <AuthCard
        title={TITLE}
        icon={MonitorSmartphoneIcon}
        description="Type the code the device shows you. It is eight letters and digits, like ABCD-2345."
        testId="device"
        footer={<NotYou returnTo={`${location.pathname}${location.search}`} testId="device-sign-out" />}
      >
        <form onSubmit={(event) => void check(event)} noValidate className="flex flex-col gap-4">
          <Field data-invalid={codeError ? true : undefined}>
            <FieldLabel htmlFor="device-code">Code</FieldLabel>
            <DeviceCodeInput
              id="device-code"
              testId="device-code"
              autoFocus
              value={code}
              invalid={Boolean(codeError)}
              describedBy={codeError ? 'device-code-error' : 'device-code-hint'}
              onChange={(next) => {
                setCode(next);
                // The refusal was about another code.
                setCodeError('');
                setError('');
              }}
            />
            {codeError ? (
              <FieldError id="device-code-error" data-testid="device-code-error">
                {codeError}
              </FieldError>
            ) : (
              <FieldDescription id="device-code-hint">
                Only type a code a device of yours is showing you right now.
              </FieldDescription>
            )}
          </Field>
          <FormError testId="device-error">{error}</FormError>
          <Button
            type="submit"
            size="lg"
            className="w-full"
            disabled={busy || code.length < DEVICE_CODE_LENGTH}
            data-testid="device-check"
          >
            {busy ? <Spinner data-icon="inline-start" /> : null}
            {busy ? 'Checking…' : 'Continue'}
          </Button>
        </form>
      </AuthCard>
    );
  }

  const { request, session } = stage;
  const who = session.user?.email ?? session.user?.name ?? 'your account';
  const back = `/device?user_code=${encodeURIComponent(normaliseUserCode(request.userCode))}`;
  const decide = async (approve: boolean) => {
    setError('');
    setBusy(true);
    try {
      const status = await answerDevice(request.userCode, approve);
      setBusy(false);
      setStage({ kind: 'answered', status, clientName: request.clientName, session });
    } catch (cause: unknown) {
      // Signed out while the page was open: sign in, and come back to this code.
      if (cause instanceof LoginRefusal && cause.code === 'login_required') {
        auth.signIn(back);
        return;
      }
      setError(explainFailure(cause));
      setBusy(false);
    }
  };

  const facts: ConsentFact[] = [
    {
      icon: MonitorSmartphoneIcon,
      label: 'The code on the device',
      value: request.userCode,
      testId: 'device-user-code',
      mono: true,
    },
  ];
  if (session.role) {
    facts.push({ icon: ShieldCheckIcon, label: 'It will act under the role', value: session.role, testId: 'device-role' });
  }

  return (
    <AuthCard
      title={TITLE}
      icon={MonitorSmartphoneIcon}
      description={
        <>
          <strong className="font-medium text-foreground" data-testid="device-client">
            {request.clientName}
          </strong>{' '}
          wants to act as{' '}
          <strong className="font-medium text-foreground" data-testid="device-who">
            {who}
          </strong>
          .
        </>
      }
      testId="device"
      footer={<NotYou returnTo={back} testId="device-sign-out" />}
    >
      <ConsentSummary
        facts={facts}
        warning="Allow it only if the device in front of you shows this same code. It will be able to do what you can do here, and nothing your role is not granted."
        error={error}
        busy={busy}
        onAllow={() => void decide(true)}
        onDeny={() => void decide(false)}
        testIdPrefix="device"
      />
    </AuthCard>
  );
}
