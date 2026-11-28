#!/usr/bin/env python3
"""A crate's integration tests are one binary, and every file in it runs.

    check_test_modules.py [<repo-root>]
    check_test_modules.py --self-test

A file directly under `crates/<crate>/tests/` is a crate of its own: Cargo
compiles it and links it against the whole dependency graph separately. Three
crates had 144 such files between them, and linking them was most of a
workspace test build and two thirds of its `target/`. Their tests now live as
modules of one binary, `tests/it/main.rs`. This gate keeps that true in the
two ways it can quietly stop being true:

1. **A file in `tests/it/` that `main.rs` does not declare.** It compiles into
   nothing, so its tests pass by never running. Every `tests/it/*.rs` must
   have its `mod <name>;` line, and every such line must have its file.

2. **A new file directly under `tests/` of a crate that has `tests/it/`.**
   That is one more binary, and there are two reasons to be one. Either the
   test owns something that belongs to the whole process, which the file says
   itself — it installs a `#[global_allocator]`, or it writes the environment
   with `set_var`/`remove_var`. Or a CI job or a Makefile target selects it
   with `--test <name>`, because a binary that does not exist fails the step
   and a name filter that matches nothing passes it. Any other file belongs
   in `tests/it/`.

A crate may have more than one merged binary — `conformance` has `tests/it/`
for the engine's contract and `tests/system/` for whole applications — and
every directory under `tests/` that holds a `main.rs` is checked the same way.
A crate with none is not checked: it has not been merged, and this gate does
not ask for that.
"""

from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path

MOD_LINE = re.compile(r"^\s*(?:pub\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;", re.MULTILINE)
PATH_ATTR = re.compile(
    r"#\[path\s*=\s*\"[^\"]*\"\]\s*(?:pub\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;"
)
OWNS_THE_PROCESS = re.compile(r"#\[global_allocator\]|\b(?:set_var|remove_var)\s*\(")
SELECTED = re.compile(r"--test[ =]([A-Za-z_][A-Za-z0-9_]*)")


def selected_by_name(root: Path) -> set[str]:
    """Test binaries a CI job or a Makefile target asks for by name."""
    names: set[str] = set()
    sources = sorted((root / ".github" / "workflows").glob("*.y*ml"))
    sources.append(root / "Makefile")
    for source in sources:
        if source.is_file():
            names |= set(SELECTED.findall(source.read_text(encoding="utf-8")))
    return names


def merged_binaries(tests_dir: Path) -> list[Path]:
    """Directories under `tests/` that are one test binary: they hold a `main.rs`."""
    if not tests_dir.is_dir():
        return []
    return sorted(d for d in tests_dir.iterdir() if (d / "main.rs").is_file())


def check_merged(binary: Path) -> list[str]:
    """Every file in one merged binary is declared, and every declaration has a file."""
    main = binary / "main.rs"
    text = main.read_text(encoding="utf-8")
    declared = set(MOD_LINE.findall(text))
    # A `#[path = "..."] mod x;` names a file somewhere else on purpose.
    elsewhere = set(PATH_ATTR.findall(text))

    present = {p.stem for p in binary.glob("*.rs")} - {"main"}
    present |= {p.name for p in binary.iterdir() if (p / "mod.rs").is_file()}

    problems = []
    for name in sorted(present - declared):
        problems.append(
            f"{main}: `tests/{binary.name}/{name}` is not declared — add `mod {name};`, "
            "or its tests never run"
        )
    for name in sorted(declared - present - elsewhere):
        problems.append(f"{main}: `mod {name};` has no file in tests/{binary.name}/")
    return problems


def check_crate(tests_dir: Path, selected: frozenset[str] = frozenset()) -> list[str]:
    """Problems found in one crate's `tests/` directory."""
    binaries = merged_binaries(tests_dir)
    if not binaries:
        return []

    problems = []
    for binary in binaries:
        problems.extend(check_merged(binary))

    for stray in sorted(tests_dir.glob("*.rs")):
        if stray.stem in selected:
            continue
        if not OWNS_THE_PROCESS.search(stray.read_text(encoding="utf-8")):
            problems.append(
                f"{stray}: a file directly under tests/ is a test binary of its "
                "own — move it into a merged binary (tests/it/) and declare it in "
                "its main.rs (a test keeps its own binary only if it installs a "
                "global allocator, writes the environment, or is selected with "
                f"`--test {stray.stem}` in CI or the Makefile)"
            )
    return problems


