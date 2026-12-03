## Upgrading

The serving engine runs no DDL. Before the new version starts, apply the
engine's own migrations (shipped in the image), then check the metadata against
the schema as it now is:

```sh
docker run --rm --env-file .env ghcr.io/donatlabs/donat:@VERSION@ \
  migrate --migrations-dir /usr/share/donat/migrations
docker run --rm --env-file .env -v "$PWD/metadata:/app/metadata:ro" \
  ghcr.io/donatlabs/donat:@VERSION@ validate --metadata-dir /app/metadata
```

On Kubernetes the chart's pre-upgrade Job does both, and a failure stops the
release before any running replica is replaced:

```sh
git checkout v@VERSION@
helm upgrade --install donat deploy/helm/donat -f my-values.yaml --timeout 20m
```

With Terraform, pin the module to this tag:
`source = "github.com/donatlabs/donat//deploy/terraform/donat?ref=v@VERSION@"`.

## Getting it

| What | Where |
|---|---|
| Engine image | `ghcr.io/donatlabs/donat:@VERSION@` (mirrored to `docker.io/partyproject/donat:@VERSION@`) |
| Agent plugin (Claude Code) | `/plugin marketplace add donatlabs/donat`, then `/plugin install donat@donat` |
| Go SDK | `go get github.com/donatlabs/donat/sdk/go@v@VERSION@` |
