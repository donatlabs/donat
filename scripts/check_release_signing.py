#!/usr/bin/env python3
"""An image this repository publishes is signed, and the documented check accepts it.

    check_release_signing.py [<repo-root>]
    check_release_signing.py --self-test

The release workflow signs every image it pushes (keyless cosign), attaches
an SBOM as a signed attestation and records SLSA build provenance. Operators
verify with a cosign command in the Helm chart's README and in every release's
notes. See `knowledgebase/operations/decisions/009-*`. Each part can stop
being true without anything failing at the time: a new job that mirrors the
image to another registry, a push step added to some other workflow, a tag
moved under an unpinned action, a README whose regex no longer matches the
workflow's certificate. Nobody notices until an operator's verification
fails, or passes for the wrong image.

For every workflow under `.github/workflows/` that pushes an image (a
`docker push`, a `buildx --push` or `imagetools create`, `crane`, `skopeo
copy`, `oras push`, or a build/bake action told to push), this refuses:

1. **No signing job.** Some job must run keyless `cosign sign` on a digest
   (`image@digest`, never a tag; no `--key`, no `--tlog-upload=false`), run
   `cosign attest` with an SPDX or CycloneDX SBOM, and use
   `actions/attest-build-provenance`. That job's own `permissions` must grant
   `id-token: write`.
2. **A push the signing job does not follow.** Every job that pushes must be
   that job, or come before it through `needs`. Otherwise the push can run,
   and fail to be signed, without anything noticing.
3. **A registry the signing job does not name.** Every image repository a
   push step names, by `env` variable or literally, must also appear in the
   signing job.
4. **An action not pinned by commit.** Every `uses:` in the workflow, since
   the signing job's OIDC token is this repository's signature.

The signing workflow also declares `SIGNER_IDENTITY_REGEXP` and
`SIGNER_ISSUER_REGEXP`. These must accept this workflow at a version tag, and
refuse a branch, a pull request, another workflow and another repository.
Its smoke must run `cosign verify` with them. Every operator-facing document
in `DOCS` must quote both verbatim.
"""

from __future__ import annotations

import re
import sys
import tempfile
from pathlib import Path

try:
    import yaml
except ImportError:  # pragma: no cover - the CI job installs it
    print("check_release_signing.py needs PyYAML (pip install pyyaml)", file=sys.stderr)
    sys.exit(2)

# The repository the published images are signed as. A fork that releases
# under its own name changes this line along with the regexes it checks.
REPOSITORY = "donatlabs/donat"

# Where an operator reads the verification command.
DOCS = (
    "deploy/helm/donat/README.md",
    ".github/release-notes/verify-image.md",
)

GITHUB_ISSUER = "https://token.actions.githubusercontent.com"

PINNED = re.compile(r"@[0-9a-f]{40}$")

# Shell that pushes to a registry.
PUSH_COMMANDS = re.compile(
    r"\bdocker\s+push\b"
    r"|\bpodman\s+push\b|\bbuildah\s+push\b"
    r"|\bdocker\s+(?:buildx\s+)?build\b[^\n]*--push\b"
    r"|\bimagetools\s+create\b"
    r"|\bdocker\s+manifest\s+push\b"
    r"|\bcrane\s+(?:push|copy|cp|append|mutate|tag)\b"
    r"|\bskopeo\s+copy\b"
    r"|\boras\s+(?:push|copy|cp)\b"
    r"|\bko\s+(?:build|publish|apply|resolve)\b"
)
# Actions that push when told to.
PUSH_ACTIONS = ("docker/build-push-action", "docker/bake-action")
ALWAYS_PUSH_ACTIONS = ("redhat-actions/push-to-registry",)

# `registry.tld/owner/name`, as a value in `env:` or written into a command.
IMAGE_REPO = re.compile(r"\b((?:[a-z0-9-]+\.)+[a-z]{2,}(?::\d+)?/[a-z0-9._-]+(?:/[a-z0-9._-]+)+)")

COSIGN_SIGN = re.compile(r"\bcosign\s+sign\b(?!-)")
COSIGN_ATTEST_SBOM = re.compile(r"\bcosign\s+attest\b[^\n]*--type[ =](?:spdxjson|spdx|cyclonedx)\b")
PROVENANCE_ACTION = "actions/attest-build-provenance"


def _text(value) -> str:
    if value is None:
        return ""
    if isinstance(value, dict):
        return "\n".join(f"{k}: {_text(v)}" for k, v in value.items())
    if isinstance(value, list):
        return "\n".join(_text(v) for v in value)
    return str(value)


