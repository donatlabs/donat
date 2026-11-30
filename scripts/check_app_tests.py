#!/usr/bin/env python3
"""A table that grants a role something has a test beside it that proves the
refusal.

    check_app_tests.py <metadata-dir> [--baseline <file>]
    check_app_tests.py --self-test

For every `*.yaml` under `<metadata-dir>/databases/*/tables/` that declares a
permission (`select_permissions:`, `insert_permissions:`, ...), a sibling
`<name>_test.yaml` with at least one test case must exist. A permission is
only proven by the request it turns away, and a test that lives beside the
permission is the one a reviewer sees in the same diff.

The baseline file lists, one per line relative to the metadata dir, the tables
that had no test when this gate was introduced. It is a ratchet: a table in
the baseline may stay untested, a table outside it may not, and a baseline
entry that has gained a test must be removed — the gate fails while it is
still listed, so the list only ever shrinks.

Knowledge is held to the same rule, with no baseline. A metadata directory
that declares a rule or a worked example (`knowledge/rules/*.md`,
`knowledge/examples/*.md`) names the roles that may read each one, and
`knowledge/knowledge_test.yaml` beside them, with at least one test case, is
where a role that may not read one is shown not to get it.

So are cubes. A metadata directory whose `cubes.yaml` declares a cube names
the roles that may ask for its numbers, and `cubes_test.yaml` beside it, with
at least one test case, is where the wrong role is shown to get nothing.

So is what an agent stores, with no baseline. An `mcp.yaml` whose `context:`
section declares `store_query:` lets a role's agent keep a question with the
call that answered it, for the person it was stored for. `mcp_test.yaml`
beside it, with at least one test case, is where another person is shown not
to be handed that pair.

So is a call that waits for a person, with no baseline. An `mcp.yaml` that
declares `approval:` on a tool holds some of its calls for a decision, and
`mcp_test.yaml` beside it is where the person who asked is shown not to
decide their own call: it must hold a test case that calls `approve_call`.
A test file written for `store_query` does not excuse it.

So is the journal, with no baseline. An `mcp.yaml` that declares `journal:`
keeps every call and lets the roles it names read them, each its own calls or
everybody's, and `mcp_test.yaml` beside it is where a reader is shown what it
may read and nothing more: it must hold a test case that calls `list_calls`.

So are unanswered questions, with no baseline. An `mcp.yaml` whose `context:`
section declares `unanswered:` keeps the questions a role's agents could not
answer under the person who asked, and lets the roles it names read them;
`mcp_test.yaml` beside it must hold a test case that calls `list_unanswered`,
where a reader is shown what it may read and somebody else is refused.
"""

from __future__ import annotations

import argparse
import re
import sys
import tempfile
from pathlib import Path

PERMISSION_KEYS = re.compile(
    r"^\s*(select|insert|update|delete)_permissions:\s*$", re.MULTILINE
)
TEST_SUFFIX = "_test.yaml"
KNOWLEDGE_TEST = "knowledge/knowledge_test.yaml"
CUBES = "cubes.yaml"
CUBES_TEST = "cubes_test.yaml"
# An entry of the top-level list: a cube written in place, or an `!include`.
CUBE_ENTRY = re.compile(r"^-\s", re.MULTILINE)
MCP_FILE = "mcp.yaml"
MCP_TEST = "mcp_test.yaml"
# `store_query` as a mapping key, however the YAML writes it: on a line of its
# own, with its value on the same line in flow style (`store_query:
# {permissions: [staff]}`), inside a `context:` written in flow style, quoted,
# or with a comment after it. The scripts have no YAML parser to ask, so the
# pattern is the key's name — not part of a longer word — followed by a colon
# and then a space or the end of the line, read after comments are removed.
# A sentence that happens to hold `store_query: ` reads as the key too, and
# the cost of that is a test file the deployment should have anyway.
STORE_QUERY_KEY = re.compile(
    r"""(?<![\w.-])["']?store_query["']?[ \t]*:(?=[ \t]|$)""", re.MULTILINE
)
# `approval` as a mapping key, read the way `store_query` is. `approvals:`,
# the optional section that only names the subject variable, is another key.
APPROVAL_KEY = re.compile(
    r"""(?<![\w.-])["']?approval["']?[ \t]*:(?=[ \t]|$)""", re.MULTILINE
)
# The decision an approval test exercises, named as a tool in a test step.
APPROVE_CALL = re.compile(r"(?<![\w.-])approve_call(?![\w.-])")
# `journal` as a top-level key of `mcp.yaml`: at the start of a line, quoted or
# not, in block or flow style.
JOURNAL_KEY = re.compile(r"""^["']?journal["']?[ \t]*:(?=[ \t]|$)""", re.MULTILINE)
# The read a journal test exercises, named as a tool in a test step.
LIST_CALLS = re.compile(r"(?<![\w.-])list_calls(?![\w.-])")
# The top-level `context:` section of `mcp.yaml`, quoted or not, up to the
# next top-level key: where `unanswered` is declared.
CONTEXT_SECTION = re.compile(
    r"""^["']?context["']?[ \t]*:.*?(?=^[^\s#]|\Z)""", re.MULTILINE | re.DOTALL
)
# `unanswered` as a key inside that section, in block or flow style.
UNANSWERED_KEY = re.compile(r"""(?<![\w.-])["']?unanswered["']?[ \t]*:(?=[ \t]|$)""", re.MULTILINE)
# The read an unanswered-question test exercises, named as a tool in a step.
LIST_UNANSWERED = re.compile(r"(?<![\w.-])list_unanswered(?![\w.-])")