def check_repo(root: Path) -> list[str]:
    problems = []
    selected = frozenset(selected_by_name(root))
    for tests_dir in sorted(root.glob("crates/*/tests")):
        problems.extend(check_crate(tests_dir, selected))
    return problems


def self_test() -> int:
    def crate(root: Path, files: dict[str, str]) -> Path:
        for rel, body in files.items():
            # A leading `/` places a file at the repository root instead.
            path = root / rel[1:] if rel.startswith("/") else root / "crates" / "c" / "tests" / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(body, encoding="utf-8")
        return root

    cases = [
        ("merged and complete", {"it/main.rs": "mod a;\nmod helpers;\n", "it/a.rs": "", "it/helpers/mod.rs": ""}, 0),
        ("file not declared", {"it/main.rs": "mod a;\n", "it/a.rs": "", "it/b.rs": ""}, 1),
        ("declared without a file", {"it/main.rs": "mod a;\nmod gone;\n", "it/a.rs": ""}, 1),
        ("path attribute is elsewhere", {"it/main.rs": '#[path = "../support/mod.rs"]\nmod support;\nmod a;\n', "it/a.rs": "", "support/mod.rs": ""}, 0),
        ("stray binary", {"it/main.rs": "mod a;\n", "it/a.rs": "", "extra.rs": "#[test] fn t() {}\n"}, 1),
        ("stray owning the allocator", {"it/main.rs": "mod a;\n", "it/a.rs": "", "alloc.rs": "#[global_allocator]\nstatic A: X = X;\n"}, 0),
        ("stray writing the environment", {"it/main.rs": "mod a;\n", "it/a.rs": "", "env.rs": 'fn f() { unsafe { std::env::set_var("K", "v") } }\n'}, 0),
        ("stray selected by CI", {"it/main.rs": "mod a;\n", "it/a.rs": "", "mysql_e2e.rs": "", "/.github/workflows/ci.yml": "run: cargo test -p c --test mysql_e2e -- --nocapture\n"}, 0),
        ("stray selected by the Makefile", {"it/main.rs": "mod a;\n", "it/a.rs": "", "live.rs": "", "/Makefile": "t:\n\tcargo test \\\n\t\t--test live\n"}, 0),
        ("CI selecting another name does not excuse it", {"it/main.rs": "mod a;\n", "it/a.rs": "", "extra.rs": "", "/.github/workflows/ci.yml": "run: cargo test --test other\n"}, 1),
        ("--test-threads is not a selection", {"it/main.rs": "mod a;\n", "it/a.rs": "", "threads.rs": "", "/Makefile": "t:\n\tcargo test -- --test-threads=4\n"}, 1),
        ("a second merged binary is checked too", {"it/main.rs": "mod a;\n", "it/a.rs": "", "system/main.rs": "mod shop;\n", "system/shop.rs": "", "system/forgotten.rs": ""}, 1),
        ("a second merged binary, complete", {"it/main.rs": "mod a;\n", "it/a.rs": "", "system/main.rs": "mod shop;\n", "system/shop.rs": ""}, 0),
        ("crate not merged is not checked", {"one.rs": "", "two.rs": ""}, 0),
    ]
    failed = 0
    for name, files, expected in cases:
        with tempfile.TemporaryDirectory() as tmp:
            got = len(check_repo(crate(Path(tmp), files)))
        if got != expected:
            failed += 1
            print(f"self-test FAILED: {name}: expected {expected} problem(s), got {got}")
    if failed:
        return 1
    print(f"self-test ok ({len(cases)} cases)")
    return 0


def main(argv: list[str]) -> int:
    if argv[1:] == ["--self-test"]:
        return self_test()
    root = Path(argv[1]) if len(argv) > 1 else Path(__file__).resolve().parent.parent
    problems = check_repo(root)
    for problem in problems:
        print(problem)
    if problems:
        print(f"\n{len(problems)} problem(s)")
        return 1
    print("test modules ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