def step_pushes(step: dict) -> bool:
    run = step.get("run")
    if isinstance(run, str) and PUSH_COMMANDS.search(run):
        return True
    uses = str(step.get("uses", ""))
    action = uses.split("@", 1)[0]
    if action in ALWAYS_PUSH_ACTIONS:
        return True
    if action in PUSH_ACTIONS:
        with_ = step.get("with") or {}
        if str(with_.get("push", "")).strip().lower() == "true":
            return True
        if re.search(r"\bpush\s*=\s*true\b", str(with_.get("outputs", ""))):
            return True
    return False


def image_envs(workflow: dict, job: dict) -> dict[str, str]:
    """`env` names whose value is an image repository, workflow- and job-level."""
    found = {}
    for env in (workflow.get("env") or {}, job.get("env") or {}):
        for name, value in env.items():
            if isinstance(value, str) and IMAGE_REPO.fullmatch(value.strip()):
                found[name] = value.strip()
    return found


def env_referenced(name: str, text: str) -> bool:
    return bool(re.search(rf"(?:\benv\.{name}\b|\$\{{?{name}\b)", text))


def ancestors(jobs: dict, name: str) -> set[str]:
    """Every job `name` waits for, directly or not."""
    seen: set[str] = set()
    stack = [name]
    while stack:
        needs = (jobs.get(stack.pop()) or {}).get("needs") or []
        if isinstance(needs, str):
            needs = [needs]
        for need in needs:
            if need not in seen:
                seen.add(need)
                stack.append(need)
    return seen


def grants_id_token(job: dict) -> bool:
    perms = job.get("permissions")
    return isinstance(perms, dict) and str(perms.get("id-token", "")) == "write"


def signing_problems(job: dict) -> list[str]:
    """What keeps a job from being the signing job; empty when it is one."""
    steps = job.get("steps") or []
    runs = [s.get("run", "") for s in steps if isinstance(s.get("run"), str)]
    sign_runs = [r for r in runs if COSIGN_SIGN.search(r)]
    missing = []
    if not sign_runs:
        missing.append("runs no `cosign sign`")
    if not any(COSIGN_ATTEST_SBOM.search(r) for r in runs):
        missing.append("attests no SBOM (`cosign attest --type spdxjson|cyclonedx`)")
    if not any(str(s.get("uses", "")).startswith(PROVENANCE_ACTION + "@") for s in steps):
        missing.append(f"records no build provenance (`{PROVENANCE_ACTION}`)")
    if not grants_id_token(job):
        missing.append("does not grant itself `permissions: id-token: write`")
    for run in sign_runs:
        if re.search(r"\bcosign\s+sign\b[^\n]*--key\b", run):
            missing.append("signs with `--key` (releases are signed keylessly)")
        if re.search(r"--tlog-upload[ =]false", run):
            missing.append("skips the transparency log (`--tlog-upload=false`)")
        if not re.search(r"@(?:\$|sha256:)", run):
            missing.append("does not sign by digest (`image@digest`)")
    return missing


