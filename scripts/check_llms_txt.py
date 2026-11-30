#!/usr/bin/env python3
"""`llms.txt`, the index of donat for a language model, kept equal to the skills.

Usage:
    check_llms_txt.py            refuse a llms.txt that differs from what the
                                 skills say now
    check_llms_txt.py --write    write llms.txt (and, with --full <file>,
                                 llms-full.txt: the page plus every skill)
    check_llms_txt.py --self-test

`llms.txt` (llmstxt.org) is an index: what donat is and where its
documentation is. It tells a model nothing to do; the instruction an assistant
follows when a person asks it to build on donat is `onboarding.md`, which the
index links and the panel's prompts name. The documentation is the builder
plugin's skills, so the index lists them from their own front matter; a skill added, renamed or
re-described without the page changing is refused here, because an assistant
would then be sent to a skill that is not there or miss one that is.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
SKILLS = REPO / "plugins" / "donat" / "skills"
PAGE = REPO / "llms.txt"
ONBOARDING = REPO / "onboarding.md"
RAW = "https://raw.githubusercontent.com/donatlabs/donat/main"
TREE = "https://github.com/donatlabs/donat/tree/main"

HEADER = """\
# donat

> donat is an open-source engine that turns declarations into a working
> business application: tables, per-role permissions, rules, commands, durable
> processes, integrations, and the GraphQL, REST and MCP surfaces over them.
> Everything is SQL migrations and YAML files. Nobody writes application code.

Its documentation is a set of skills, one per kind of declaration, listed
below. An assistant asked to build or change an application on donat starts
with the onboarding instruction.

## Start

- [Onboarding instruction](""" + RAW + """/onboarding.md): how an assistant
  builds on donat with a person: the work, the checks, an existing database,
  the rules

## Sources

- [Repository](https://github.com/donatlabs/donat): source code, issues and
  releases
- [Petshop](""" + TREE + """/examples/petshop): a whole store built only from
  declarations, tests included
- [Petshop over MCP](""" + TREE + """/examples/petshop-mcp): the same store
  served to assistants
- [Everything in one file](https://donatlabs.github.io/donat/llms-full.txt):
  this page, the onboarding instruction and every skill

## Skills
"""


def front_matter(path: Path) -> dict[str, str]:
    """The `name` and `description` a skill's front matter gives."""
    text = path.read_text(encoding="utf-8")
    match = re.match(r"^---\n(.*?)\n---\n", text, re.S)
    if not match:
        raise ValueError(f"{path}: no front matter")
    fields: dict[str, str] = {}
    for line in match.group(1).splitlines():
        key, sep, value = line.partition(":")
        if sep and not line.startswith(" ") and key in ("name", "description"):
            fields[key] = value.strip()
    if "name" not in fields or "description" not in fields:
        raise ValueError(f"{path}: front matter needs name and description")
    return fields


def skills(root: Path = SKILLS) -> list[tuple[str, str, Path]]:
    found = []
    for path in sorted(root.glob("*/SKILL.md")):
        fields = front_matter(path)
        found.append((fields["name"], fields["description"], path))
    return found


def render(root: Path = SKILLS, repo: Path = REPO) -> str:
    lines = [HEADER]
    for name, description, path in skills(root):
        relative = path.relative_to(repo).as_posix()
        lines.append(f"- [{name}]({RAW}/{relative}): {description}")
    return "\n".join(lines) + "\n"


def render_full(root: Path = SKILLS, repo: Path = REPO) -> str:
    parts = [render(root, repo)]
    onboarding = repo / "onboarding.md"
    if onboarding.exists():
        parts.append(f"\n---\n\n<!-- onboarding.md -->\n\n{onboarding.read_text(encoding='utf-8')}")
    for name, _, path in skills(root):
        body = path.read_text(encoding="utf-8")
        parts.append(f"\n---\n\n<!-- skill: {name} ({path.relative_to(repo).as_posix()}) -->\n\n{body}")
    return "".join(parts)


def self_test() -> None:
    import tempfile

    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp)
        root = repo / "plugins" / "donat" / "skills"
        (root / "b-skill").mkdir(parents=True)
        (root / "a-skill").mkdir(parents=True)
        (root / "b-skill" / "SKILL.md").write_text("---\nname: b-skill\ndescription: Use for B.\n---\n# B\n")
        (root / "a-skill" / "SKILL.md").write_text("---\nname: a-skill\ndescription: Use for A.\n---\n# A\n")
        page = render(root, repo)
        assert page.startswith("# donat\n"), page[:40]
        a = page.index(f"- [a-skill]({RAW}/plugins/donat/skills/a-skill/SKILL.md): Use for A.")
        b = page.index("- [b-skill]")
        assert a < b, "skills are listed in name order"
        full = render_full(root, repo)
        assert "# A\n" in full and "# B\n" in full, "the full page carries every skill's body"
        (root / "c-skill").mkdir()
        (root / "c-skill" / "SKILL.md").write_text("# no front matter\n")
        try:
            render(root, repo)
        except ValueError as error:
            assert "no front matter" in str(error)
        else:
            raise AssertionError("a skill without front matter must be refused")
    print("self-test ok")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--write", action="store_true")
    parser.add_argument("--full", type=Path)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    page = render()
    if args.write:
        PAGE.write_text(page, encoding="utf-8")
        print(f"wrote {PAGE.relative_to(REPO)}")
        if args.full:
            args.full.write_text(render_full(), encoding="utf-8")
            print(f"wrote {args.full}")
        return 0
    if not ONBOARDING.exists():
        print("onboarding.md is missing: llms.txt sends assistants to it", file=sys.stderr)
        return 1
    current = PAGE.read_text(encoding="utf-8") if PAGE.exists() else ""
    if current != page:
        print(
            "llms.txt differs from the skills it lists: run "
            "`python3 scripts/check_llms_txt.py --write` and commit the result",
            file=sys.stderr,
        )
        return 1
    print("llms.txt lists every skill as it is")
    return 0


if __name__ == "__main__":
    sys.exit(main())
