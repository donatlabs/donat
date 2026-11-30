#!/usr/bin/env python3
"""Which CI jobs a change can reach, from the files it touches.

    affected.py --base <git-ref> [--head <git-ref>] [--github-output]
    affected.py --all [--github-output]
    affected.py --self-test

A pull request that edits an ADR does not need eleven minutes of conformance,
and one that edits the panel does not need the Go SDK. This reads the paths a
change touches and answers, for every expensive job, whether the change can
reach it. The answer is a superset, never a guess that might be smaller than
the truth:

* A file under `crates/<dir>/` is that crate. What is affected is the crate and
  everything that depends on it, through Cargo's own graph read from the
  manifests: a normal or build dependency carries the change onwards, a
  dev-dependency reaches the dependent's tests and stops there.
* A file a crate reads from outside its own directory — `include_str!` of an
  ADR, a font under `assets/`, `workspace_root().join("migrations")` — is that
  crate too. Those reads are found by scanning the sources on every run, so a
  new one needs no list kept by hand.
* A few top-level directories are named below with the jobs they feed. A path
  that matches nothing named is **every job**: an unknown file is assumed to
  matter, so forgetting to classify a new directory costs time, not coverage.

A push to `main` runs everything regardless (`--all`), and so does a change to
this script or to the workflow it steers. That full run is the net under the
selection: what a pull request skipped is still run, on the commit it becomes.
See knowledgebase/engineering/decisions/003-*.

With `--github-output` the answers are written to `$GITHUB_OUTPUT` for the
workflow's `if:` conditions, and a short account of why to the run summary.
Without it they are printed, which is what `make affected` shows locally.
"""

from __future__ import annotations

import os
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent

# The crates whose closure is "the engine": the binary every conformance suite,
# system stand and example spawns, and the core the Go SDK embeds.
ENGINE = "crates/server"
CONFORMANCE = "crates/conformance"
WASM_CORE = "crates/wasm-core"

# Every flag the workflow reads. `workspace` is not a flag: it is the cargo
# package arguments for the workspace test job, empty when it has nothing to do.
FLAGS = ("lint", "checks", "conformance", "petshop", "lending", "wasm", "panel")

# Paths that decide what is selected, or how it is run: a change to one of
# them is checked by running everything.
STEERING = (
    ".github/workflows/ci.yml",
    "scripts/affected.py",
    "scripts/conformance_shard.py",
)

# Paths every crate builds with. Some crates read them by name (a test reads
# `Cargo.lock`), which would otherwise narrow them to that one crate.
EVERY_CRATE = (
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo/",
)

# Top-level paths that are read by the engine at run time or by tests through
# paths built at run time, which the source scan cannot see. Each is named with
# the jobs it feeds; `workspace_all` means every crate's tests.
ENGINE_INPUTS = {
    # The platform's own DDL: every suite and stand migrates with it, and the
    # server's tests read it through `format!` paths.
    "migrations/": {"workspace_all", "conformance", "petshop", "lending"},
    # The engine's own metadata (auth tables) and the conformance services.
    "deploy/metadata/": {"workspace_all", "conformance", "petshop", "lending"},
    "docker-compose.conformance.yml": {"workspace_all", "conformance"},
    # Published applications: the server's, the metadata crate's and the
    # conformance system suites' tests load them, and two system jobs run them.
    "examples/": {"workspace_all", "checks", "conformance", "petshop", "lending"},
    "tests-system/": {"petshop"},
    "tests-system-lending/": {"lending"},
    "sdk/go/": {"wasm", "lending"},
    "apps/ui/": {"panel"},
    # Read by the workspace job's own checks, not by any crate. The Makefile
    # is how the Go jobs build the wasm core, and the test-module check reads
    # it for `--test` names.
    "plugins/": {"checks"},
    "llms.txt": {"checks"},
    "onboarding.md": {"checks"},
    "scripts/check_": {"checks"},
    "scripts/vendor/": {"checks"},
    "Makefile": {"checks", "wasm", "lending"},
    # The other workflows run themselves, on their own triggers, but two of
    # the workspace job's checks read every workflow (`--test` names, lint
    # caps). The chart and the Terraform module are deploy.yml's.
    # (`deploy/metadata/` above is the engine's and comes first.)
    ".github/workflows/": {"checks"},
    ".github/": set(),
    "deploy/": set(),
    # The local stand (`make run`) and the variables it is generated from.
    "docker-compose.yml": set(),
    ".env.example": set(),
    "scripts/generate-env.py": set(),
}

