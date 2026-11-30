#!/usr/bin/env python3
"""The page an assistant reads first: `llms.txt`, kept equal to the skills.

Usage:
    check_llms_txt.py            refuse a llms.txt that differs from what the
                                 skills say now
    check_llms_txt.py --write    write llms.txt (and, with --full <file>,
                                 llms-full.txt: the page plus every skill)
    check_llms_txt.py --self-test

A person who has never heard of donat pastes one sentence into the assistant
they already use — ChatGPT, Claude, Gemini — with a link to this page. The
page has to tell that assistant everything it needs to start: what donat is,
how the work is done, where the sources and the documentation are, and how a
result is checked. The documentation is the builder plugin's skills, so the
page lists them from their own front matter; a skill added, renamed or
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
RAW = "https://raw.githubusercontent.com/donatlabs/donat/main"
TREE = "https://github.com/donatlabs/donat/tree/main"

HEADER = """\
# donat

> donat is an open-source engine that turns declarations into a working
> business application: tables, per-role permissions, rules, commands, durable
> processes, integrations, and the GraphQL, REST and MCP surfaces over them.
> Everything is SQL migrations and YAML files. Nobody writes application code.

You are helping someone build or change an application on donat. They know
their business; you write the declarations. Read this page first, then the
skills it lists before you write anything they cover.

## How the work is done

1. Fix what "done" means in one sentence with the person, in their words.
2. Write the declarations: a SQL migration for the schema
   (`migrations/V<timestamp>__<name>.sql`), a YAML file per table under
   `metadata/databases/default/tables/` with its per-role permissions, and a
   `*_test.yaml` beside every file that grants a role something, proving both
   what the role may do and what it is refused.
3. Check them with the engine, never by reading them yourself:
   - `donat migrate --migrations-dir migrations` applies the schema;
   - `donat validate --metadata-dir metadata` refuses anything inconsistent
     with the database, with a message that names the file and the fix;
   - `donat test --app-dir .` runs every `*_test.yaml` against a fresh stand.
   Fix what they say and run them again until all three pass.
4. Show the person what changed in their words: who can now see or do what.

If you cannot run commands yourself (a chat with no terminal), give the
person each file in full with its path, then the exact commands above, and
ask them to paste the output back. Never say a declaration works until the
engine has said so.

## An existing database

Do not retype its tables. Declare it as a source of its own, with its address
from an environment variable and a tables file, then run
`donat introspect --metadata-dir metadata --source <name> --summary <name>.json`.
That writes one file per table, with relationships from the foreign keys and
no permissions. Read the summary, tell the person what is there, and propose
what each role may see before writing any permission. Never write a migration
for a database the company already runs. Never ask for a password in the
chat: the address goes in an environment variable on their machine or in
their deployment's secrets.

## Rules that are never broken

- No application code: no scripts, services, triggers written by hand, or
  client-side checks. If something cannot be declared, say so.
- No admin role and no bypass: every read and write goes through a role's
  explicit permission. A role comes only from a verified sign-in.
- A table is invisible to every role until a permission grants it, and every
  grant has a test beside it that proves the refusal too.
- A value rule goes where it binds everyone (a database constraint) or one
  role (a validator), never in the client.

## Sources and documentation

- Source code, issues and releases: https://github.com/donatlabs/donat
- A whole store built this way, tests included, with no code:
  """ + TREE + """/examples/petshop
- The same store served to assistants over MCP:
  """ + TREE + """/examples/petshop-mcp
- Run the engine: the container image `ghcr.io/donatlabs/donat` (its
  entrypoint is `donat`, so `docker run ghcr.io/donatlabs/donat validate …`
  works too), or `make up` in a checkout for a local stand with sign-in and
  the panel. Releases: https://github.com/donatlabs/donat/releases
- Every skill below in one file: https://donatlabs.github.io/donat/llms-full.txt
- In Claude Code, the same skills install as a plugin:
  `/plugin marketplace add donatlabs/donat` then `/plugin install donat@donat`.

## Skills

Read the one that matches the task before writing. Start with
`using-donat` and `donat-app-architecture`.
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