def check_workflow(path: Path, workflow: dict) -> tuple[list[str], bool]:
    """Problems in one workflow, and whether it pushes an image."""
    jobs = workflow.get("jobs") or {}
    pushing = {}
    for name, job in jobs.items():
        steps = [s for s in (job or {}).get("steps") or [] if isinstance(s, dict)]
        push_steps = [s for s in steps if step_pushes(s)]
        if push_steps:
            pushing[name] = push_steps
    if not pushing:
        return [], False

    problems = []
    for name, job in jobs.items():
        for step in (job or {}).get("steps") or []:
            uses = str((step or {}).get("uses", ""))
            if uses and not uses.startswith("./") and not PINNED.search(uses):
                problems.append(
                    f"{path}: job `{name}` uses `{uses}`: a workflow that publishes an image "
                    "pins every action by its full commit SHA (`owner/action@<sha> # vX.Y.Z`)"
                )

    signers = {name: job for name, job in jobs.items() if not signing_problems(job or {})}
    if not signers:
        near = [(n, signing_problems(j or {})) for n, j in jobs.items()]
        near = [(n, p) for n, p in near if not any("runs no `cosign sign`" == x for x in p)]
        detail = "; ".join(f"`{n}` {', '.join(p)}" for n, p in near) or "no job runs `cosign sign`"
        problems.append(
            f"{path}: pushes an image ({', '.join(f'`{n}`' for n in sorted(pushing))}) "
            f"but no job signs it — {detail}"
        )
        return problems, True

    for name, push_steps in sorted(pushing.items()):
        followers = [s for s, _ in signers.items() if s == name or name in ancestors(jobs, s)]
        if not followers:
            problems.append(
                f"{path}: job `{name}` pushes an image, and no signing job "
                f"({', '.join(f'`{s}`' for s in sorted(signers))}) needs it — "
                "add it to the signing job's `needs`, or its push goes out unsigned"
            )
            continue
        job = jobs[name] or {}
        envs = image_envs(workflow, job)
        push_text = "\n".join(_text(s.get("run")) + "\n" + _text(s.get("with")) for s in push_steps)
        named = {f"`{v}` (${k})": k for k, v in envs.items() if env_referenced(k, push_text)}
        literal = set(IMAGE_REPO.findall(push_text)) - set(envs.values())
        for follower in followers:
            fjob = jobs[follower] or {}
            sign_text = _text(fjob.get("steps")) + "\n" + _text(fjob.get("env"))
            for label, var in named.items():
                if not env_referenced(var, sign_text):
                    problems.append(
                        f"{path}: job `{name}` pushes to {label}, which the signing job "
                        f"`{follower}` never names — every registry an image goes to is signed"
                    )
            for repo in sorted(literal):
                if repo not in sign_text:
                    problems.append(
                        f"{path}: job `{name}` pushes to `{repo}`, which the signing job "
                        f"`{follower}` never names — every registry an image goes to is signed"
                    )
    return problems, True


def identity_problems(where: str, identity: str, issuer: str, workflow_file: str) -> list[str]:
    """The regexes accept this workflow at a release tag, and nothing near it."""
    try:
        ident = re.compile(identity)
        iss = re.compile(issuer)
    except re.error as exc:
        return [f"{where}: SIGNER_* does not compile: {exc}"]
    base = f"https://github.com/{REPOSITORY}/.github/workflows/{workflow_file}"
    problems = []
    for accepted in (f"{base}@refs/tags/v1.2.3", f"{base}@refs/tags/v10.0.12"):
        if not ident.search(accepted):
            problems.append(f"{where}: SIGNER_IDENTITY_REGEXP refuses `{accepted}`, which a release is signed as")
    refused = (
        f"{base}@refs/heads/main",
        f"{base}@refs/pull/1/merge",
        f"{base}@refs/tags/v1.2.3-evil",
        f"https://github.com/{REPOSITORY}/.github/workflows/ci.yml@refs/tags/v1.2.3",
        f"https://github.com/{REPOSITORY}-fork/.github/workflows/{workflow_file}@refs/tags/v1.2.3",
        f"https://github.com/someone/{REPOSITORY.split('/')[1]}/.github/workflows/{workflow_file}@refs/tags/v1.2.3",
        f"https://evil.example/{REPOSITORY}/.github/workflows/{workflow_file}@refs/tags/v1.2.3",
        f"x{base}@refs/tags/v1.2.3",
    )
    for wrong in refused:
        if ident.search(wrong):
            problems.append(f"{where}: SIGNER_IDENTITY_REGEXP accepts `{wrong}`; anchor it to this workflow at a version tag")
    if not iss.search(GITHUB_ISSUER):
        problems.append(f"{where}: SIGNER_ISSUER_REGEXP refuses GitHub's issuer `{GITHUB_ISSUER}`")
    for wrong in (GITHUB_ISSUER + ".evil.example", "https://accounts.google.com", "https://evil.example/" + GITHUB_ISSUER):
        if iss.search(wrong):
            problems.append(f"{where}: SIGNER_ISSUER_REGEXP accepts `{wrong}`; anchor it")
    return problems