# Read by people only. A crate that reads one of these files is found by the
# scan before this list is consulted, so an ADR a crate includes still counts.
INERT_PREFIXES = (
    "knowledgebase/",
    "docs/",
    "plans/",
    "specs/",
    "benchmarks/",
    ".claude/",
)
INERT_FILES = {
    "LICENSE",
    "Dockerfile",
    ".gitignore",
    ".mcp.json",
    "skills-lock.json",
}


@dataclass
class Workspace:
    """The workspace members by directory, and who depends on whom."""

    names: dict[str, str]  # dir -> package name
    # dir -> dirs it depends on, by kind
    normal: dict[str, set[str]] = field(default_factory=dict)
    dev: dict[str, set[str]] = field(default_factory=dict)
    # repo-relative path a crate reads from outside itself -> dirs that read it
    reads: dict[str, set[str]] = field(default_factory=dict)


def _dep_names(table: dict, inherited: dict) -> set[str]:
    """Package names a dependency table names, through renames — its own
    `package =` or, for `workspace = true`, the workspace's."""
    names = set()
    for key, value in table.items():
        if isinstance(value, dict) and value.get("workspace") is True:
            value = inherited.get(key, {})
        if isinstance(value, dict) and "package" in value:
            names.add(value["package"])
        else:
            names.add(key)
    return names


def load_workspace(repo: Path) -> Workspace:
    root = tomllib.loads((repo / "Cargo.toml").read_text())
    members = root["workspace"]["members"]
    inherited = root["workspace"].get("dependencies", {})
    names: dict[str, str] = {}
    manifests: dict[str, dict] = {}
    for member in members:
        manifest = tomllib.loads((repo / member / "Cargo.toml").read_text())
        names[member] = manifest["package"]["name"]
        manifests[member] = manifest
    by_name = {name: member for member, name in names.items()}
    ws = Workspace(names=names)
    for member, manifest in manifests.items():
        tables = [manifest]
        tables += list(manifest.get("target", {}).values())
        normal: set[str] = set()
        dev: set[str] = set()
        for table in tables:
            normal |= _dep_names(table.get("dependencies", {}), inherited)
            normal |= _dep_names(table.get("build-dependencies", {}), inherited)
            dev |= _dep_names(table.get("dev-dependencies", {}), inherited)
        ws.normal[member] = {by_name[n] for n in normal if n in by_name}
        ws.dev[member] = {by_name[n] for n in dev if n in by_name} - ws.normal[member]
    ws.reads = scan_external_reads(repo, list(names))
    return ws


# A string literal that climbs out of the directory it is written in, and the
# argument of any `.join("...")` — a test that builds the repository root in a
# variable of its own and joins `scripts/check_….py` onto it reads that script
# as surely as one that calls `workspace_root()`.
_CLIMBING = re.compile(r'"((?:\.\./)+[A-Za-z0-9_.][^"\\]*)"')
_JOIN = re.compile(r'\.join\(\s*"([A-Za-z0-9_.][^"\\]*)"')


def scan_external_reads(repo: Path, members: list[str]) -> dict[str, set[str]]:
    reads: dict[str, set[str]] = {}
    for member in members:
        crate = (repo / member).resolve()
        for source in crate.rglob("*.rs"):
            if "target" in source.relative_to(crate).parts:
                continue
            text = source.read_text(errors="replace")
            candidates: list[Path] = []
            for literal in _CLIMBING.findall(text):
                # `include_str!` resolves against the file, a
                # `CARGO_MANIFEST_DIR` join against the crate: try both.
                candidates.append(source.parent / literal)
                candidates.append(crate / literal)
            for literal in _JOIN.findall(text):
                # Only when it names something at the top of the repository:
                # `.join("fixtures")` is the crate's own directory.
                top = literal.split("/", 1)[0]
                if top not in ("crates", "target") and (repo / top).exists():
                    candidates.append(repo / literal)
            for candidate in candidates:
                resolved = Path(os.path.normpath(candidate))
                try:
                    relative = resolved.relative_to(repo)
                except ValueError:
                    continue
                if not relative.parts or resolved.is_relative_to(crate):
                    continue
                # `"../../"` lands on `crates/` or the root: a directory that
                # holds crates is not a file anybody reads.
                if any((repo / m).resolve().is_relative_to(resolved) for m in members):
                    continue
                # A path that does not exist is kept when its top directory
                # does: the change being classified may be the one that
                # deleted it, and the source that still reads it is what will
                # fail. One under a top directory that does not exist is test
                # data (`../../etc/passwd`), and keeping it would narrow a new
                # directory of that name from "everything" to one crate.
                top = relative.parts[0]
                if top == "target" or not (resolved.exists() or (repo / top).exists()):
                    continue
                reads.setdefault(relative.as_posix(), set()).add(member)
    return reads


