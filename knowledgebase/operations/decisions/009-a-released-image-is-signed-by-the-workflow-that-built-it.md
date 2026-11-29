---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[operations]]"
---

# A released image is signed by the workflow that built it

## Context

A security review asked for signed images. `.github/workflows/release.yml`
pushed `ghcr.io/donatlabs/donat` and mirrored it to Docker Hub with nothing
attached. An operator could not tell a released image from one pushed by
anyone else holding write access to either registry. The Helm chart
([[008-a-cluster-deployment-is-a-chart-that-refuses-what-the-engine-would]])
installs that image by default, so the gap applied to every chart user. Item
11 of [[platform/research-roadmap-after-agent-features]] had already scoped
this as release CI with no engine change.

The image carries less than it appears to. A syft scan of the published
0.9.0 image found 106 Debian packages and nothing else. The binary records
none of the 611 crates linked into it, and the panel is built files with no
`package.json`.

## Decision

`release.yml` gains a `sign` job that runs after `manifest`. It holds the
only OIDC token in the workflow and checks out nothing. For each registry the
image went to, it resolves the digest of the multi-platform index and does
four things:

- signs that digest with keyless cosign (v3). The signature uses a Fulcio
  certificate for the workflow's GitHub identity and is recorded in Rekor.
- attests SPDX SBOMs with `cosign attest --type spdxjson`. There is one per
  platform from syft over the image, which covers the OS packages. A
  separate job with no token adds two from the tagged checkout:
  `Cargo.lock` and `apps/ui/package-lock.json`, the inputs the Dockerfile
  builds from.
- records SLSA build provenance with `actions/attest-build-provenance`, both
  in the registry and in the repository's attestations.
- hands the SBOMs to `release-assets`, which attaches them to the GitHub
  release with the verification section from
  `.github/release-notes/verify-image.md`. A tag without a release gets a
  draft, because a person publishes release notes. An existing release
  keeps its text and gains the section once.

Operators verify against two regexes, declared once in the workflow
(`SIGNER_IDENTITY_REGEXP`, `SIGNER_ISSUER_REGEXP`). The identity is
`release.yml` in `donatlabs/donat` at a `vMAJOR.MINOR.PATCH` tag, and the
issuer is GitHub's. The chart README and the release notes quote both
verbatim. The smoke job runs the documented `cosign verify`,
`cosign verify-attestation` and `gh attestation verify` with no registry
credentials. A release whose signature an operator could not check therefore
fails before anyone uses it.

`scripts/check_release_signing.py` runs on every CI build. In any workflow
that pushes an image, it refuses:

- a push not followed through `needs` by a job that signs keylessly by
  digest and attests an SBOM and provenance with `id-token: write`;
- a registry the signing job never names;
- an action not pinned by commit;
- regexes that accept a branch, a pull request, another workflow or another
  repository;
- documentation that does not quote the regexes.

Every action in `release.yml` is now pinned by commit. A moved tag in the
signing job would run someone else's code with this repository's signature.

## Alternatives

| Option | Why Not |
|--------|---------|
| A long-lived cosign key in a secret | A key can leak and then signs anything, forever, until someone notices and rotates it. Keyless ties each signature to one workflow run and logs it publicly. |
| Only buildx's built-in `--sbom` / `--provenance` | These are BuildKit attestations in the index, unsigned by cosign. They also carry the same OS-packages-only SBOM. Buildx keeps its default provenance; the signed artefacts are the ones above. |
| `cargo auditable build` in the Dockerfile, so the image SBOM lists the crates actually linked | More precise, but CI never builds the Dockerfile on a pull request. The change would first run at a release, untested. It is the better follow-up once an image build runs in CI. |
| Sign by tag | A tag can be moved after signing. The signature is over the digest the registry serves. |
| Let the documented identity also accept `refs/heads/*` | Then a manual `workflow_dispatch` from any branch would publish a `latest` that verifies as a release. Those runs are signed under their branch identity, and the documented command refuses them. |
| Pin every workflow's actions by commit in this change | Only `release.yml` holds an OIDC token and pushes images. The other workflows keep major-version tags, and the gate applies the rule to any workflow that starts pushing. |

## Consequences

An operator can check a release before installing it, pin the verified digest
in `image.digest`, and enforce the same identity with an admission controller
(Sigstore policy-controller, Kyverno). The chart ships none. A new registry, a
new pushing job or an unpinned action fails CI, not a release.

What this does not cover:

- **Images before 0.10.0** are unsigned and stay so.
- **Who may cut a release.** Anyone who can push a `v*` tag gets a valid
  signature. `cut-release.yml` refuses a tag on a red commit, but tag
  protection is a repository setting outside this change.
- **The base images** (`rust:1-bookworm`, `node:22-bookworm-slim`,
  `debian:bookworm-slim`) are pulled by tag, and their signatures are not
  checked. The OS-package SBOM records what they contained.
- **The lockfile SBOMs are supersets.** They include every workspace crate,
  dev dependencies and the panel's build tools, so a scanner finds more than
  ships. That costs false positives and misses nothing.
- **Manual dispatches** publish `latest` under a branch identity that the
  documented command refuses by design.
- **Verification needs cosign 3.** Signatures use the Sigstore bundle format
  that cosign 3 writes by default.
- **Not proven end to end yet.** Workflow syntax, the check script, the syft
  commands, the `imagetools` expressions and the identity-regex shape were
  verified offline. The regex shape was checked against a real keyless
  signature from another project's tag-triggered `release.yml`. The first
  tagged release is the first time `sign`, `release-assets` and the smoke's
  verification steps run.
