import type { ReactElement } from 'react';
import { Badge } from '@/components/ui/badge';
import { Skeleton } from '@/components/ui/skeleton';
import { DeclaredIn } from './declared';
import { formatNumber } from './format';
import { CopyField, CopyableValue } from './ids';
import { ButtonLink } from './link';
import { Page, PageHeader, SectionCard } from './page';
import { StatusBadge, YesNoBadge } from './presentation';
import { SettingFacts, usePublicDocument, type SettingFact } from './settings-parts';
import { ErrorState, RetryButton } from './states';

/**
 * Sign-in: which ways into this deployment are on, and how an assistant
 * signs in through it. Built from the settings blocks — settings-11's
 * right-hand cards, a ruled head with the state and the "Declared in" badge,
 * the facts as description-list-1 rows, the addresses to copy as
 * settings-11's endpoint URL (`CopyableValue`) and the redirect address to
 * register as dialog-1's copy field (`CopyField`).
 *
 * Read-only and public: it reads `/auth/providers`, which the sign-in page
 * reads too, and `/.well-known/oauth-authorization-server`, which an
 * assistant's client reads. Neither holds a secret, and neither is mounted
 * where its feature is off — which is how the screen tells "off" from
 * "broken". How people sign in is the deployment's environment
 * (`DONAT_AUTH_*`, `DONAT_SSO_*`), set at deploy time; nothing here changes it.
 */

const TITLE = 'Sign-in';
const DESCRIPTION =
  'How people sign in to this deployment, and how an assistant signs in through it. Set where the deployment is configured; this screen only reads it.';

const AUTH_HOW = 'Set in the deployment’s environment (DONAT_AUTH_*). It changes with a deploy, never here.';
const SSO_HOW = 'Set in the deployment’s environment (DONAT_SSO_*). It changes with a deploy, never here.';

/** What `/auth/providers` answers. */
interface Providers {
  password: boolean;
  signup: boolean;
  recovery: boolean;
  password_min_length?: number | null;
  sso?: { id: string; name?: string | null }[];
}

/** The parts of the authorization server's metadata (RFC 8414) this screen shows. */
interface AuthorizationServer {
  issuer?: string;
  authorization_endpoint?: string;
  token_endpoint?: string;
  registration_endpoint?: string;
  device_authorization_endpoint?: string;
  revocation_endpoint?: string;
}

/** Where an assistant's client finds how to sign in. */
export const AUTHORIZATION_SERVER_PATH = '/.well-known/oauth-authorization-server';

export function SignInSettingsScreen(): ReactElement {
  const providers = usePublicDocument<Providers>('/auth/providers');
  const server = usePublicDocument<AuthorizationServer>(AUTHORIZATION_SERVER_PATH);
  // A provider registers the callback on the deployment's public address;
  // the authorization server names it as its issuer, else this origin is it.
  const base = server.status === 'ready' && server.data.issuer ? server.data.issuer : window.location.origin;
  return (
    <Page testId="settings-sign-in">
      <PageHeader title={TITLE} description={DESCRIPTION} />
      {providers.status === 'failed' ? (
        <ErrorState
          title="How people sign in could not be read"
          description={providers.message}
          action={<RetryButton onRetry={providers.reload} />}
        />
      ) : providers.status === 'loading' ? (
        <CardSkeleton />
      ) : providers.status === 'absent' ? (
        <SectionCard
          title="How people sign in"
          badge={
            <>
              <StatusBadge label="Off" tone="neutral" />
              <DeclaredIn file="DONAT_AUTH_*" how={AUTH_HOW} />
            </>
          }
          description={
            <span data-testid="sign-in-off">
              This deployment does not sign people in itself: every session is a token another issuer signs, and the
              engine only checks it.
            </span>
          }
          testId="sign-in-people"
        />
      ) : (
        <>
          <People providers={providers.data} />
          {providers.data.sso?.length ? <SingleSignOn providers={providers.data.sso} callback={`${base}/sso/callback`} /> : null}
        </>
      )}
      {server.status === 'failed' ? (
        <ErrorState
          title="How assistants sign in could not be read"
          description={server.message}
          action={<RetryButton onRetry={server.reload} />}
        />
      ) : server.status === 'loading' ? (
        providers.status === 'loading' ? null : <CardSkeleton />
      ) : (
        <Assistants server={server.status === 'ready' ? server.data : null} />
      )}
    </Page>
  );
}

function CardSkeleton(): ReactElement {
  return (
    <div className="flex flex-col gap-3 rounded-xl border p-4" aria-busy="true">
      <Skeleton className="h-6 w-48" />
      <Skeleton className="h-4 w-72" />
      <Skeleton className="h-16 w-full" />
    </div>
  );
}

