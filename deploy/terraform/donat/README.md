# donat Terraform module

Installs the [donat Helm chart](../../helm/donat) with one `helm_release`.
The migration Job, `donat validate` and the rollout all run inside that
release, so `terraform apply` fails exactly when `helm upgrade` would, and
before any running replica is replaced.

The module configures no provider. Your root module configures `helm` (which
cluster, which credentials), so the module can be called with `count`,
`for_each` and `depends_on`. [`examples/default`](examples/default) is a
root module that deploys this repository's `deploy/metadata` behind one HTTPS
host.

```hcl
module "donat" {
  source = "github.com/donatlabs/donat//deploy/terraform/donat?ref=<tag>"

  namespace       = "shop"
  existing_secret = "donat"              # DONAT_DATABASE_URL and the rest
  metadata_dir    = "${path.root}/metadata"
  migrations_dir  = "${path.root}/migrations"

  login_enabled           = true
  ingress_host            = "shop.example.com"
  ingress_tls_secret_name = "shop-tls"
}
```

Credentials never pass through Terraform. They live in a Kubernetes Secret
referenced by name (`existing_secret`, `extra_secrets`, `secret_env`), and
`env` refuses a name that looks like one. So nothing secret reaches the state
file through this module.

`metadata_dir` is read file by file into the chart's ConfigMap, skipping
`*_test.yaml` (those run under `donat test`, not in the server) and hidden
files. A ConfigMap holds at most 1 MiB, and it carries only its own files,
so a directory with an `extends.yaml` is refused. In either case, bake the
metadata into an image `FROM ghcr.io/donatlabs/donat` and set
`image_repository`, `image_tag` and `metadata_image_path` instead.

## Inputs

| Name | Default | Meaning |
|---|---|---|
| `release_name` / `namespace` / `create_namespace` | `donat` / `donat` / `true` | |
| `chart` / `repository` / `chart_version` | the chart beside this module / `null` / `null` | |
| `wait` / `timeout` / `atomic` | `true` / `1200` / `false` | Keep `timeout` above the chart's 900-second migration budget. |
| `image_repository` / `image_tag` / `image_digest` | `ghcr.io/donatlabs/donat` / appVersion / `null` | |
| `existing_secret` | `donat` | Secret whose keys become the environment. |
| `extra_secrets` | `[]` | More of them. |
| `secret_env` | `{}` | `NAME => { secret_name, key }`. |
| `env` | `{}` | Plain `DONAT_*` settings; credential-looking names are refused. |
| `metadata_dir` / `metadata_image_path` | `null` / `null` | Where the metadata comes from; one of them. |
| `metadata_sources` | `[]` | Sources to deploy and validate; empty means the only Postgres one. |
| `migrations_dir` / `migrations_image_path` | `null` / `null` | The application's SQL migrations (`V…__name.sql` or `V…__name/up.sql`); one of them. |
| `validate_where` | `job` | `job`, `initContainer`, `both` or `none`. |
| `login_enabled` / `public_url` | `false` / `https://<ingress_host>` when `ingress_tls_secret_name` is set | The engine's own login. With TLS ended in front of the Ingress, set `public_url`. |
| `ingress_host` / `ingress_class_name` / `ingress_tls_secret_name` / `ingress_annotations` | `null` / `null` / `null` / `{}` | |
| `replicas` / `autoscaling` / `pod_disruption_budget` | `2` / `null` / `false` | |
| `pg_ssl_root_cert_secret` | `null` | A private CA bundle (`ca.crt`) for `verify-full`. |
| `values` | `[]` | Further chart values as YAML, applied last. |

## Outputs

`release_name`, `namespace`, `chart_version`, `app_version`, `service_name`,
`service_url` (inside the cluster), `public_url`, `metadata_files`.

## Checking a change

```sh
terraform fmt -recursive -check
terraform init -backend=false && terraform validate && terraform test
```

The tests plan against a mocked provider and need no cluster.

Parts of this module are adapted from third-party material; see
[`THIRD_PARTY_NOTICES.md`](../../../THIRD_PARTY_NOTICES.md).
