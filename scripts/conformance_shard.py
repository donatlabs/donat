#!/usr/bin/env python3
"""Run one shard of the conformance suites from already-built test binaries.

    conformance_shard.py --shard <i>/<n> [--threads <t>] <test-binary>...
    conformance_shard.py --self-test

The full Postgres conformance run is the longest job in CI, and almost all of
it is waiting on engines. CI builds the test binaries once and hands them to
<n> jobs; each runs this with its own <i>.

Every shard asks each binary for its whole test list (`--list`), sorts it, and
keeps every n-th name starting at the i-th. So the shards agree on the split
without talking to each other, each test lands in exactly one of them, and the
tests of one suite are spread over all of them rather than piled into one —
which is what keeps the shards about the same length without a timing file.

The split is by test, not by process, for a reason the harness owns: it builds
one Postgres template per test process (about two seconds, partly behind a
lock), so each shard runs each binary as one libtest process with the chosen
names, and pays for that template once. A runner that starts a process per
test, as cargo-nextest does, would pay for it 650 times.

Outside cargo, a test binary gets only what cargo would have set up for it.
This runs it in the crate directory, as `cargo test` does. The harness takes
its paths from `env!("CARGO_MANIFEST_DIR")`, fixed when the binary was built,
which is why the build and the shards must check out to the same path — on
GitHub's runners they do.
"""

from __future__ import annotations

import subprocess
import sys
from pathlib import Path

CRATE = Path(__file__).resolve().parent.parent / "crates" / "conformance"


def parse_list(output: str) -> list[str]:
    """Test names from libtest's `--list` output (`<name>: test` lines)."""
    names = []
    for line in output.splitlines():
        if line.endswith(": test"):
            names.append(line[: -len(": test")])
    return names


def pick(names: list[str], index: int, count: int) -> list[str]:
    """The names shard `index` (1-based) of `count` runs."""
    return [name for position, name in enumerate(sorted(names)) if position % count == index - 1]


def parse_shard(value: str) -> tuple[int, int]:
    index, _, count = value.partition("/")
    i, n = int(index), int(count)
    if not 1 <= i <= n:
        raise ValueError(f"shard {value}: want <i>/<n> with 1 <= i <= n")
    return i, n


def run(binaries: list[str], index: int, count: int, threads: int) -> int:
    failed = []
    for binary in binaries:
        path = str(Path(binary).resolve())
        listing = subprocess.run(
            [path, "--list"], cwd=CRATE, check=True, capture_output=True, text=True
        ).stdout
        names = parse_list(listing)
        if not names:
            # A binary with no tests is a broken build, not an empty shard.
            print(f"{binary}: lists no tests", file=sys.stderr)
            return 1
        mine = pick(names, index, count)
        print(f"== {Path(binary).name}: shard {index}/{count} runs {len(mine)} of {len(names)} tests", flush=True)
        if not mine:
            continue
        result = subprocess.run(
            [path, "--exact", f"--test-threads={threads}", *mine], cwd=CRATE
        )
        if result.returncode != 0:
            failed.append(Path(binary).name)
    if failed:
        print(f"failed: {', '.join(failed)}", file=sys.stderr)
        return 1
    return 0


def self_test() -> int:
    failures = 0
    listing = "a::one: test\nb::two: test\nc::three: test\na::four: test\nbench: bench\n\n4 tests, 1 benchmark\n"
    names = parse_list(listing)
    if names != ["a::one", "b::two", "c::three", "a::four"]:
        failures += 1
        print(f"FAIL parse_list: {names}")
    for count in (1, 2, 3, 5):
        shards = [pick(names, i, count) for i in range(1, count + 1)]
        flat = sorted(n for shard in shards for n in shard)
        if flat != sorted(names):
            failures += 1
            print(f"FAIL {count} shards do not cover every test exactly once: {shards}")
        sizes = [len(s) for s in shards]
        if max(sizes) - min(sizes) > 1:
            failures += 1
            print(f"FAIL {count} shards are uneven: {sizes}")
    if pick(names, 1, 2) != pick(list(reversed(names)), 1, 2):
        failures += 1
        print("FAIL the split depends on the order the binary lists its tests")
    for bad in ("0/3", "4/3", "3"):
        try:
            parse_shard(bad)
        except ValueError:
            continue
        failures += 1
        print(f"FAIL shard {bad!r} accepted")
    if failures:
        return 1
    print("self-test: parsing, coverage, balance and order independence pass")
    return 0


def main(argv: list[str]) -> int:
    if "--self-test" in argv:
        return self_test()
    if "--shard" not in argv:
        print(__doc__, file=sys.stderr)
        return 2
    args = list(argv)
    at = args.index("--shard")
    index, count = parse_shard(args[at + 1])
    del args[at : at + 2]
    threads = 4
    if "--threads" in args:
        at = args.index("--threads")
        threads = int(args[at + 1])
        del args[at : at + 2]
    if not args:
        print("no test binaries given", file=sys.stderr)
        return 2
    return run(args, index, count, threads)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