def tables_with_permissions(metadata_dir: Path) -> list[Path]:
    found = []
    for path in sorted(metadata_dir.glob("databases/*/tables/*.yaml")):
        if path.name.endswith(TEST_SUFFIX):
            continue
        if PERMISSION_KEYS.search(path.read_text(encoding="utf-8")):
            found.append(path)
    return found


def has_test_cases(test_file: Path) -> bool:
    # `tests:` followed by at least one `- name:` entry. The runner validates
    # the shape; this gate only asks whether something is there to run.
    text = test_file.read_text(encoding="utf-8")
    return re.search(r"^tests:\s*$", text, re.MULTILINE) is not None and (
        re.search(r"^\s*-\s*name:", text, re.MULTILINE) is not None
    )


def knowledge_files(metadata_dir: Path) -> list[Path]:
    return sorted(metadata_dir.glob("knowledge/rules/*.md")) + sorted(
        metadata_dir.glob("knowledge/examples/*.md")
    )


def declared_skills(metadata_dir: Path) -> list[str]:
    """Every skill under `knowledge/skills/`, by its directory name."""
    return sorted(path.parent.name for path in metadata_dir.glob("knowledge/skills/*/SKILL.md"))


def tests_a_skill_refusal(test_file: Path, skill: str) -> bool:
    """Whether a test case reads the skill's SKILL.md through read_skill_file
    and expects a refusal: the proof that a role it does not name is not
    served it."""
    if not (test_file.exists() and has_test_cases(test_file)):
        return False
    text = without_comments(test_file.read_text(encoding="utf-8"))
    uri = f"skill://{skill}/SKILL.md"
    for case in re.split(r"^\s*-\s*name:", text, flags=re.MULTILINE)[1:]:
        if "read_skill_file" in case and uri in case and re.search(r"isError:\s*true", case):
            return True
    return False


def declares_cubes(metadata_dir: Path) -> bool:
    path = metadata_dir / CUBES
    return path.exists() and CUBE_ENTRY.search(path.read_text(encoding="utf-8")) is not None


def without_comments(text: str) -> str:
    """The YAML without its comments: a `#` that opens a line or follows
    white space, outside a quoted string, and everything after it."""
    lines = []
    for line in text.splitlines():
        quote = None
        for index, ch in enumerate(line):
            if quote is not None:
                if ch == quote:
                    quote = None
            elif ch in "'\"":
                quote = ch
            elif ch == "#" and (index == 0 or line[index - 1] in " \t"):
                line = line[:index]
                break
        lines.append(line)
    return "\n".join(lines)


def declares_store_query(metadata_dir: Path) -> bool:
    mcp = metadata_dir / MCP_FILE
    return mcp.exists() and (
        STORE_QUERY_KEY.search(without_comments(mcp.read_text(encoding="utf-8")))
        is not None
    )


def declares_approval(metadata_dir: Path) -> bool:
    mcp = metadata_dir / MCP_FILE
    return mcp.exists() and (
        APPROVAL_KEY.search(without_comments(mcp.read_text(encoding="utf-8")))
        is not None
    )


def declares_journal(metadata_dir: Path) -> bool:
    mcp = metadata_dir / MCP_FILE
    return mcp.exists() and (
        JOURNAL_KEY.search(without_comments(mcp.read_text(encoding="utf-8")))
        is not None
    )