def affected_crates(ws: Workspace, changed: set[str]) -> tuple[set[str], set[str]]:
    """(crates whose build changes, crates whose tests must run).

    A crate whose build changes passes it on to everything that depends on it
    normally. A crate that only dev-depends on one has its tests to rerun and
    nothing more: its library, which others link, did not change.
    """
    built = set(changed)
    frontier = list(changed)
    while frontier:
        current = frontier.pop()
        for member, deps in ws.normal.items():
            if current in deps and member not in built:
                built.add(member)
                frontier.append(member)
    tested = set(built)
    for member, deps in ws.dev.items():
        if deps & built:
            tested.add(member)
    return built, tested


def _matches(path: str, prefix: str) -> bool:
    """`prefix` names a file, a directory (`dir/`), or a file-name prefix
    (`scripts/check_`)."""
    if prefix.endswith("/"):
        return path == prefix.rstrip("/") or path.startswith(prefix)
    if prefix.endswith("_"):
        return path.startswith(prefix)
    return path == prefix or path.startswith(prefix + "/")


@dataclass
class Selection:
    everything: bool = False
    flags: set[str] = field(default_factory=set)
    workspace_all: bool = False
    tested: set[str] = field(default_factory=set)  # crate dirs
    reasons: list[str] = field(default_factory=list)


def select(ws: Workspace, paths: list[str]) -> Selection:
    sel = Selection()
    changed_crates: set[str] = set()
    for path in paths:
        if path in STEERING:
            sel.everything = True
            sel.reasons.append(f"{path}: steers the selection itself, so everything runs")
            continue
        if any(_matches(path, p) for p in EVERY_CRATE):
            sel.everything = True
            sel.reasons.append(f"{path}: every crate builds with it, so everything runs")
            continue
        # A path can be both: `migrations/` is read by name by one crate and
        # through built paths by others, so both answers are taken.
        crates = {m for m in ws.names if _matches(path, m + "/")}
        crates |= {m for ref, readers in ws.reads.items() if _matches(path, ref) for m in readers}
        named = next((p for p in ENGINE_INPUTS if _matches(path, p)), None)
        if crates:
            changed_crates |= crates
            sel.reasons.append(f"{path}: crate {', '.join(sorted(ws.names[c] for c in crates))}")
        if named is not None:
            jobs = ENGINE_INPUTS[named]
            sel.flags |= jobs - {"workspace_all"}
            if "workspace_all" in jobs:
                sel.workspace_all = True
            sel.reasons.append(f"{path}: {', '.join(sorted(jobs)) or 'no CI job here'}")
        if crates or named is not None:
            continue
        if path in INERT_FILES or any(path.startswith(p) for p in INERT_PREFIXES):
            continue
        if "/" not in path and path.endswith(".md"):
            continue
        sel.everything = True
        sel.reasons.append(f"{path}: not classified, so everything runs")

    built, tested = affected_crates(ws, changed_crates)
    sel.tested = tested
    if changed_crates:
        sel.flags |= {"lint", "checks"}
    if ENGINE in built:
        sel.flags |= {"conformance", "petshop", "lending"}
    if CONFORMANCE in tested:
        sel.flags.add("conformance")
    if WASM_CORE in built:
        sel.flags |= {"wasm", "lending"}
    if sel.workspace_all:
        sel.flags |= {"lint", "checks"}
    if sel.everything:
        sel.flags = set(FLAGS)
        sel.workspace_all = True
    return sel


def workspace_args(ws: Workspace, sel: Selection) -> str:
    """The `cargo test` package arguments for the workspace job.

    The conformance crate has jobs of its own and never runs here.
    """
    if sel.workspace_all:
        return f"--workspace --exclude {ws.names[CONFORMANCE]}"
    crates = sorted(ws.names[c] for c in sel.tested if c != CONFORMANCE)
    return " ".join(f"-p {name}" for name in crates)


