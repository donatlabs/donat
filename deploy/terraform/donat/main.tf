# Installs deploy/helm/donat with a helm_release. Everything the chart does on
# install and upgrade (the migration Job, validate, the rollout) happens inside
# that release, so `terraform apply` fails exactly when `helm upgrade` would.

locals {
  chart = coalesce(var.chart, "${path.module}/../../helm/donat")

  # A directory becomes path => content. Test files are run by `donat test`,
  # not served, and hidden files are nobody's metadata.
  metadata_files = var.metadata_dir == null ? {} : {
    for path in fileset(var.metadata_dir, "**") :
    path => file("${var.metadata_dir}/${path}")
    if !endswith(path, "_test.yaml") && !anytrue([for part in split("/", path) : startswith(part, ".")])
  }
  migration_files = var.migrations_dir == null ? {} : {
    for name in fileset(var.migrations_dir, "*.sql") :
    name => file("${var.migrations_dir}/${name}")
  }

  metadata_source   = var.metadata_dir != null ? "configMap" : (var.metadata_image_path != null ? "image" : "none")
  migrations_source = var.migrations_dir != null ? "configMap" : (var.migrations_image_path != null ? "image" : "none")

  # The chart's own name rule, so the outputs can name its Service.
  release_fullname = trimsuffix(substr(strcontains(var.release_name, "donat") ? var.release_name : "${var.release_name}-donat", 0, 63), "-")

  values = {
    image = {
      repository = var.image_repository
      tag        = var.image_tag == null ? "" : var.image_tag
      digest     = var.image_digest == null ? "" : var.image_digest
    }
    secrets = {
      existingSecret = var.existing_secret
      extraSecrets   = var.extra_secrets
      env = {
        for name, ref in var.secret_env : name => { secretName = ref.secret_name, key = ref.key }
      }
    }
    env = var.env
    login = {
      enabled   = var.login_enabled
      publicUrl = var.public_url == null ? "" : var.public_url
    }
    metadata = {
      source  = local.metadata_source
      path    = coalesce(var.metadata_image_path, "/etc/donat/metadata")
      files   = local.metadata_files
      sources = var.metadata_sources
    }
    migrations = {
      application = {
        source = local.migrations_source
        path   = coalesce(var.migrations_image_path, "/etc/donat/migrations")
        files  = local.migration_files
      }
    }
    validate = {
      where = var.validate_where
    }
    database = {
      sslRootCert = {
        secretName = var.pg_ssl_root_cert_secret == null ? "" : var.pg_ssl_root_cert_secret
      }
    }
    replicaCount = var.replicas
    autoscaling = {
      enabled                        = var.autoscaling != null
      minReplicas                    = try(var.autoscaling.min_replicas, 2)
      maxReplicas                    = try(var.autoscaling.max_replicas, 10)
      targetCPUUtilizationPercentage = try(var.autoscaling.target_cpu, 75)
    }
    podDisruptionBudget = {
      enabled = var.pod_disruption_budget
    }
    ingress = {
      enabled     = var.ingress_host != null
      className   = var.ingress_class_name == null ? "" : var.ingress_class_name
      annotations = var.ingress_annotations
      hosts       = var.ingress_host == null ? [] : [var.ingress_host]
      tls = var.ingress_host == null || var.ingress_tls_secret_name == null ? [] : [
        { secretName = var.ingress_tls_secret_name, hosts = [var.ingress_host] }
      ]
    }
  }

  public_url = var.public_url != null ? var.public_url : (
    var.ingress_host == null ? null : "${var.ingress_tls_secret_name == null ? "http" : "https"}://${var.ingress_host}"
  )
}

resource "helm_release" "this" {
  name             = var.release_name
  namespace        = var.namespace
  create_namespace = var.create_namespace
  chart            = local.chart
  repository       = var.repository
  version          = var.chart_version

  wait    = var.wait
  timeout = var.timeout
  atomic  = var.atomic

  values = concat([yamlencode(local.values)], var.values)

  lifecycle {
    precondition {
      condition     = var.metadata_dir == null || var.metadata_image_path == null
      error_message = "metadata_dir and metadata_image_path are two answers to where the metadata is; set one."
    }
    precondition {
      condition     = var.migrations_dir == null || var.migrations_image_path == null
      error_message = "migrations_dir and migrations_image_path are two answers to where the migrations are; set one."
    }
    precondition {
      condition     = var.metadata_dir == null || length(local.metadata_files) > 0
      error_message = "metadata_dir holds no metadata file."
    }
    precondition {
      condition     = !var.login_enabled || local.public_url != null
      error_message = "login_enabled needs the origin a browser uses: set public_url or ingress_host."
    }
  }
}
