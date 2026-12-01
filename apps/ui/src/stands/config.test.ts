import { describe, expect, it, vi } from 'vitest';
import { standFromConfig, standsFromEnv } from './config';
import { actionVariables, declaredDefinitionOptions, declaredResource, declaredResourceProblem, type DeclaredAction } from './declared';
import { invitationLink, looksLikeAnAddress } from './people';
import { fieldMeta } from '../panel/resource-meta';

const DEFAULTS = { graphqlUrl: '/v1/graphql', role: 'admin' };

describe('stands from configuration', () => {
  it('gives an unconfigured panel one stand at its own origin', () => {
    const [stand] = standsFromEnv(undefined, DEFAULTS);
    expect(stand.graphqlUrl).toBe('/v1/graphql');
    expect(stand.role).toBe('admin');
    // The platform's question is who can get in, and by default the answer
    // is the engine's own: its users, the invitations that let one in, the
    // journal of what happened to their accounts, and the keys that act as them.
    expect(stand.resources.map((r) => r.name)).toEqual(['users', 'invitations', 'journal', 'keys']);
  });

  it('takes whatever the deployment calls its operator role', () => {
    // `admin`, `support`, `operator` — the name is a per-deployment fact, and
    // asserting it grants nothing: the deployment's own permissions decide.
    for (const role of ['support', 'operator', 'back_office']) {
      const stand = standFromConfig({ role }, DEFAULTS);
      expect(stand.role).toBe(role);
      expect(stand.label).toBe(role);
    }
  });

  it('serves several deployments from one panel', () => {
    const stands = standsFromEnv(
      JSON.stringify([
        { id: 'eu', label: 'EU', graphqlUrl: 'https://eu.example/v1/graphql', role: 'support' },
        { id: 'us', label: 'US', graphqlUrl: 'https://us.example/v1/graphql', role: 'admin' },
      ]),
      DEFAULTS,
    );
    expect(stands.map((s) => s.id)).toEqual(['eu', 'us']);
    expect(stands.map((s) => s.role)).toEqual(['support', 'admin']);
  });

  it('reads a deployment that spells its people differently', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'operator',
          users: {
            table: 'account',
            nameField: 'full_name',
            emailField: 'login',
            identityField: 'external_id',
            extraFields: [{ name: 'created_at', label: 'Joined', kind: 'dateTime' }],
            mapping: { updatableFields: ['full_name'], pkType: 'uuid' },
          },
        },
      ]),
      DEFAULTS,
    );
    const users = stand.resources[0];
    expect(users.mapping.table).toBe('account');
    // The selection is derived from what the screen shows, so a column the
    // role cannot read is never asked for by accident.
    expect(users.mapping.selectFields).toEqual([
      'id',
      'full_name',
      'login',
      'external_id',
      'created_at',
    ]);
    expect(users.mapping.updatableFields).toEqual(['full_name']);
    expect(users.mapping.pkType).toBe('uuid');
  });

  it('shows the engine\'s own users when a stand declares no people of its own', () => {
    const [stand] = standsFromEnv(JSON.stringify([{ role: 'operator' }]), DEFAULTS);
    const users = stand.resources[0].mapping;
    // A tracked table like any other, read and written through its ordinary
    // roots — and keyed by `user_id`, which is what a session carries.
    expect(users.table).toBe('donat_auth_user');
    expect(users.fields).toBeUndefined();
    expect(users.pkField).toBe('user_id');
    expect(users.pkType).toBe('String');
    expect(users.selectFields.slice(0, 8)).toEqual([
      // The key twice: once as the column, once under the name a list links
      // a row by.
      'id: user_id',
      'user_id',
      'user_email',
      'user_alias',
      'user_role',
      'tenant_id',
      'blocked',
      'created_at',
    ]);
    // And, through the relationships the deployment declares, the newest open
    // invitation and the newest sign-in — no other column of either table.
    expect(users.selectFields.slice(8)).toEqual([
      expect.stringMatching(
        /^invitations\(where: \{ accepted_at: \{ _is_null: true \}, purpose: \{ _eq: invitation \} \}.*limit: 5\) \{ id purpose expires_at \}$/,
      ),
      expect.stringMatching(/^events\(where: \{ kind: \{ _in: \[sign_in, sign_in_sso, invitation_accepted\] \} \}.*limit: 1\) \{ at \}$/),
    ]);
    // The address is chosen when the row is made and not changed after: it
    // is what a password login finds the row by.
    expect(users.updatableFields).toEqual(['user_alias', 'user_role', 'tenant_id', 'blocked']);
  });

  it('never reads or writes a password hash', () => {
    const [stand] = standsFromEnv(undefined, DEFAULTS);
    // Neither selected nor writable on either screen: a permission that
    // exposed the column would hand out every verifier, and the panel must not
    // be the reason somebody writes one.
    for (const resource of stand.resources) {
      expect(resource.mapping.selectFields).not.toContain('password_hash');
      expect(resource.mapping.updatableFields ?? []).not.toContain('password_hash');
    }
  });

  it('lists invitations, and builds the link somebody is sent from one', () => {
    const [stand] = standsFromEnv(undefined, DEFAULTS);
    const invitations = stand.resources[1].mapping;
    expect(invitations.table).toBe('donat_auth_invitation');
    expect(invitations.pkType).toBe('uuid');
    expect(invitations.selectFields).toEqual([
      'id',
      'user_id',
      'purpose',
      'expires_at',
      'accepted_at',
      'created_at',
    ]);
    // Made, used or deleted — never edited.
    expect(invitations.updatableFields).toEqual([]);
    // The link is this panel's own route on the origin it is being used from.
    expect(invitationLink('3f0c9a52-0d0e-4a57-9d6e-6f3b1f2a7c11', 'https://app.example')).toBe(
      'https://app.example/invitation/3f0c9a52-0d0e-4a57-9d6e-6f3b1f2a7c11',
    );
  });

  it('replaces the engine\'s users with a stand\'s own, and adds nothing beside them', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([{ role: 'admin', users: { table: 'customer', nameField: 'name' } }]),
      DEFAULTS,
    );
    // A deployment whose people are rows of its own table has said where they
    // are. The invitations screen belongs to the engine's users, so it goes
    // with them rather than pointing at a table this stand never mentioned.
    expect(stand.resources.map((r) => r.name)).toEqual(['users']);
    expect(stand.resources[0].mapping.table).toBe('customer');
  });

  it('writes nothing unless a declared stand said which columns it may write', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([{ role: 'admin', users: { table: 'customer', nameField: 'name' } }]),
      DEFAULTS,
    );
    // A deployment whose people are rows describes them from scratch, and
    // says nothing about writing until it means to.
    expect(stand.resources[0].mapping.table).toBe('customer');
    expect(stand.resources[0].mapping.fields).toBeUndefined();
    expect(stand.resources[0].mapping.updatableFields).toEqual([]);
  });

  it('says so and carries on when the configuration cannot be read', () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const stands = standsFromEnv('{not json', DEFAULTS);
    expect(stands).toHaveLength(1);
    expect(stands[0].role).toBe('admin');
    expect(error).toHaveBeenCalled();
    error.mockRestore();
  });

  it('accepts a single object as well as an array', () => {
    const stands = standsFromEnv(JSON.stringify({ role: 'support' }), DEFAULTS);
    expect(stands.map((s) => s.role)).toEqual(['support']);
  });
});