def _git(*args: str) -> list[str]:
    out = subprocess.run(
        ["git", *args], cwd=REPO, check=True, capture_output=True, text=True
    ).stdout
    return [line for line in out.splitlines() if line]


def changed_paths(base: str, head: str, worktree: bool) -> list[str]:
    """What `head` changed since it left `base`; with `worktree`, also what
    is not committed yet — locally the question is about the work, not only
    the commits."""
    # `--no-renames`: a moved file is both a deletion and an addition, and
    # the place it left can matter more than the place it went —
    # `migrations/V1.sql` moved under `docs/` is a migration removed.
    paths = _git("diff", "--name-only", "--no-renames", f"{base}...{head}")
    if worktree:
        paths += _git("diff", "--name-only", "--no-renames", "HEAD")
        paths += _git("ls-files", "--others", "--exclude-standard")
    return sorted(set(paths))


def report(ws: Workspace, sel: Selection, github: bool) -> None:
    args = workspace_args(ws, sel)
    outputs = {flag: str(flag in sel.flags).lower() for flag in FLAGS}
    outputs["workspace"] = args
    outputs["everything"] = str(sel.everything).lower()
    lines = [f"{key}={value}" for key, value in outputs.items()]
    summary = ["### What this change can reach", ""]
    summary += [f"- `{flag}`: {'runs' if flag in sel.flags else 'skipped'}" for flag in FLAGS]
    summary.append(f"- workspace tests: `{args or 'skipped'}`")
    summary += ["", "Why:", ""]
    summary += [f"- {reason}" for reason in sel.reasons] or ["- nothing that feeds a job changed"]
    if github:
        with open(os.environ["GITHUB_OUTPUT"], "a") as fh:
            fh.write("\n".join(lines) + "\n")
        if "GITHUB_STEP_SUMMARY" in os.environ:
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as fh:
                fh.write("\n".join(summary) + "\n")
    print("\n".join(lines))
    print()
    print("\n".join(summary))


