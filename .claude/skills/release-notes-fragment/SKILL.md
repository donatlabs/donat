---
name: release-notes-fragment
description: Use when opening or updating a pull request in this repository that changes what somebody running or using donat sees — every such change adds one release-notes fragment in .changes/unreleased/, and this says how to write it and how a release turns fragments into notes.
---

# Release-notes fragment

A release's notes are assembled from fragments its pull requests carried, by
`scripts/release_notes.py`. Nobody writes notes at release time. So the
fragment *is* the release note: write it now, for the person who will read it
before upgrading — an operator running the engine or an analyst whose agent
uses it. Not for the engine's developers.

## When

The change gate (`make gate`, CI job `change-gate`) asks for one whenever a
pull request touches `crates/` (except the conformance harness and tests),
`plugins/donat/`, `apps/ui/src/`, `sdk/`, `deploy/` or the `Dockerfile`. A
change nobody outside the repository can notice — a refactor, a test, CI —
says why in the description instead: `gate:changelog <reason>`. A pure
refactor that only moves code is the honest case for that line; a behaviour
change "too small to mention" is not.

One pull request, one new file. Never edit another pull request's pending
fragment: the gate looks for a file this branch *added*.

## The file

`.changes/unreleased/<lowercase-slug>.yaml`:

```yaml
kind: fixed        # breaking | security | added | changed | fixed | internal
area: mcp          # engine | mcp | auth | processes | connectors | storage |
                   # panel | cli | testkit | skills | deploy | sdk
body: >
  What the reader sees now, and what they saw before when it was wrong.
upgrade: >         # only when the person upgrading must do something
  Run `donat migrate` before the new version starts.
env:               # only when an environment variable is added/removed/...
  - { name: DONAT_EXAMPLE, change: added, note: Optional; 30 when unset. }
```

`python3 scripts/release_notes.py check` refuses what a release could not
render: an unknown field, kind or area, an empty body, a `breaking` change
without `upgrade`.

## Choosing `kind`

The first question: **does a person have to do something for the upgrade to
work?** Then it is `breaking`, and `upgrade` says what — a renamed key, a
removed variable, a migration with downtime, a default that changed meaning.
Otherwise:

| kind | When |
|---|---|
| `security` | a hole closed; say what was exposed, not how to exploit it |
| `added` | something new can be declared, called or run |
| `changed` | the same thing behaves differently, compatibly |
| `fixed` | it did the wrong thing and now does what it promised |
| `internal` | worth accounting for in a release, invisible to users |

`upgrade` is allowed on any kind: a fix that needs a one-time step still says
so.

## Writing `body`

- **The reader's words, not the code's.** "`/mcp` answers through a reverse
  proxy" — not "removed `forwarded_header_refusal` from `mcp.rs`". Name the
  declaration (`mcp.yaml` `mcp_only_roles`), the command (`donat auth key
  --if-missing`) or the screen they will touch, never a Rust function.
- **Before and after, when it was wrong.** Quote the error they used to see
  ("forbidden MCP forwarded header") — that is what they will search for.
- **What it means for them.** "A second engine instance just for agents is no
  longer needed" is the sentence that makes an operator act.
- **No pull request numbers, no "this PR", no "we".** The release lists the
  pull requests itself.
- English, like the rest of the repository; YAML `>` folds the lines.

## At release time

The version-bump commit (the one that sets the plugin manifests and the
chart's `appVersion`) also runs:

```sh
python3 scripts/release_notes.py render <version>    # e.g. 0.13.0, no leading v
```

It writes `.changes/<version>.md`, puts that section at the top of
`CHANGELOG.md` and deletes the fragments. `cut-release.yml` refuses a version
with no `.changes/<version>.md`; the release workflow publishes that file,
plus `.github/release-notes/install.md` and the image verification section, as
the GitHub release's text. `render --dry-run` prints the section without
touching anything — read it before the release commit.