def check_repo(root: Path) -> list[str]:
    problems = []
    signing_workflows = []
    for path in sorted((root / ".github" / "workflows").glob("*.y*ml")):
        rel = path.relative_to(root)
        try:
            workflow = yaml.safe_load(path.read_text(encoding="utf-8")) or {}
        except yaml.YAMLError as exc:
            problems.append(f"{rel}: not YAML: {exc}")
            continue
        found, pushes = check_workflow(rel, workflow)
        problems.extend(found)
        if pushes:
            signing_workflows.append((rel, workflow))

    for rel, workflow in signing_workflows:
        env = workflow.get("env") or {}
        identity, issuer = env.get("SIGNER_IDENTITY_REGEXP"), env.get("SIGNER_ISSUER_REGEXP")
        if not identity or not issuer:
            problems.append(
                f"{rel}: publishes an image but declares no top-level `SIGNER_IDENTITY_REGEXP` / "
                "`SIGNER_ISSUER_REGEXP` — the identity operators verify against"
            )
            continue
        problems.extend(identity_problems(str(rel), identity, issuer, rel.name))

        verified = False
        for job in (workflow.get("jobs") or {}).values():
            for step in (job or {}).get("steps") or []:
                run = (step or {}).get("run")
                if isinstance(run, str) and re.search(r"\bcosign\s+verify\b", run) \
                        and env_referenced("SIGNER_IDENTITY_REGEXP", run) \
                        and env_referenced("SIGNER_ISSUER_REGEXP", run):
                    verified = True
        if not verified:
            problems.append(
                f"{rel}: no step runs `cosign verify` with $SIGNER_IDENTITY_REGEXP and "
                "$SIGNER_ISSUER_REGEXP — the documented command is never exercised"
            )

        for doc in DOCS:
            doc_path = root / doc
            if not doc_path.is_file():
                problems.append(f"{doc}: missing — operators read the verification command here")
                continue
            text = doc_path.read_text(encoding="utf-8")
            for flag, value in (
                ("--certificate-identity-regexp", identity),
                ("--certificate-oidc-issuer-regexp", issuer),
            ):
                if f"{flag} '{value}'" not in text:
                    problems.append(
                        f"{doc}: does not quote `{flag} '{value}'` from {rel} — "
                        "an operator's command would not check what the release signs"
                    )
    return problems


# ---------------------------------------------------------------------------
# Self-test
# ---------------------------------------------------------------------------

SHA = "0123456789abcdef0123456789abcdef01234567"
IDENTITY = r"^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$"
ISSUER = r"^https://token\.actions\.githubusercontent\.com$"

GOOD = f"""
on: {{push: {{tags: ["v*"]}}}}
permissions: {{}}
env:
  GHCR_IMAGE: ghcr.io/donatlabs/donat
  DOCKERHUB_IMAGE: docker.io/partyproject/donat
  SIGNER_IDENTITY_REGEXP: '{IDENTITY}'
  SIGNER_ISSUER_REGEXP: '{ISSUER}'
jobs:
  build:
    runs-on: ubuntu-latest
    permissions: {{contents: read, packages: write}}
    steps:
      - uses: actions/checkout@{SHA} # v4
      - uses: docker/build-push-action@{SHA} # v6
        with:
          outputs: type=image,name=${{{{ env.GHCR_IMAGE }}}},push-by-digest=true,push=true
  manifest:
    needs: build
    runs-on: ubuntu-latest
    steps:
      - run: docker buildx imagetools create -t x $(printf "${{GHCR_IMAGE}}@sha256:%s " *)
      - run: docker buildx imagetools create -t "${{tag/${{GHCR_IMAGE}}/${{DOCKERHUB_IMAGE}}}}" "$tag"
  sign:
    needs: manifest
    runs-on: ubuntu-latest
    permissions: {{id-token: write, packages: write, attestations: write}}
    steps:
      - uses: sigstore/cosign-installer@{SHA} # v4
      - run: |
          refs=("${{GHCR_IMAGE}}@${{GHCR_DIGEST}}" "${{DOCKERHUB_IMAGE}}@${{DOCKERHUB_DIGEST}}")
          for ref in "${{refs[@]}}"; do
            cosign sign --yes "$ref"
            cosign attest --yes --type spdxjson --predicate sbom.json "$ref"
          done
      - uses: actions/attest-build-provenance@{SHA} # v4
        with: {{subject-name: x, subject-digest: y, push-to-registry: true}}
  smoke:
    needs: sign
    runs-on: ubuntu-latest
    steps:
      - run: cosign verify x --certificate-identity-regexp "$SIGNER_IDENTITY_REGEXP" --certificate-oidc-issuer-regexp "$SIGNER_ISSUER_REGEXP"
"""

DOC = (
    f"cosign verify ghcr.io/donatlabs/donat:1.2.3 \\\n"
    f"  --certificate-identity-regexp '{IDENTITY}' \\\n"
    f"  --certificate-oidc-issuer-regexp '{ISSUER}'\n"
)

CI_ONLY = """
on: [push]
jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: docker compose -f docker-compose.conformance.yml up -d --wait postgres
      - run: git push origin "$tag"
"""


def _repo(root: Path, files: dict[str, str]) -> Path:
    base = {
        ".github/workflows/release.yml": GOOD,
        ".github/workflows/ci.yml": CI_ONLY,
        DOCS[0]: DOC,
        DOCS[1]: DOC,
    }
    base.update(files)
    for rel, body in base.items():
        if body is None:
            continue
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(body, encoding="utf-8")
    return root