def self_test() -> int:
    ws = Workspace(
        names={
            "crates/core": "x-core",
            "crates/lib": "x-lib",
            "crates/server": "x-server",
            "crates/wasm-core": "x-wasm",
            "crates/conformance": "x-conformance",
            "crates/helper": "x-helper",
            "crates/lonely": "x-lonely",
        },
        normal={
            "crates/core": set(),
            "crates/lib": {"crates/core"},
            "crates/server": {"crates/lib"},
            "crates/wasm-core": {"crates/core"},
            "crates/conformance": set(),
            "crates/helper": set(),
            "crates/lonely": set(),
        },
        dev={
            "crates/conformance": {"crates/helper"},
            "crates/lib": {"crates/helper"},
        },
        reads={
            "knowledgebase/x/decisions/012-a.md": {"crates/lib"},
            "assets/fonts": {"crates/lonely"},
            "specs/gone.md": {"crates/lonely"},
        },
    )
    cases = [
        # (name, paths, flags expected on, workspace args)
        ("an ADR alone runs nothing", ["knowledgebase/a/decisions/001.md"], set(), ""),
        ("root markdown runs nothing", ["README.md", "PLAN.md"], set(), ""),
        ("an ADR a crate includes is that crate", ["knowledgebase/x/decisions/012-a.md"],
         {"lint", "checks", "conformance", "petshop", "lending"}, "-p x-lib -p x-server"),
        ("a file inside a read directory is that crate", ["assets/fonts/a.ttf"],
         {"lint", "checks"}, "-p x-lonely"),
        ("the panel alone is the panel", ["apps/ui/src/App.tsx"], {"panel"}, ""),
        ("a leaf crate tests itself only", ["crates/lonely/src/lib.rs"],
         {"lint", "checks"}, "-p x-lonely"),
        ("the core reaches the engine and the wasm core", ["crates/core/src/lib.rs"],
         set(FLAGS) - {"panel"}, "-p x-core -p x-lib -p x-server -p x-wasm"),
        ("a dev-dependency reaches tests and stops", ["crates/helper/src/lib.rs"],
         {"lint", "checks", "conformance"}, "-p x-helper -p x-lib"),
        ("a conformance fixture is conformance", ["crates/conformance/fixtures/a.yaml"],
         {"lint", "checks", "conformance"}, ""),
        ("a migration is every crate and the engine tiers", ["migrations/V1__a.sql"],
         {"lint", "checks", "conformance", "petshop", "lending"},
         "--workspace --exclude x-conformance"),
        ("the system suite is the system job", ["tests-system/tests/test_a.py"], {"petshop"}, ""),
        ("the Go SDK is wasm and lending", ["sdk/go/donat.go"], {"wasm", "lending"}, ""),
        ("the chart is deploy.yml's", ["deploy/helm/donat/values.yaml"], set(), ""),
        ("the engine's own metadata is not the chart's", ["deploy/metadata/tables.yaml"],
         {"lint", "checks", "conformance", "petshop", "lending"},
         "--workspace --exclude x-conformance"),
        ("another workflow is read by the checks", [".github/workflows/deploy.yml"], {"checks"}, ""),
        ("release notes run nothing", [".github/release-notes/a.md"], set(), ""),
        ("a deleted file a crate read is that crate", ["specs/gone.md"],
         {"lint", "checks"}, "-p x-lonely"),
        ("a check script is the checks", ["scripts/check_app_tests.py"], {"checks"}, ""),
        ("the Makefile builds the wasm core", ["Makefile"], {"checks", "wasm", "lending"}, ""),
        ("an unknown script is everything", ["scripts/new.sh"], set(FLAGS),
         "--workspace --exclude x-conformance"),
        ("an unknown path is everything", ["newdir/file.txt"], set(FLAGS),
         "--workspace --exclude x-conformance"),
        ("an unknown root file is everything", ["build.rs"], set(FLAGS),
         "--workspace --exclude x-conformance"),
        ("the workflow is everything", [".github/workflows/ci.yml"], set(FLAGS),
         "--workspace --exclude x-conformance"),
        ("the lock file is everything", ["Cargo.lock"], set(FLAGS),
         "--workspace --exclude x-conformance"),
        ("nothing changed is nothing", [], set(), ""),
    ]
    failures = 0
    for name, paths, flags, args in cases:
        sel = select(ws, paths)
        got_args = workspace_args(ws, sel)
        if sel.flags != flags or got_args != args:
            failures += 1
            print(f"FAIL {name}: flags {sorted(sel.flags)} (want {sorted(flags)}), "
                  f"workspace {got_args!r} (want {args!r})")

    # Against this repository: the scan must find the reads that are known to
    # exist, or a path a crate depends on would be treated as prose.
    real = load_workspace(REPO)
    for path, crate in [
        ("knowledgebase/declarative-saas/decisions/012-canonical-catalog-projections-and-persisted-header-capabilities.md",
         "crates/connector-catalog"),
        ("migrations/V20260613222215__donat_cron.sql", "crates/server"),
        ("migrations", "crates/conformance"),
        # Joined onto a root the test computed itself.
        ("scripts/check_connector_source_identity.py", "crates/connector-catalog"),
    ]:
        if crate not in real.reads.get(path, set()):
            failures += 1
            print(f"FAIL the scan does not see {crate} reading {path}")
    sel = select(real, ["crates/server/src/main.rs"])
    if not {"conformance", "petshop", "lending"} <= sel.flags or "wasm" in sel.flags:
        failures += 1
        print(f"FAIL an engine source change selects {sorted(sel.flags)}")
    sel = select(real, ["crates/sqlgen/src/lib.rs"])
    if "-p donat-server" not in workspace_args(real, sel):
        failures += 1
        print("FAIL sqlgen does not reach the server's tests")

    if failures:
        print(f"{failures} self-test case(s) failed")
        return 1
    print(f"self-test: {len(cases)} cases and the repository scan pass")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    github = "--github-output" in argv
    ws = load_workspace(REPO)
    if "--all" in argv:
        sel = Selection(everything=True, flags=set(FLAGS), workspace_all=True,
                        reasons=["a push to main, so everything runs"])
        report(ws, sel, github)
        return 0
    if "--base" not in argv:
        print(__doc__, file=sys.stderr)
        return 2
    base = argv[argv.index("--base") + 1]
    head = argv[argv.index("--head") + 1] if "--head" in argv else "HEAD"
    try:
        paths = changed_paths(base, head, worktree=not github and head == "HEAD")
    except subprocess.CalledProcessError as error:
        sel = Selection(everything=True, flags=set(FLAGS), workspace_all=True,
                        reasons=[f"git could not compare {base}...{head} ({error.stderr.strip()}), so everything runs"])
        report(ws, sel, github)
        return 0
    report(ws, select(ws, paths), github)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
