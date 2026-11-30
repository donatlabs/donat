/**
 * The link somebody is sent to accept an invitation.
 *
 * A route of this panel (`pages/invitation.tsx`), on the origin the panel is
 * being used from — which is the origin the engine's session cookie belongs
 * to, so the person who follows it ends up signed in to the same place.
 */
export function invitationLink(id: string, origin: string = window.location.origin): string {
  return `${origin}/invitation/${encodeURIComponent(id)}`;
}

/**
 * The shape the engine holds an address to: something, an `@`, something with
 * a dot in it, and no spaces. Not a test that mail arrives there.
 */
export function looksLikeAnAddress(value: string): boolean {
  return /^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(value.trim());
}
