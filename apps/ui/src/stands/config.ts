import type { ResourceMapping } from '../data/donat-data-provider';
import { declaredResource, declaredResourceProblem, type DeclaredResourceConfig } from './declared';
import { peopleResources } from './people';
import { usersResource, type Stand, type StandUsers } from './types';

/**
 * Stands, from configuration.
 *
 * The panel is not written against any one deployment. What it needs to know
 * is where an engine serves GraphQL, **which role to run as**, and how that
 * deployment spells its people — all three are configuration, because the
 * answers differ per deployment and none of them belongs in this repository.
 *
 * The role is the important one. Every deployment calls its operator role
 * something: `admin`, `support`, `staff`, `operator`. Whatever it is, it is an
 * ordinary role that deployment's own metadata grants permissions to — this
 * engine has no admin role, so naming one here grants nothing at all. The
 * panel simply asserts the name it was configured with, and the engine answers
 * with exactly that role's permissions.
 */

/** One stand as it is written in `VITE_DONAT_STANDS`. */
export interface StandConfig {
  id?: string;
  label?: string;
  /** Defaults to `VITE_DONAT_GRAPHQL_URL`, i.e. this panel's own origin. */
  graphqlUrl?: string;
  /** Defaults to `VITE_DONAT_ROLE`. */
  role?: string;
  /**
   * How to reach this deployment's people. Omit it and the stand shows the
   * engine's own users and invitations (`people.ts`), which is where they are
   * when the engine signs them in itself; a deployment whose people are rows
   * of a table of its own says so here.
   */
  users?: Partial<StandUsers> & { mapping?: Partial<ResourceMapping> };
  /**
   * The application's own tables this stand offers, declared as data (see
   * `declared.ts`): offered after the people, in the order written. A
   * declaration that does not hold together is reported and left out, so a
   * typo in one does not take the others with it.
   */
  resources?: DeclaredResourceConfig[];
  /**
   * `false`: this stand offers no people screens at all. For a role whose
   * deployment does not let it manage people — a customer-facing console
   * whose members see their own account and nothing of anybody else's —
   * where the engine's Users, Invitations, Journal and Keys would only ever
   * answer with refusals.
   */
  people?: false;
}

function usersFrom(config: NonNullable<StandConfig['users']>): StandUsers {
  // A declared stand describes its own people from scratch. Borrowing the
  // engine's column names here would send a deployment's queries to a table
  // it never tracked, and the failure would look like a permission problem
  // rather than a configuration one.
  const nameField = config.nameField ?? 'name';
  const emailField = config.emailField ?? 'email';
  const mapping: Partial<ResourceMapping> = config.mapping ?? {};
  return {
    table: config.table ?? 'users',
    nameField,
    emailField,
    identityField: config.identityField,
    extraFields: config.extraFields,
    mapping: {
      // Selecting a column the role cannot read fails the whole document, so
      // the default is the smallest set the screen needs.
      selectFields: mapping.selectFields ?? [
        'id',
        nameField,
        ...(emailField ? [emailField] : []),
        ...(config.identityField ? [config.identityField] : []),
        ...(config.extraFields ?? []).map((extra) => extra.name),
      ],
      // Absent means "write nothing": a panel that guesses at writable
      // columns discovers it was wrong by failing an operator's save.
      updatableFields: mapping.updatableFields ?? [],
      aggregate: mapping.aggregate ?? false,
      orderByField: mapping.orderByField ?? 'id',
      pkType: mapping.pkType,
      pkField: mapping.pkField,
      byPkRoot: mapping.byPkRoot,
      fixedFilter: mapping.fixedFilter,
      fields: mapping.fields,
    },
  };
}

/** Turn one configured entry into a stand. */
export function standFromConfig(config: StandConfig, defaults: Required<Pick<StandConfig, 'graphqlUrl' | 'role'>>): Stand {
  const role = config.role ?? defaults.role;
  const graphqlUrl = config.graphqlUrl ?? defaults.graphqlUrl;
  const id = config.id ?? `${role}@${graphqlUrl}`;
  return {
    id,
    label: config.label ?? role,
    graphqlUrl,
    role,
    // A stand that declares its own people gets exactly the screen it
    // described. One that declares none gets the engine's own: its users, and
    // the invitations that let a new one in.
    resources: [
      ...(config.people === false
        ? []
        : config.users
          ? [usersResource(usersFrom(config.users))]
          : peopleResources()),
      ...declaredResources(
        config.resources,
        (config.people === false ? [] : config.users ? ['users'] : peopleResources()).map((entry) =>
          typeof entry === 'string' ? entry : entry.name,
        ),
      ),
    ],
  };
}

function declaredResources(declared: unknown, taken: readonly string[] = []): ReturnType<typeof declaredResource>[] {
  if (declared === undefined) return [];
  if (!Array.isArray(declared)) {
    console.error('[donat-admin] a stand\'s resources is a list; ignoring it');
    return [];
  }
  // A column may point only at a resource declared before it: that is the
  // order the registry resolves relations in.
  const accepted: ReturnType<typeof declaredResource>[] = [];
  for (const entry of declared) {
    const problem = declaredResourceProblem(entry, [...taken, ...accepted.map((resource) => resource.name)]);
    if (problem) {
      console.error(`[donat-admin] stand resource left out: ${problem}`);
      continue;
    }
    accepted.push(declaredResource(entry as DeclaredResourceConfig));
  }
  return accepted;
}

/**
 * Read `VITE_DONAT_STANDS`. Anything unparseable is reported and ignored: a
 * panel that silently falls back to one stand when it was configured with four
 * is worse than one that says so in the console and shows the default.
 */
export function standsFromEnv(
  raw: string | undefined,
  defaults: Required<Pick<StandConfig, 'graphqlUrl' | 'role'>>,
): Stand[] {
  if (!raw || raw.trim() === '') return [standFromConfig({}, defaults)];
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    console.error('[donat-admin] VITE_DONAT_STANDS is not valid JSON; using the default stand', error);
    return [standFromConfig({}, defaults)];
  }
  const entries = Array.isArray(parsed) ? parsed : [parsed];
  const stands = entries
    .filter((entry): entry is StandConfig => entry !== null && typeof entry === 'object')
    .map((entry) => standFromConfig(entry, defaults));
  return stands.length > 0 ? stands : [standFromConfig({}, defaults)];
}