def tests_the_journal(test_file: Path) -> bool:
    return (
        test_file.exists()
        and has_test_cases(test_file)
        and LIST_CALLS.search(without_comments(test_file.read_text(encoding="utf-8")))
        is not None
    )


def declares_unanswered(metadata_dir: Path) -> bool:
    mcp = metadata_dir / MCP_FILE
    if not mcp.exists():
        return False
    section = CONTEXT_SECTION.search(without_comments(mcp.read_text(encoding="utf-8")))
    return section is not None and UNANSWERED_KEY.search(section.group(0)) is not None


def tests_unanswered(test_file: Path) -> bool:
    return (
        test_file.exists()
        and has_test_cases(test_file)
        and LIST_UNANSWERED.search(
            without_comments(test_file.read_text(encoding="utf-8"))
        )
        is not None
    )


def tests_a_decision(test_file: Path) -> bool:
    return (
        test_file.exists()
        and has_test_cases(test_file)
        and APPROVE_CALL.search(without_comments(test_file.read_text(encoding="utf-8")))
        is not None
    )


def load_baseline(path: Path | None) -> set[str]:
    if path is None or not path.exists():
        return set()
    return {
        line.strip()
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    }


def check(metadata_dir: Path, baseline_path: Path | None) -> list[str]:
    baseline = load_baseline(baseline_path)
    problems = []
    seen = set()
    for table in tables_with_permissions(metadata_dir):
        rel = table.relative_to(metadata_dir).as_posix()
        seen.add(rel)
        test = table.with_name(table.stem + TEST_SUFFIX)
        tested = test.exists() and has_test_cases(test)
        if tested and rel in baseline:
            problems.append(
                f"{rel}: now has {test.name}; remove it from the baseline "
                f"({baseline_path}) so the ratchet holds"
            )
        elif not tested and rel not in baseline:
            problems.append(
                f"{rel}: declares permissions but has no {test.name} "
                "with a test case beside it"
            )
    for stale in sorted(baseline - seen):
        problems.append(
            f"{stale}: in the baseline but no such table declares permissions; "
            "remove it"
        )
    declared = knowledge_files(metadata_dir)
    if declared:
        test = metadata_dir / KNOWLEDGE_TEST
        if not (test.exists() and has_test_cases(test)):
            first = declared[0].relative_to(metadata_dir).as_posix()
            problems.append(
                f"{first}: {len(declared)} knowledge file(s) name the roles that may "
                f"read them but there is no {KNOWLEDGE_TEST} with a test case"
            )
    for skill in declared_skills(metadata_dir):
        if not tests_a_skill_refusal(metadata_dir / KNOWLEDGE_TEST, skill):
            problems.append(
                f"knowledge/skills/{skill}/SKILL.md: a skill is served only to the roles it "
                f"names, but no {KNOWLEDGE_TEST} test case reads skill://{skill}/SKILL.md "
                "with read_skill_file as a role it does not name and expects isError: true"
            )
    if declares_cubes(metadata_dir):
        test = metadata_dir / CUBES_TEST
        if not (test.exists() and has_test_cases(test)):
            problems.append(
                f"{CUBES}: declares cubes, each naming the roles that may ask for its "
                f"numbers, but there is no {CUBES_TEST} with a test case beside it"
            )
    if declares_store_query(metadata_dir):
        test = metadata_dir / MCP_TEST
        if not (test.exists() and has_test_cases(test)):
            problems.append(
                f"{MCP_FILE}: context.store_query lets a role's agent store what it "
                f"asked, but there is no {MCP_TEST} with a test case showing who is "
                "not handed it back"
            )
    if declares_approval(metadata_dir) and not tests_a_decision(metadata_dir / MCP_TEST):
        problems.append(
            f"{MCP_FILE}: approval: holds a tool's calls for a person's decision, but "
            f"no {MCP_TEST} test case calls approve_call to show that the person who "
            "asked cannot decide their own call"
        )
    if declares_journal(metadata_dir) and not tests_the_journal(metadata_dir / MCP_TEST):
        problems.append(
            f"{MCP_FILE}: journal: keeps every call and lets roles read them, but no "
            f"{MCP_TEST} test case calls list_calls to show that a reader is listed "
            "what it may read and nothing more"
        )
    if declares_unanswered(metadata_dir) and not tests_unanswered(metadata_dir / MCP_TEST):
        problems.append(
            f"{MCP_FILE}: context.unanswered: keeps the questions agents could not answer "
            f"and lets roles read them, but no {MCP_TEST} test case calls list_unanswered "
            "to show that a reader reads them and nobody else does"
        )
    return problems


