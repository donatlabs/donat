import { defineConfig } from '@playwright/test';

/**
 * End-to-end tests, against a stack that is already running.
 *
 * They drive a real browser through the real panel and the real engine —
 * which is the only place several of these behaviours exist at all: a session
 * cookie is `HttpOnly`, an invitation is a row whose id is a link, and a
 * blocked person is signed out by the engine checking their session against
 * their row.
 *
 * The stack is not started here. The repository's own `docker-compose.yml` is
 * several containers and a database migration; standing it up inside a test
 * run would make a failure mean two different things. Start it first, the way
 * the conformance harness expects a Postgres:
 *
 *   make env && docker compose up -d --build
 *   cd apps/ui && npm run e2e
 *
 * It has to be an engine with its own login on and password sign-in offered,
 * whose metadata tracks `donat.auth_user` and `donat.auth_invitation` for the
 * operator's role — which is what that stack is.
 *
 * `PANEL_URL` points somewhere else. The operator's password comes from the
 * repository's `.env`, which is the file that stack was started from;
 * `PANEL_PASSWORD` overrides it.
 */
export default defineConfig({
  testDir: './e2e',
  // Every test signs in, some of them as three different people, and the
  // engine spends real time on each password by design. One case also waits
  // out the few seconds the engine remembers a session's standing for.
  timeout: 120_000,
  expect: { timeout: 15_000 },
  // These share one deployment's people, and the engine counts failed
  // sign-ins per address; running them at once would have them trip each
  // other's throttle and delete each other's fixtures.
  workers: 1,
  fullyParallel: false,
  reporter: process.env.CI ? 'list' : [['list']],
  use: {
    baseURL: process.env.PANEL_URL ?? 'http://localhost:5180',
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
});
