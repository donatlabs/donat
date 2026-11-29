## Verifying the image

`ghcr.io/donatlabs/donat:@VERSION@` is the index `@DIGEST@`. This
repository's release workflow signed it keylessly with cosign at this tag. It
carries SLSA build provenance and SPDX SBOMs, attached to this release as
files and to the image as signed attestations. There is one SBOM per platform
for the image's operating-system packages, and one each for `Cargo.lock` and
the panel's `package-lock.json`. The lockfile SBOMs include development and
build-only dependencies. With cosign 3:

```sh
cosign verify ghcr.io/donatlabs/donat@@DIGEST@ \
  --certificate-identity-regexp '^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$' \
  --certificate-oidc-issuer-regexp '^https://token\.actions\.githubusercontent\.com$'

cosign verify-attestation ghcr.io/donatlabs/donat@@DIGEST@ --type spdxjson \
  --certificate-identity-regexp '^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$' \
  --certificate-oidc-issuer-regexp '^https://token\.actions\.githubusercontent\.com$'

gh attestation verify oci://ghcr.io/donatlabs/donat@@DIGEST@ --repo donatlabs/donat \
  --cert-identity-regex '^https://github\.com/donatlabs/donat/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$'
```

The Docker Hub mirror (`docker.io/partyproject/donat`) is signed the same
way, over its own digest. Pin the digest in a deployment (`image.digest` in
the Helm chart): a tag can be moved.
