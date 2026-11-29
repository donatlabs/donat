/**
 * Build-time configuration (Vite inlines `VITE_*`).
 *
 * Nothing secret belongs here, and nothing secret is needed: the panel holds
 * no credential of any kind. It is authenticated by the engine's session
 * cookie, which the browser attaches and only the engine can read.
 */

const str = (value: string | undefined, fallback: string): string =>
  value === undefined || value === '' ? fallback : value;

/**
 * The engine's GraphQL endpoint. Relative by default, because the panel is
 * served from the engine's own origin (the engine serves it, or nginx proxies
 * `/v1/`, `/auth/` and `/sso/` — see `nginx.conf.template`). A session cookie
 * only comes back to the origin that set it, so this is not a deployment
 * detail: it is what makes the panel authenticated at all.
 */
export const GRAPHQL_URL = str(import.meta.env.VITE_DONAT_GRAPHQL_URL, '/v1/graphql');

/**
 * The role this panel runs as — and by default, whichever one the token says.
 *
 * Empty is the default, and it means "do not send `X-Donat-Role` at all". The
 * engine then reads the token's own default role, which is the ordinary way a
 * role is established here: the panel is a client like any other, and a client
 * does not normally tell the server who it is.
 *
 * Naming one is for the case the header exists for — an account holding
 * several roles, where the panel should act as a particular one. Two roles
 * against one endpoint are two stands, so that is a stand's setting as much as
 * a build's.
 *
 * Naming it grants nothing either way: this engine has no admin role, the
 * header only *selects* among the roles the token already granted, and what a
 * role may do is decided entirely by the per-role permissions in the
 * deployment's own metadata.
 *
 * The default used to be a literal, and it cost more than it looks. A panel
 * that asserts `support` needs a deployment whose operator holds `support`,
 * which needs somebody to grant it, which needs an account that can already
 * sign in — a circle the example broke with a one-shot container and a script.
 * Sending no header removes the circle rather than automating it.
 */
export const DONAT_ROLE = str(import.meta.env.VITE_DONAT_ROLE, '');

/**
 * Where the engine reports the caller back to itself, and where it ends a
 * session. Both are the engine's routes on this origin; everything else about
 * signing in is in `auth/login-api.ts`, which speaks to the routes beside
 * them.
 */
export const SESSION_PATH = str(import.meta.env.VITE_DONAT_SESSION_PATH, '/auth/session');
export const LOGOUT_PATH = str(import.meta.env.VITE_DONAT_LOGOUT_PATH, '/auth/logout');
