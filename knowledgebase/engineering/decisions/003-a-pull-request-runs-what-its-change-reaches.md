---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[engineering]]"
---

# A pull request runs what its change reaches, and main runs everything

## Context

Every pull request ran the whole CI fleet. Two jobs set the wall clock: the
full Postgres reference conformance (about 11 minutes, 673 s of it in one
`cargo test -p donat-conformance` step) and the Petshop system tests (about 11
minutes, 541 s in one `pytest` step). The release builds wait for both, so
a pull request that only edited an ADR or a panel screen waited about
fifteen minutes for results that could not have changed.

How large engineering organisations handle this:

- **Dependency-graph selection** (Google's TAP over Bazel, Nx/Turborepo
  `affected`): a change selects the targets that depend on what it touched.
  It is exact when the build graph declares every input, and the graph is
  already there.
- **Predictive selection** (Meta): a model trained on past failures picks the
  tests likely to fail. It needs history and infrastructure this repository
  does not have.
- **Coverage-based selection** (`cargo-difftests`, Microsoft's TIA): a test
  runs if it executed a changed line. It cannot see what a test reads at run
  time — migrations, fixtures, YAML metadata, `include_str!` — and that is
  most of what this engine's tests are about.

All of them keep a full run after merge as the net under the selection.

Within one job, the slow steps are waiting on engines, not on CPU: splitting
them across runners shortens them about linearly.

## Decision

**Selection by the dependency graph and named paths, superset by
construction.** `scripts/affected.py` reads the paths a pull request touches
and answers, for each expensive job, whether the change can reach it:

- a file under `crates/<dir>/` is that crate; what is affected is the crate
  and everything that depends on it in Cargo's graph, read from the manifests.
  A normal or build dependency carries a change onwards; a dev-dependency
  reaches the dependent's tests and stops;
- a file a crate reads from outside its own directory (an `include_str!` of an
  ADR, `workspace_root().join("migrations")`, a check script a test runs) is
  that crate too, found by scanning the sources on every run rather than by a
  list kept by hand — including a file the change deletes, which the source
  still names;
- a moved file counts at both ends (`git diff --no-renames`): a migration
  moved under `docs/` is a migration removed;
- a few top-level directories are named with the jobs they feed (`apps/ui/` →
  the panel job; `migrations/`, `examples/` → every crate's tests and every
  engine tier; `knowledgebase/`, `docs/` → nothing);
- **a path that matches nothing named runs everything**, and so does a change
  to `Cargo.toml`, `Cargo.lock`, the toolchain, the workflow or the selection
  script. An unclassified directory costs time, never coverage.

A push to `main` runs every job. What a pull request skipped is run on the
commit it becomes, and a skip that should not have happened shows up there,
on one commit, as a regression to bisect. The workflow's `changes` job writes
its reasons to the run summary; `make affected` prints the same thing
locally, including uncommitted work.

**Sharding the two long jobs.** The reference conformance run is built once
(`conformance-build`: the engine and the `it` and `system` test binaries,
uploaded as an artifact) and run in four shards that need no toolchain.
`scripts/conformance_shard.py` lists each binary's tests, sorts them, and gives
shard *i* every *n*-th name, so the shards agree without coordination, each
test runs exactly once, and every suite is spread over all shards. The
Petshop suite runs in three shards, each with stands of its own, selected by
`PETSHOP_SHARD` in `tests-system/conftest.py`; the store-integrity tests, which
check everything a stand accumulated, run in every shard over that shard's
stand rather than being split. Those shards build their own
engine instead of waiting for `conformance-build`: with a warm cache that is
quicker than the queue.

**Gates check the selection, not only the result.** A skipped job reports
success in GitHub Actions. The conformance gate therefore requires every leg
to have succeeded when the change reaches the engine and to have been skipped
when it does not; `ci_matrix_covers_backend_registry` asserts that the shard
count in the matrix and in the command agree, that both binaries are run, and
that the gate waits for the build and the shards. The backend matrix itself
(multi-backend ADR 006) is unchanged: when conformance is selected, every
backend leg runs.

## Alternatives

| Option | Why Not |
|--------|---------|
| cargo-nextest `--partition` with `nextest archive` | nextest runs every test in its own process. The harness builds one Postgres template per process (about two seconds, partly behind a lock on `CREATE EXTENSION postgis`), so 650 processes would pay for it 650 times and leave 650 templates behind. libtest with an exact name list per shard keeps one process per shard and needs no new tool. |
| Coverage-based selection (cargo-difftests, testtrim) | Blind to what tests read at run time — migrations, fixtures, metadata, examples — which is where most behaviour here is declared. |
| GitHub's `paths:` / `paths-ignore:` filters on the workflow | Whole-workflow granularity, and a workflow that does not run leaves no result; it cannot say "the panel job only". |
| A `dorny/paths-filter` action with globs | Globs cannot follow the crate graph, and a third-party action would see the token; the script is a hundred lines of standard library Python with a self-test. |
| Selection on `main` as well | The full run on main is the net that makes a superset-by-reasoning safe to use. Removing it turns every selection bug into a silent hole. |
| Sharding by suite module | Suites differ in cost by an order of magnitude; round-robin by test name balances without a timing file to maintain. |

## Consequences

A documentation-only or panel-only pull request finishes in a few minutes;
one that touches a leaf crate runs that crate's tests and lint; one that
touches the engine runs the engine tiers, with the two long jobs now about a
third of their length on the critical path. CI uses more runners at once (one
build, four conformance shards, three Petshop shards), each shorter.

The cost is a classification to keep honest. A new top-level directory runs
everything until someone names it, which is the safe direction. A crate that
starts reading a file outside itself through a path built at run time is
invisible to the scan; the named `ENGINE_INPUTS` cover the known cases
(migrations, examples, the engine's own metadata), and the full run on main
catches the rest one commit late. A selection bug is a script fix with a
self-test case, on the lowest rung (engineering ADR 001).