/** The ways a person gets in, each on or off. */
function People({ providers }: { providers: Providers }): ReactElement {
  const sso = providers.sso ?? [];
  const facts: SettingFact[] = [
    {
      label: 'Password',
      testId: 'sign-in-password',
      value: <YesNoBadge value={providers.password} yes="On" no="Off" />,
    },
    ...(providers.password && providers.password_min_length
      ? [
          {
            label: 'Shortest password',
            testId: 'sign-in-min-length',
            value: `${formatNumber(providers.password_min_length)} characters`,
          },
        ]
      : []),
    {
      label: 'Signing up',
      testId: 'sign-in-signup',
      value: <YesNoBadge value={providers.signup} yes="Open to anybody" no="By invitation only" />,
    },
    {
      label: 'Account recovery',
      testId: 'sign-in-recovery',
      value: <YesNoBadge value={providers.recovery} yes="On" no="Off" />,
    },
    {
      label: 'Single sign-on',
      testId: 'sign-in-sso',
      value: sso.length ? (
        <span className="flex flex-wrap gap-1.5">
          {sso.map((provider) => (
            <Badge key={provider.id} variant="outline" className="font-normal">
              {provider.name || provider.id}
            </Badge>
          ))}
        </span>
      ) : (
        'None'
      ),
    },
  ];
  return (
    <SectionCard
      title="How people sign in"
      badge={
        <>
          <StatusBadge label="On" tone="positive" />
          <DeclaredIn file="DONAT_AUTH_*" how={AUTH_HOW} />
        </>
      }
      description="This deployment keeps its own people and signs them in itself. Somebody it does not know is let in only as sign-up and single sign-on allow."
      testId="sign-in-people"
    >
      <SettingFacts facts={facts} testId="sign-in-facts" />
    </SectionCard>
  );
}

/**
 * The single sign-on providers, and the one address each must have registered
 * as where it sends people back: `<public address>/sso/callback`.
 */
function SingleSignOn({ providers, callback }: { providers: { id: string; name?: string | null }[]; callback: string }): ReactElement {
  return (
    <SectionCard
      title="Single sign-on"
      badge={<DeclaredIn file="DONAT_SSO_*" how={SSO_HOW} />}
      description={`${formatNumber(providers.length)} ${providers.length === 1 ? 'provider' : 'providers'}. Each sends people back to the same address, which it must have registered.`}
      testId="sign-in-sso-card"
    >
      <div className="flex flex-col gap-4">
        <CopyField
          id="sign-in-callback"
          label="Redirect address to register at the provider"
          value={callback}
          copyLabel="Copy the redirect address"
          testId="sign-in-callback"
        />
        <SettingFacts
          facts={providers.map((provider) => ({
            label: provider.name || provider.id,
            value: <span className="font-mono text-xs">{provider.id}</span>,
          }))}
        />
      </div>
    </SectionCard>
  );
}

/**
 * How an assistant's client signs a person in through this deployment: the
 * authorization server's own addresses, as its metadata document says them.
 * Off — the document is not served — where the deployment serves no MCP or
 * does not sign people in itself.
 */
function Assistants({ server }: { server: AuthorizationServer | null }): ReactElement {
  // Where a client looks: under the issuer, the deployment's public address.
  const discovery = `${server?.issuer || window.location.origin}${AUTHORIZATION_SERVER_PATH}`;
  if (!server) {
    return (
      <SectionCard
        title="How assistants sign in"
        badge={
          <>
            <StatusBadge label="Off" tone="neutral" />
            <DeclaredIn file="DONAT_AUTH_*" how={AUTH_HOW} />
          </>
        }
        description={
          <span data-testid="sign-in-assistants-off">
            No assistant can sign in through this deployment: it serves no MCP, or it does not sign people in itself.
          </span>
        }
        testId="sign-in-assistants"
      />
    );
  }
  const endpoints: SettingFact[] = [
    { label: 'Discovery', value: discovery, testId: 'sign-in-discovery' },
    { label: 'Issuer', value: server.issuer },
    { label: 'Authorization', value: server.authorization_endpoint },
    { label: 'Token', value: server.token_endpoint },
    { label: 'Registration', value: server.registration_endpoint },
    { label: 'Device authorization', value: server.device_authorization_endpoint },
  ]
    .filter((fact): fact is SettingFact & { value: string } => typeof fact.value === 'string' && fact.value !== '')
    .map((fact) => ({
      ...fact,
      value: <CopyableValue value={fact.value as string} label={`${fact.label.toLowerCase()} address`} />,
    }));
  return (
    <SectionCard
      title="How assistants sign in"
      badge={
        <>
          <StatusBadge label="On" tone="positive" />
          <DeclaredIn file="DONAT_AUTH_*" how={AUTH_HOW} />
        </>
      }
      description="An assistant’s client finds these at the discovery address, registers itself, and sends the person here to approve it. It then acts as that person, with their role, and nothing more."
      action={
        <ButtonLink to="/settings/assistants" variant="outline" size="sm" data-testid="sign-in-connect-assistant">
          Connect an assistant
        </ButtonLink>
      }
      testId="sign-in-assistants"
    >
      <SettingFacts facts={endpoints} testId="sign-in-endpoints" />
    </SectionCard>
  );
}