def self_test() -> int:
    failures = []

    def case(name: str, files: dict[str, str], baseline: str | None, expect_problems: int):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "metadata"
            for rel, content in files.items():
                path = root / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content, encoding="utf-8")
            baseline_path = None
            if baseline is not None:
                baseline_path = Path(tmp) / "baseline.txt"
                baseline_path.write_text(baseline, encoding="utf-8")
            problems = check(root, baseline_path)
            if len(problems) != expect_problems:
                failures.append(f"{name}: expected {expect_problems} problem(s), got {problems}")

    table = "table:\n  name: t\nselect_permissions:\n  - role: r\n"
    tests = "tests:\n  - name: r sees nothing\n    steps: []\n"
    T = "databases/default/tables/"
    case("untested table fails", {T + "public_t.yaml": table}, None, 1)
    case("tested table passes", {T + "public_t.yaml": table, T + "public_t_test.yaml": tests}, None, 0)
    case("empty test file does not count", {T + "public_t.yaml": table, T + "public_t_test.yaml": "tests: []\n"}, None, 1)
    case("no permissions needs no test", {T + "public_t.yaml": "table:\n  name: t\n"}, None, 0)
    case("baseline excuses", {T + "public_t.yaml": table}, T + "public_t.yaml\n", 0)
    case("baseline must shrink", {T + "public_t.yaml": table, T + "public_t_test.yaml": tests}, T + "public_t.yaml\n", 1)
    case("stale baseline entry", {T + "public_t.yaml": "table:\n  name: t\n"}, T + "public_t.yaml\n", 1)

    rule = "---\ndescription: d\nroles: [r]\n---\nbody\n"
    example = "---\nquestion: q\ntool: t\narguments: {}\nroles: [r]\n---\n"
    K = "knowledge/"
    case("knowledge with no test fails", {K + "rules/a.md": rule}, None, 1)
    case("an example with no test fails", {K + "examples/a.md": example}, None, 1)
    case("an empty knowledge test does not count", {K + "rules/a.md": rule, K + "knowledge_test.yaml": "tests: []\n"}, None, 1)
    case("knowledge with a test passes", {K + "rules/a.md": rule, K + "examples/a.md": example, K + "knowledge_test.yaml": tests}, None, 0)
    case("no knowledge needs no test", {"mcp.yaml": "tools: []\n"}, None, 0)
    case("the baseline does not excuse knowledge", {K + "rules/a.md": rule}, K + "rules/a.md\n", 2)

    cube = "- name: c\n  table: { schema: public, name: t }\n  permissions:\n    - { role: r, rows: own }\n"
    case("cubes with no test fail", {"cubes.yaml": cube}, None, 1)
    case("an included cube with no test fails", {"cubes.yaml": '- "!include cubes/c.yaml"\n', "cubes/c.yaml": cube}, None, 1)
    case("an empty cube test does not count", {"cubes.yaml": cube, "cubes_test.yaml": "tests: []\n"}, None, 1)
    case("cubes with a test pass", {"cubes.yaml": cube, "cubes_test.yaml": tests}, None, 0)
    case("no cubes need no test", {"mcp.yaml": "tools: []\n"}, None, 0)
    case("an empty cubes file needs no test", {"cubes.yaml": "# none yet\n[]\n"}, None, 0)
    case("the baseline does not excuse cubes", {"cubes.yaml": cube}, "cubes.yaml\n", 2)

    stores = "context:\n  permissions: [r]\n  store_query:\n    permissions: [r]\n"
    case("a role that stores with no test fails", {"mcp.yaml": stores}, None, 1)
    case("an empty mcp test does not count", {"mcp.yaml": stores, "mcp_test.yaml": "tests: []\n"}, None, 1)
    case("a role that stores with a test passes", {"mcp.yaml": stores, "mcp_test.yaml": tests}, None, 0)
    case("context tools alone need no mcp test", {"mcp.yaml": "context:\n  permissions: [r]\n"}, None, 0)
    case("a comment that mentions store_query declares nothing", {"mcp.yaml": "# store_query:\ntools: []\n"}, None, 0)
    case("the baseline does not excuse a role that stores", {"mcp.yaml": stores}, "mcp.yaml\n", 2)
    # The key is a key however the YAML writes it.
    flow = "context:\n  permissions: [r]\n  store_query: {permissions: [r]}\n"
    case("a flow-style store_query with no test fails", {"mcp.yaml": flow}, None, 1)
    case("a flow-style store_query with a test passes", {"mcp.yaml": flow, "mcp_test.yaml": tests}, None, 0)
    commented = "context:\n  permissions: [r]\n  store_query: # staff remember\n    permissions: [r]\n"
    case("a store_query with a trailing comment with no test fails", {"mcp.yaml": commented}, None, 1)
    whole = "context: {permissions: [r], store_query: {permissions: [r]}}\n"
    case("a context written in flow style with no test fails", {"mcp.yaml": whole}, None, 1)
    quoted = "context:\n  permissions: [r]\n  \"store_query\":\n    permissions: [r]\n"
    case("a quoted store_query key with no test fails", {"mcp.yaml": quoted}, None, 1)
    spaced = "context:\n  permissions: [r]\n  store_query :\n    permissions: [r]\n"
    case("a space before the colon is still the key", {"mcp.yaml": spaced}, None, 1)
    case("a trailing comment that mentions store_query declares nothing", {"mcp.yaml": "context:\n  permissions: [r]  # store_query: later\n"}, None, 0)
    named = "tools:\n  - name: store_query_report\n    description: Not store_query, a report.\n"
    case("a name or a sentence that mentions store_query declares nothing", {"mcp.yaml": named}, None, 0)

    # Cubes and a role that stores are two declarations, each with its own
    # test beside it: one file of tests does not excuse the other.
    both = "context:\n  permissions: [r]\n  store_query:\n    permissions: [r]\nmetrics:\n  permissions: [r]\n"
    case("cubes and a store with neither test fail twice", {"mcp.yaml": both, "cubes.yaml": cube}, None, 2)
    case("a cube test does not excuse a store", {"mcp.yaml": both, "cubes.yaml": cube, "cubes_test.yaml": tests}, None, 1)
    case("an mcp test does not excuse cubes", {"mcp.yaml": both, "cubes.yaml": cube, "mcp_test.yaml": tests}, None, 1)
    case("cubes and a store each with its test pass", {"mcp.yaml": both, "cubes.yaml": cube, "cubes_test.yaml": tests, "mcp_test.yaml": tests}, None, 0)
    case("a metrics section alone needs no mcp test", {"mcp.yaml": "metrics:\n  permissions: [r]\n"}, None, 0)

    # A call that waits for a person is proven by a decision it refuses.
    waits = "tools:\n  - name: sell\n    permissions: [r]\n    approval:\n      by: [m]\n"
    decides = "tests:\n  - name: the person who asked cannot approve\n    steps:\n      - url: /mcp\n        body: { params: { name: approve_call } }\n"
    case("an approval with no test fails", {"mcp.yaml": waits}, None, 1)
    case("an empty mcp test does not excuse an approval", {"mcp.yaml": waits, "mcp_test.yaml": "tests: []\n"}, None, 1)
    case("an mcp test that decides nothing does not excuse an approval", {"mcp.yaml": waits, "mcp_test.yaml": tests}, None, 1)
    case("an mcp test that only mentions approve_call in a comment does not count", {"mcp.yaml": waits, "mcp_test.yaml": tests + "# approve_call later\n"}, None, 1)
    case("an approval with a decision test passes", {"mcp.yaml": waits, "mcp_test.yaml": decides}, None, 0)
    case("a flow-style approval with no test fails", {"mcp.yaml": "tools:\n  - {name: sell, approval: {by: [m]}}\n"}, None, 1)
    case("an approvals section is not an approval", {"mcp.yaml": "approvals:\n  subject: X-Donat-User-Id\n"}, None, 0)
    case("a comment that mentions approval declares nothing", {"mcp.yaml": "# approval: later\ntools: []\n"}, None, 0)
    case("the baseline does not excuse an approval", {"mcp.yaml": waits}, "mcp.yaml\n", 2)
    both = "context:\n  permissions: [r]\n  store_query:\n    permissions: [r]\n" + waits
    case("a store test does not excuse an approval", {"mcp.yaml": both, "mcp_test.yaml": tests}, None, 1)
    case("a store and an approval with a decision test pass", {"mcp.yaml": both, "mcp_test.yaml": decides}, None, 0)
    journal = "journal:\n  permissions:\n    - { role: r, rows: own }\n"
    reads = "tests:\n  - name: a colleague is listed nothing\n    steps:\n      - url: /mcp\n        body: { params: { name: list_calls } }\n"
    case("a journal with no test fails", {"mcp.yaml": journal}, None, 1)
    case("an mcp test that reads no journal does not excuse it", {"mcp.yaml": journal, "mcp_test.yaml": tests}, None, 1)
    case("an mcp test that only mentions list_calls in a comment does not count", {"mcp.yaml": journal, "mcp_test.yaml": tests + "# list_calls later\n"}, None, 1)
    case("a journal with a list_calls test passes", {"mcp.yaml": journal, "mcp_test.yaml": reads}, None, 0)
    case("an empty flow-style journal with no test fails", {"mcp.yaml": "journal: {}\n"}, None, 1)
    case("a comment that mentions journal declares nothing", {"mcp.yaml": "# journal: later\ntools: []\n"}, None, 0)
    case("an indented journal key is not the section", {"mcp.yaml": "tools:\n  - name: t\n    journal: x\n"}, None, 0)
    case("the baseline does not excuse a journal", {"mcp.yaml": journal}, "mcp.yaml\n", 2)
    unanswered = "context:\n  permissions: [r]\n  unanswered:\n    roles: [r]\n    readers: [m]\n"
    lists = "tests:\n  - name: a reader reads it\n    steps:\n      - url: /mcp\n        body: { params: { name: list_unanswered } }\n"
    case("unanswered questions with no test fail", {"mcp.yaml": unanswered}, None, 1)
    case("an mcp test that reads no unanswered question does not excuse it", {"mcp.yaml": unanswered, "mcp_test.yaml": tests}, None, 1)
    case("an mcp test that only mentions list_unanswered in a comment does not count", {"mcp.yaml": unanswered, "mcp_test.yaml": tests + "# list_unanswered later\n"}, None, 1)
    case("unanswered questions with a list_unanswered test pass", {"mcp.yaml": unanswered, "mcp_test.yaml": lists}, None, 0)
    case("a comment that mentions unanswered declares nothing", {"mcp.yaml": "#  unanswered: later\ntools: []\n"}, None, 0)
    case("an unanswered key outside context: is not the block", {"mcp.yaml": "tools:\n  - name: t\n    unanswered: x\ncontext:\n  permissions: [r]\n"}, None, 0)
    case("a flow-style unanswered block with no test fails", {"mcp.yaml": "context: { permissions: [r], unanswered: { roles: [r] } }\n"}, None, 1)
    case("an unanswered block after other sections is found", {"mcp.yaml": "tools: []\ncontext:\n  permissions: [r]\n  unanswered:\n    roles: [r]\njournal: {}\n", "mcp_test.yaml": reads}, None, 1)
    skill = "---\nname: s\n---\nBody\n"
    refusal = "tests:\n  - name: a customer cannot read s\n    steps:\n      - body: { params: { name: read_skill_file, arguments: { uri: skill://s/SKILL.md } } }\n        response: { result: { isError: true } }\n"
    served = refusal.replace("isError: true", "isError: false")
    case("a skill with no test fails", {"knowledge/skills/s/SKILL.md": skill}, None, 1)
    case("a skill whose test only reads it does not count", {"knowledge/skills/s/SKILL.md": skill, "knowledge/knowledge_test.yaml": served}, None, 1)
    case("a skill with a refusal test passes", {"knowledge/skills/s/SKILL.md": skill, "knowledge/knowledge_test.yaml": refusal}, None, 0)

    for line in failures:
        print(f"self-test FAILED: {line}", file=sys.stderr)
    if not failures:
        print("self-test ok")
    return 1 if failures else 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("metadata_dir", nargs="?", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if args.metadata_dir is None:
        parser.error("a metadata directory is required")
    problems = check(args.metadata_dir, args.baseline)
    for problem in problems:
        print(problem, file=sys.stderr)
    if problems:
        print(
            f"\n{len(problems)} declaration(s) need a test beside them; see scripts/check_app_tests.py",
            file=sys.stderr,
        )
        return 1
    print(
        f"app tests: every permission-bearing table under {args.metadata_dir} has a test beside it"
        + (", and so does its knowledge" if knowledge_files(args.metadata_dir) else "")
        + (", and so do its cubes" if declares_cubes(args.metadata_dir) else "")
        + (", and what its agents store" if declares_store_query(args.metadata_dir) else "")
        + (", and who decides a call that waits" if declares_approval(args.metadata_dir) else "")
        + (", and who reads the journal" if declares_journal(args.metadata_dir) else "")
        + (", and who reads the unanswered questions" if declares_unanswered(args.metadata_dir) else "")
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