def self_test() -> int:
    wf = ".github/workflows/release.yml"
    cases = [
        ("signed, documented, pinned", {}, 0),
        ("a workflow that pushes nothing needs nothing", {wf: CI_ONLY}, 0),
        ("build-push without push is not a push", {wf: CI_ONLY + "      - uses: docker/build-push-action@v6\n        with: {push: false}\n"}, 0),
        ("signing job removed", {wf: GOOD.split("  sign:")[0] + "  smoke:" + GOOD.split("  smoke:")[1]}, None),
        ("no id-token permission", {wf: GOOD.replace("id-token: write, ", "")}, None),
        ("signed with a key", {wf: GOOD.replace("cosign sign --yes", "cosign sign --key k.pem --yes")}, None),
        ("transparency log skipped", {wf: GOOD.replace("cosign sign --yes", "cosign sign --tlog-upload=false --yes")}, None),
        ("signed by tag", {wf: GOOD.replace('"${GHCR_IMAGE}@${GHCR_DIGEST}" "${DOCKERHUB_IMAGE}@${DOCKERHUB_DIGEST}"', '"${GHCR_IMAGE}:latest" "${DOCKERHUB_IMAGE}:latest"')}, None),
        ("no SBOM attestation", {wf: GOOD.replace("cosign attest --yes --type spdxjson --predicate sbom.json \"$ref\"", "true")}, None),
        ("no provenance", {wf: GOOD.replace("actions/attest-build-provenance", "actions/upload-artifact")}, None),
        ("action pinned by tag", {wf: GOOD.replace(f"actions/checkout@{SHA}", "actions/checkout@v4")}, 1),
        ("a new push job the signer does not need", {wf: GOOD + "  mirror:\n    needs: build\n    runs-on: ubuntu-latest\n    steps:\n      - run: crane copy ${GHCR_IMAGE}@x quay.io/donat/donat\n"}, None),
        ("a mirror to a registry the signer never names", {wf: GOOD.replace("DOCKERHUB_IMAGE: docker.io/partyproject/donat", "DOCKERHUB_IMAGE: docker.io/partyproject/donat\n  QUAY_IMAGE: quay.io/donat/donat").replace('"$tag"\n  sign:', '"$tag"\n      - run: docker buildx imagetools create -t "${QUAY_IMAGE}:1" "$tag"\n  sign:')}, 1),
        ("a literal registry the signer never names", {wf: GOOD.replace('"$tag"\n  sign:', '"$tag"\n      - run: skopeo copy docker://a docker://quay.io/donat/donat:1\n  sign:')}, 1),
        ("a push step in another workflow", {".github/workflows/other.yml": CI_ONLY.replace("git push origin", "docker push ghcr.io/donatlabs/donat:$tag #")}, None),
        ("identity accepts a branch", {wf: GOOD.replace("@refs/tags/v[0-9]+\\.[0-9]+\\.[0-9]+$", "@refs/.*$")}, None),
        ("identity unanchored", {wf: GOOD.replace("'^https://github", "'https://github")}, None),
        ("identity names another workflow", {wf: GOOD.replace("release\\.yml@", "build\\.yml@")}, None),
        ("issuer unanchored", {wf: GOOD.replace("githubusercontent\\.com$'", "githubusercontent\\.com'")}, None),
        ("README quotes an old identity", {DOCS[0]: DOC.replace("v[0-9]+", "v.*", 1)}, 1),
        ("release notes template missing", {DOCS[1]: None}, 1),
        ("smoke does not run the documented command", {wf: GOOD.replace('cosign verify x --certificate-identity-regexp "$SIGNER_IDENTITY_REGEXP"', "cosign verify x --certificate-identity-regexp foo")}, 1),
        ("identity not declared", {wf: GOOD.replace("  SIGNER_IDENTITY_REGEXP:", "  OTHER:")}, None),
    ]
    failed = 0
    for name, files, expected in cases:
        with tempfile.TemporaryDirectory() as tmp:
            problems = check_repo(_repo(Path(tmp), files))
        got = len(problems)
        ok = got > 0 if expected is None else got == expected
        if not ok:
            failed += 1
            want = "at least one" if expected is None else str(expected)
            print(f"self-test FAILED: {name}: expected {want} problem(s), got {got}")
            for p in problems:
                print(f"    {p}")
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
    print("release signing ok")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
