---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# A skill is a reviewed file, served to the roles it names, and every tool it names is theirs

## Context

Rules say what is true, and tools say what can be done. Nothing said how a
piece of work is done with those tools: "selling a pet", "processing a
return". MCP's Skills extension (`io.modelcontextprotocol/skills`, SEP-2640,
Final) serves Agent Skills over MCP. Its own fallback is "ordinary
resources", which tools-only clients do not read, and it needs revision
2026-07-28 ([[decisions/026-mcp-is-served-in-two-eras-and-a-request-says-which]]).

## Decision

**A skill is a directory.** It lives at `knowledge/skills/<name>/`, with a
`SKILL.md` whose front matter is pure Agent Skills. Its roles and tools are
named in `metadata.donat-roles` and `metadata.donat-tools`, so the file stays
valid for any Agent Skills tool and is served verbatim, digests over the
stored bytes.

**It loads under the knowledge rules** of
[[decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]]:
refused, naming the file, never skipped.

**Every tool it names must be published to every role it names.** That covers
`donat-tools`, and every code span in its Markdown that is a tool the
deployment has. An engine tool is judged against the roles of its own
section. A role merely admitted through inheritance is served the skill only
when the same holds for it.

**It carries no code and no binary,** and no `allowed-tools`.

**Two ways to receive it.** Modern clients get skills through the extension
(`skills/list`, `skills/get`, `resources/list`, `resources/read`, cached
`private`), and `server/discover` declares the capability when any role is
served one. Every client gets them through two context tools, `list_skills`
and `read_skill_file`, listed only to a role served at least one skill. An
unknown skill and one the caller is not served are refused alike.

`scripts/check_app_tests.py` refuses an application whose skill has no test
in which a role it does not name is refused its `SKILL.md`.

## Alternatives

- **Roles as a top-level front-matter key:** breaks Agent Skills validation.
- **Roles in `mcp.yaml`:** a second place to read one requirement.
- **Skills as legacy resources:** a legacy host has no rule that makes a
  `skill://` resource a skill.
- **Scripts in skills:** the product writes no code, and the extension makes
  host-side execution an approval each user must give.
- **Prompts instead of skills:** no supporting files, no digests.

## Consequences

- The role names in `donat-roles` are visible to every role served the skill.
- The engine owns two more tool names: no published tool may take them.
- A redeploy changes digests, so hosts that bound an approval to the old set
  ask again. The extension intends that.
