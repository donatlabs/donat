---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[platform]]"
---

# The builder plugin is one Agent Plugin, with native manifests beside it

## Context

`plugins/donat` holds the skills an agent reads before it declares a donat
application. It shipped as two client-specific packages over one `skills/`
tree: `.claude-plugin/plugin.json` and `.codex-plugin/plugin.json`. Agent
Plugins 1.0.0 (<https://agent-plugins.org/specification>, published; 1.1.0 is
a working draft) is a vendor-neutral format: `plugin.json` at the plugin root
with a closed schema, skills found at the fixed location `skills/`, and MCP
servers in `mcp.json`. The manifest cannot point anywhere else (§6.1). VS Code,
GitHub Copilot, Cursor, Codex, Google Antigravity and others read it
([[platform/research-roadmap-after-agent-features]], item 3).

Clients that read the format are strict where we were loose. A schema
violation in `plugin.json` rejects the whole plugin (§5.2). A skill whose
`SKILL.md` breaks the Agent Skills specification is skipped (§7.1). Six task
skills carried `argument-hint`, a Claude Code field that is not in that
specification. Two of them wrote it as `[ ... ]`, which YAML reads as a list.
Their `allowed-tools` was a YAML list where the specification wants a
space-separated string. The reference validator (`skills-ref`) and Anthropic's
own skill packaging refuse `argument-hint` outright. So a strict client would
have dropped `/donat:new-app` and the five other task skills without telling
anyone.

## Decision

`plugins/donat` is a valid Agent Plugin 1.0.0. The skills stay where they were,
because `skills/` is already the fixed location. The client-native manifests
stay beside `plugin.json`, because the clients that read them do not read
`plugin.json`. Claude Code reads only `.claude-plugin/plugin.json`. Gemini CLI
reads only `gemini-extension.json`, added here. Codex takes its presentation
settings (`interface`) from `.codex-plugin/plugin.json` whenever `plugin.json`
has no `extensions.com.openai`. So `plugin.json` has no `extensions`, and that
data has one copy, not two. Agent Plugins defines exactly one portable
manifest, and none of the native files changes the portable package. Each is
another client's view of the same directory.

The task skills keep their argument hint as `metadata.argument-hint`, the
specification's place for client data. Claude Code no longer shows the hint
during autocomplete. That loss is cosmetic. Losing six skills in every strict
client is not.

There is no `mcp.json`. The spec requires an absolute https URL (http only on
loopback) and forbids clients from expanding placeholders in it. It defines no
OAuth or credential fields. A builder plugin cannot know a deployment's
address, and any URL it shipped would point every install at a server that
install does not run. Connecting to a deployment's `/mcp` is the user's own
MCP configuration.

`scripts/check_agent_plugin.py`, run in CI, holds all of this. It validates
`plugin.json` against the published schema, vendored with its hash under
`scripts/vendor/agent-plugins/`. It checks every skill's front matter against
the Agent Skills specification, every skill directory a native manifest names,
`mcp.json` if one appears, and that the five manifests agree on name and
version. The release workflow checks the same five against the tag.

## Alternatives

| Option | Why Not |
|--------|---------|
| Replace the native manifests with `plugin.json` alone | Claude Code and Gemini CLI read only their own files and would lose the plugin; older Codex reads only `.codex-plugin` |
| Move Codex's `interface` into `extensions.com.openai` in `plugin.json` | Codex would then ignore `.codex-plugin/plugin.json` entirely, so either the overlay goes (and older Codex loses its settings) or two copies drift |
| Keep `argument-hint` at the top level | Strict clients and the reference validator skip the skill; the portable package would carry 20 of its 26 skills |
| Ship `mcp.json` with a placeholder or localhost URL | A placeholder is sent literally; a localhost URL makes every install try a server it does not run and report a failure |
| Validate with the `jsonschema` package | CI's other checks run on the runner's bare Python. The check implements the dozen keywords the vendored schemas use, refuses any other keyword, and cross-checks against `jsonschema` where it is installed |

## Consequences

One directory installs in every client on the spec's list, and in Claude Code
and Gemini CLI through their own manifests. A version bump now touches five
files. The check names each one that is left behind, and so does the release
workflow. The `agents/` reviewer and the `$ARGUMENTS` substitution stay Claude
Code features: Agent Plugins 1.0 has no agent component. A new spec release is
a new vendored directory and a new `$schema`, never an edit to the 1.0.0
files.
