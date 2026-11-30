import { describe, expect, it } from 'vitest';
import { exactly, inviteFailure, rolesOf } from './people';

describe('the roles an invitation offers', () => {
  it('are the roles people here have, most common first, each once', () => {
    expect(
      rolesOf([
        { user_role: 'staff' },
        { user_role: 'manager' },
        { user_role: 'staff' },
        { user_role: null },
        { user_role: '  ' },
        { user_role: 'auditor' },
      ]),
    ).toEqual([
      { role: 'staff', count: 2 },
      { role: 'auditor', count: 1 },
      { role: 'manager', count: 1 },
    ]);
  });
});

describe('a refused invitation, in words', () => {
  it('says the role may not invite when the engine does not offer the insert', () => {
    expect(inviteFailure("field 'insert_donat_auth_invitation_one' not found in type: 'mutation_root'")).toBe(
      'Your role may not invite people here.',
    );
  });

  it('does not blame the role for a field the engine does not know', () => {
    expect(inviteFailure("field 'user' not found in type: 'donat_auth_invitation_insert_input'")).toBe(
      "field 'user' not found in type: 'donat_auth_invitation_insert_input'",
    );
  });

  it('passes anything else on as the engine said it', () => {
    expect(inviteFailure('check constraint violated')).toBe('check constraint violated');
  });
});

describe('looking an address up before inviting it', () => {
  it('matches the address itself and nothing a wildcard would', () => {
    expect(exactly(' Ada_L%@Example.test ')).toBe('Ada\\_L\\%@Example.test');
    expect(exactly('back\\slash@example.test')).toBe('back\\\\slash@example.test');
  });
});
