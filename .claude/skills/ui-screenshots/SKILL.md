---
name: ui-screenshots
description: Use when finishing any change to the panel (apps/ui) or when asked to show the screens — hand the work over as screenshots of every screen, light and dark and phone, taken from a running engine, reviewed by you first, published as one gallery page.
---

# Handing over UI work as screenshots

The person this panel is for does not read diffs. They judge a UI change by
looking at it, so a UI change is handed over as pictures of **every screen**,
not as a sentence saying it is done. A screen you did not photograph is a
screen nobody checked — the defects found this way (a button with no border,
a doubled rule, a stray separator, a table cut off on a phone) all passed
typecheck, vitest and Playwright.

## When

- Any change under `apps/ui` that a person would see, before you report it done.
- Whenever the user asks to see the screens ("покажи экраны", "скриншоты").

Not for engine-only changes.

## Steps

1. **Green first.** From `apps/ui`: `npx tsc --noEmit`, `npx vitest run`,
   `npm run build`. Pictures of a broken build prove nothing.

2. **A real stand, fresh data.** The engine binary must be current
   (`cargo build -p donat-server --bin donat` after engine changes). Then, from
   `apps/ui`:
   ```sh
   export PG_URL=postgresql://postgres:postgres@127.0.0.1:15442/postgres PG_CONTAINER=donat-mt-postgis
   bash e2e/stack.sh down; bash e2e/stack.sh up open agent
   ```
   `open` turns on registration, recovery and an SSO provider, so those
   screens exist; `agent` serves the MCP pet shop beside the default
   deployment (staff, a second member of staff and a manager), so the agent
   screens — Knowledge, Memory, Numbers, Approvals — have something to show.
   The engine serves `apps/ui/dist` — rebuild before shooting.
   **Another session on this machine may have a stand up.** `up` drops its
   database with (force) and `down` stops the engine its pid file names, so
   two sessions on the defaults stop each other's stands. Check first
   (`ps -eo args | grep 'donat serve'`); if one runs that is not yours, give
   yours its own `E2E_DATABASE=e2e_<you> E2E_PORT=<free port>` on `up` and
   `down`, and shoot with `BASE=http://localhost:<that port>`.
   Never mock the engine for these: the point is what a person would see.

3. **Shoot.** Into a new, empty directory in the scratchpad (never delete an
   old one with a variable in `rm`; make a new one):
   ```sh
   OUT=<scratchpad>/shots-<n> node ../../.claude/skills/ui-screenshots/scripts/shots.mjs
   ```
   It seeds rows through the screens, walks all screens in light and dark plus
   a phone width, and writes `manifest.json`. If it times out once, rerun on a
   fresh stand (`down`/`up`) before suspecting the UI. **A new screen or state
   means a new step and a new `SCREENS` entry in `shots.mjs`** — keep the
   walk complete.

4. **Look at them yourself before anyone else does.** Read the PNGs (start
   with a list, a record, a form with an error, the sign-in, one dark, the
   phone). Check against the design system ("Donat",
   `knowledgebase/platform/decisions/005-*`): spacing and alignment, doubled
   or missing borders, clipped or truncated text, controls that lost their
   style, contrast in dark, a page wider than a phone. Fix what you find —
   with a test or a rule in `src/design-system.test.ts` when it is a class of
   mistake — rebuild, and shoot again. Hand over only the final set.

5. **Publish one gallery.**
   ```sh
   python3 -I .claude/skills/ui-screenshots/scripts/gallery.py <shots dir> <scratchpad>/gallery-<n> \
     "<name of the change>" "<one line: what changed and how it was taken>" "vitest N ✓" "Playwright N/N ✓"
   ```
   Then publish `<gallery>/index.html` with the Artifact tool: `root` = the
   gallery dir, `files` = every `shots/*.png`, an `icon` on the first publish.
   The chips state only checks you actually ran, with their real numbers.

6. **Stop the stand** (`bash e2e/stack.sh down`) and report: the gallery link,
   what changed, what you fixed after looking, what you did not get to.

## Rules

- Every screen, both themes, plus the phone — not a highlight reel.
- Real engine, real rows, fresh database each run.
- You review before the user does; never send pictures you have not looked at.
- One gallery page, not forty images in the chat.
- Screenshots live in the scratchpad, never in the repository.
