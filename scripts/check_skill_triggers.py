#!/usr/bin/env python3
"""A connector trigger a skill shows is one the engine declares.

    check_skill_triggers.py [--repo <repo-root>]
    check_skill_triggers.py --self-test

A skill's example is copied by the agent that reads it. One that waits on a
trigger no connector module declares (`payment_intent_succeeded`, once, in
donat-automation) becomes metadata the engine refuses at boot, after the
agent has already told somebody it is done. So every `trigger:` key in a
skill under `plugins/donat/skills` must name a trigger a module under
`crates/server/src/connectors` declares as a `*_TRIGGER: &str` constant.
"""
import argparse
import re
import sys
import tempfile
from pathlib import Path

DECLARED = re.compile(r'_TRIGGER:\s*&str\s*=\s*"([^"]+)"')
SHOWN = re.compile(r"^\s*-?\s*trigger:\s*['\"]?([^\s'\"#]+)")


def declared_triggers(repo: Path) -> set[str]:
    found: set[str] = set()
    for source in sorted((repo / "crates/server/src/connectors").rglob("*.rs")):
        found.update(DECLARED.findall(source.read_text(encoding="utf-8")))
    return found


def problems(repo: Path) -> list[str]:
    known = declared_triggers(repo)
    out = []
    if not known:
        out.append("no connector module declares a trigger; the declarations moved and this check reads nothing")
    for skill in sorted((repo / "plugins/donat/skills").rglob("*.md")):
        for number, line in enumerate(skill.read_text(encoding="utf-8").splitlines(), 1):
            match = SHOWN.match(line)
            if match and match.group(1) not in known:
                out.append(
                    f"{skill.relative_to(repo)}:{number}: trigger `{match.group(1)}` is not one a connector "
                    f"declares ({', '.join(sorted(known)) or 'none'})"
                )
    return out


def self_test() -> None:
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp)
        (repo / "crates/server/src/connectors").mkdir(parents=True)
        (repo / "crates/server/src/connectors/stripe.rs").write_text(
            'pub const COMPLETED_WEBHOOK_TRIGGER: &str = "checkout.session.completed";\n'
        )
        skill = repo / "plugins/donat/skills/x/SKILL.md"
        skill.parent.mkdir(parents=True)
        skill.write_text("```yaml\n  webhook:\n    trigger: checkout.session.completed\n```\n")
        assert problems(repo) == [], problems(repo)
        skill.write_text("```yaml\n  webhook:\n    trigger: payment_intent_succeeded\n```\n")
        found = problems(repo)
        assert len(found) == 1 and "payment_intent_succeeded" in found[0], found
    print("check_skill_triggers: self-test passed")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parent.parent)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return 0
    found = problems(args.repo)
    for problem in found:
        print(problem, file=sys.stderr)
    if found:
        print(f"\n{len(found)} skill example(s) name a trigger the engine does not declare", file=sys.stderr)
        return 1
    print("skill triggers: every trigger a skill shows is one a connector declares")
    return 0


if __name__ == "__main__":
    sys.exit(main())