describe('an address a person form will send', () => {
  it('is something, an at sign, and something with a dot in it', () => {
    for (const address of ['ada@example.test', ' ada@example.test ', 'a.b+c@sub.example.co']) {
      expect(looksLikeAnAddress(address), address).toBe(true);
    }
  });

  it('is not a word, half an address, or a sentence', () => {
    // The engine's table refuses each of these with a constraint's name; the
    // form refuses them first, in words.
    for (const notOne of ['dawdaw', '', 'ada@', '@example.test', 'ada@localhost', 'a b@example.test', 'a@b@example.test']) {
      expect(looksLikeAnAddress(notOne), JSON.stringify(notOne)).toBe(false);
    }
  });
});

describe('resources a stand declares', () => {
  it('offers the tables a stand declares, after its people, as data', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          resources: [
            {
              name: 'organizations',
              table: 'organization',
              label: { single: 'Organization', plural: 'Organizations' },
              idType: 'uuid',
              displayField: 'name',
              fields: [
                { name: 'name', label: 'Name', required: true },
                { name: 'slug', label: 'Address', readonly: true },
                { name: 'status', label: 'Status', readonly: true },
              ],
              list: ['name', 'slug', 'status'],
              status: { field: 'status', label: 'Status', tones: { serving: 'positive', locked: 'waiting' } },
            },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources.map((r) => r.name)).toEqual(['users', 'invitations', 'journal', 'keys', 'organizations']);
    const organizations = stand.resources.at(-1)!;
    expect(organizations.mapping.table).toBe('organization');
    expect(organizations.mapping.pkType).toBe('uuid');
    // What the deployment decides is shown and never sent.
    expect(organizations.mapping.updatableFields).toEqual(['name']);
    expect(organizations.mapping.selectFields).toEqual(['id', 'name', 'slug', 'status']);
    const status = organizations.presentation!.status!;
    expect(status.of({ status: 'locked' })).toEqual({ label: 'locked', tone: 'waiting' });
    expect(status.of({ status: 'deleted' })).toEqual({ label: 'deleted', tone: 'neutral' });
    expect(status.options!.map((o) => o.label)).toEqual(['serving', 'locked']);
  });

  it('leaves out a declaration that does not hold together, and keeps the rest', () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          resources: [
            { name: 'Bad Name', table: 't', label: { single: 'A', plural: 'As' }, fields: [{ name: 'a', label: 'A' }] },
            { name: 'jobs', table: 'provision_job', label: { single: 'Job', plural: 'Jobs' }, fields: [{ name: 'kind', label: 'Kind' }], list: ['missing'] },
            { name: 'files', table: 'draft_file', label: { single: 'File', plural: 'Files' }, fields: [{ name: 'path', label: 'Path' }] },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources.map((r) => r.name).slice(-1)).toEqual(['files']);
    expect(errors).toHaveBeenCalledTimes(2);
    expect(String(errors.mock.calls[1][0])).toContain('missing is not one of its fields');
    errors.mockRestore();
  });

  it('offers no people screens to a stand that says so', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          people: false,
          resources: [
            { name: 'files', table: 'draft_file', label: { single: 'File', plural: 'Files' }, fields: [{ name: 'path', label: 'Path' }] },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources.map((r) => r.name)).toEqual(['files']);
  });

  it('reads a record by a surrogate id that is not the primary key', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          people: false,
          resources: [
            {
              name: 'files',
              table: 'draft_file',
              idType: 'uuid',
              byPk: false,
              label: { single: 'File', plural: 'Files' },
              fields: [{ name: 'path', label: 'Path' }],
            },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources[0].mapping.byPkRoot).toBe(false);
  });

  it('points a column at an earlier resource, and refuses one that points ahead', () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    const org = {
      name: 'organizations',
      table: 'organization',
      label: { single: 'Organization', plural: 'Organizations' },
      fields: [{ name: 'name', label: 'Name' }],
    };
    const releases = {
      name: 'releases',
      table: 'release',
      label: { single: 'Release', plural: 'Releases' },
      operations: { create: false as const, edit: false as const, delete: false as const },
      fields: [{ name: 'organization_id', label: 'Organization', to: 'organizations' }],
    };
    const [ahead] = standsFromEnv(JSON.stringify([{ role: 'member', people: false, resources: [releases, org] }]), DEFAULTS);
    expect(ahead.resources.map((r) => r.name)).toEqual(['organizations']);
    expect(String(errors.mock.calls[0][0])).toContain('points at organizations, which is not declared before it');
    const [ordered] = standsFromEnv(JSON.stringify([{ role: 'member', people: false, resources: [org, releases] }]), DEFAULTS);
    expect(ordered.resources.map((r) => r.name)).toEqual(['organizations', 'releases']);
    // What the role may not do is not offered: no New, Edit or Delete.
    expect(declaredDefinitionOptions(releases).operations).toEqual({ create: false, edit: false, delete: false });
    // A known set of values is put into words.
    const audit = declaredDefinitionOptions({
      name: 'audit',
      table: 'audit_event',
      label: { single: 'Event', plural: 'Audit log' },
      fields: [{ name: 'action', label: 'What', options: { release_published: 'Published a release' } }],
    });
    const built = audit.fields({ string: (options: unknown) => options }) as Record<string, { meta?: unknown }>;
    expect(built.action.meta).toEqual({ options: { release_published: 'Published a release' } });
    // An address outside the panel is a string marked as a link, and read
    // back as one.
    const changes = declaredDefinitionOptions({
      name: 'plan_changes',
      table: 'plan_change',
      label: { single: 'Plan change', plural: 'Plan changes' },
      fields: [{ name: 'checkout_url', label: 'Pay at', kind: 'link', readonly: true }],
    });
    const drawn = changes.fields({ string: (options: unknown) => ({ kind: 'string', ...(options as object) }) }) as Record<
      string,
      { meta?: unknown }
    >;
    expect(drawn.checkout_url.meta).toEqual({ kind: 'link' });
    expect(fieldMeta('checkout_url', drawn.checkout_url as never).kind).toBe('link');
    // A value that is written and never read back (a secret's value, a
    // database's address): typed in the form as a password, never queried.
    const secrets = declaredResource({
      name: 'secrets',
      table: 'org_secret',
      label: { single: 'Secret', plural: 'Secrets' },
      fields: [
        { name: 'name', label: 'Name', required: true },
        { name: 'value', label: 'Value', required: true, writeOnly: true },
      ],
    });
    expect(secrets.mapping.selectFields).not.toContain('value');
    expect(secrets.mapping.updatableFields).toContain('value');
    const secretFields = declaredDefinitionOptions({
      name: 'secrets',
      table: 'org_secret',
      label: { single: 'Secret', plural: 'Secrets' },
      fields: [{ name: 'value', label: 'Value', writeOnly: true }],
    }).fields({ string: (options: unknown) => ({ kind: 'string', ...(options as object) }) }) as Record<string, unknown>;
    const value = fieldMeta('value', secretFields.value as never);
    expect(value.kind).toBe('secret');
    expect(value.writeOnly).toBe(true);
    // A status badge says its value in the field's declared words, as the
    // field's cell does, and so do the list's status filters.
    const tracked = declaredResource({
      name: 'plan_changes',
      table: 'plan_change',
      label: { single: 'Plan change', plural: 'Plan changes' },
      fields: [{ name: 'status', label: 'Status', options: { awaiting_payment: 'Awaiting payment' } }],
      status: { field: 'status', label: 'Status', tones: { awaiting_payment: 'waiting', paid: 'positive' } },
    });
    expect(tracked.presentation?.status?.of({ status: 'awaiting_payment' })).toEqual({ label: 'Awaiting payment', tone: 'waiting' });
    expect(tracked.presentation?.status?.of({ status: 'paid' })).toEqual({ label: 'paid', tone: 'positive' });
    expect(tracked.presentation?.status?.options?.map((option) => option.label)).toEqual(['Awaiting payment', 'paid']);
    errors.mockRestore();
  });

  it('draws a column pointing at the people resource as a person', () => {
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          people: false,
          resources: [
            {
              name: 'people',
              table: 'donat_auth_user',
              idField: 'user_id',
              idType: 'String',
              displayField: 'user_alias',
              people: { subtitle: 'user_email' },
              label: { single: 'Person', plural: 'People' },
              fields: [
                { name: 'user_alias', label: 'Name' },
                { name: 'user_email', label: 'Email', kind: 'email' },
              ],
            },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources[0].presentation).toMatchObject({ subjects: true, avatar: true, subtitle: 'user_email' });
    expect(stand.resources[0].presentation?.related).toBeUndefined();
    // The key arrives as `id` too, so a relation to a person resolves to the row.
    expect(stand.resources[0].mapping.selectFields.slice(0, 2)).toEqual(['id: user_id', 'user_id']);
  });

  it('refuses a write-only field anywhere a value is read back', () => {
    const base = {
      name: 'connections',
      table: 'database_connection',
      label: { single: 'Connection', plural: 'Connections' },
      fields: [
        { name: 'name', label: 'Name' },
        { name: 'url', label: 'Address', writeOnly: true },
      ],
    };
    expect(declaredResourceProblem(base)).toBeNull();
    // Sorting by the key, which is not one of the declared fields, is fine:
    // a key is always read.
    expect(
      declaredResourceProblem({
        name: 'plans',
        table: 'plan',
        label: { single: 'Plan', plural: 'Plans' },
        idField: 'code',
        idType: 'String',
        defaultSort: { field: 'code', direction: 'asc' },
        fields: [{ name: 'label', label: 'Plan' }],
      }),
    ).toBeNull();
    // Any column may order the list, declared or not; never a write-only one.
    expect(declaredResourceProblem({ ...base, defaultSort: { field: 'created_at', direction: 'desc' } })).toBeNull();
    expect(declaredResourceProblem({ ...base, defaultSort: { field: 'url', direction: 'asc' } })).toContain(
      'url is written and never read',
    );
    // The key is not a column to show unless declared as one.
    expect(declaredResourceProblem({ ...base, list: ['id'] })).toContain('id is not one of its fields');
    // An action cannot read what is never fetched.
    expect(
      declaredResourceProblem({
        ...base,
        actions: [
          {
            name: 'test',
            label: 'Test',
            mutation: 'mutation ($u: String!) { test(u: $u) { ok } }',
            variables: { u: { field: 'url' } },
            confirm: { title: 't', description: 'd' },
            done: 'ok',
          },
        ],
      }),
    ).toContain('url is written and never read');
    // With no list declared, the first columns skip a write-only field.
    const first = declaredDefinitionOptions({
      ...base,
      fields: [{ name: 'url', label: 'Address', writeOnly: true as const }, { name: 'name', label: 'Name' }],
    }) as unknown as { views: { list: { columns: string[] } } };
    expect(first.views.list.columns).toEqual(['name']);
    // A write-only field is a password input whatever kind it was given.
    const numberSecret = declaredDefinitionOptions({
      name: 'pins',
      table: 'pin',
      label: { single: 'Pin', plural: 'Pins' },
      fields: [{ name: 'pin', label: 'PIN', kind: 'number', writeOnly: true }],
    }).fields({ string: (o: unknown) => ({ kind: 'string', ...(o as object) }), number: (o: unknown) => ({ kind: 'number', ...(o as object) }) }) as Record<string, unknown>;
    expect(fieldMeta('pin', numberSecret.pin as never).writeOnly).toBe(true);
    expect(declaredResourceProblem({ ...base, list: ['name', 'url'] })).toContain('url is written and never read');
    expect(declaredResourceProblem({ ...base, displayField: 'url' })).toContain('url is written and never read');
    expect(
      declaredResourceProblem({ ...base, highlights: ['url'] }),
    ).toContain('url is written and never read');
  });

  it('refuses a name taken twice, a name the people screens hold, a column that is not one, and a prototype key', () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    const files = { name: 'files', table: 'draft_file', label: { single: 'File', plural: 'Files' }, fields: [{ name: 'path', label: 'Path' }] };
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          resources: [
            files,
            files,
            { ...files, name: 'users' },
            { ...files, name: 'odd', fields: [{ name: 'path } evil', label: 'Path' }] },
            {
              ...files,
              name: 'jobs',
              status: { field: 'path', label: 'Status', tones: { done: 'positive' } },
            },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources.map((r) => r.name)).toEqual(['users', 'invitations', 'journal', 'keys', 'files', 'jobs']);
    const messages = errors.mock.calls.map((call) => String(call[0]));
    expect(messages.filter((m) => m.includes('declared twice'))).toHaveLength(2);
    expect(messages.some((m) => m.includes('is not a column name'))).toBe(true);
    const jobs = stand.resources.at(-1)!;
    expect(jobs.presentation!.status!.of({ path: '__proto__' })).toEqual({ label: '__proto__', tone: 'neutral' });
    errors.mockRestore();
  });

  it('runs a declared command with the record as variables, never as text', () => {
    const remove: DeclaredAction = {
      name: 'delete',
      label: 'Delete organization',
      mutation: 'mutation ($id: uuid!, $slug: String!, $rid: uuid!) { delete_organization(organization_id: $id, confirm_slug: $slug, request_id: $rid) { status } }',
      variables: { id: { field: 'id' }, slug: { field: 'slug' }, rid: { fresh: 'uuid' }, keep: { literal: true } },
      confirm: { title: 'Delete?', description: 'It goes.' },
      typeField: 'slug',
      destructive: true,
      done: 'Deletion asked for',
      when: { field: 'status', in: ['serving'] },
    };
    const variables = actionVariables(remove, { id: 'o-1', slug: 'acme"}) { x }', status: 'serving' });
    expect(variables).toMatchObject({ id: 'o-1', slug: 'acme"}) { x }', keep: true });
    expect(String(variables.rid)).toMatch(/^[0-9a-f-]{36}$/);
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    const org = {
      name: 'organizations',
      table: 'organization',
      label: { single: 'Organization', plural: 'Organizations' },
      fields: [{ name: 'slug', label: 'Address' }, { name: 'status', label: 'Status' }],
    };
    const [stand] = standsFromEnv(
      JSON.stringify([
        {
          role: 'member',
          people: false,
          resources: [
            { ...org, actions: [remove] },
            { ...org, name: 'bad', actions: [{ ...remove, mutation: 'query { x }' }] },
            { ...org, name: 'worse', actions: [{ ...remove, typeField: 'nope' }] },
          ],
        },
      ]),
      DEFAULTS,
    );
    expect(stand.resources.map((r) => r.name)).toEqual(['organizations']);
    const messages = errors.mock.calls.map((call) => String(call[0]));
    expect(messages.some((m) => m.includes('is not a mutation'))).toBe(true);
    expect(messages.some((m) => m.includes('reads nope'))).toBe(true);
    expect(typeof declaredDefinitionOptions({ ...org, actions: [remove] }).actions).toBe('function');
    errors.mockRestore();
  });
});
