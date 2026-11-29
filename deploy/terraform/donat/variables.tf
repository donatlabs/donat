# The essential inputs of the chart in deploy/helm/donat, by the same names
# where they can be. Anything else the chart takes goes through `values`.
#
# None of these is a credential. Credentials live in a Kubernetes Secret
# referenced by name (`existing_secret`, `secret_env`), so nothing secret ever
# reaches Terraform state through this module.

# --- The release -------------------------------------------------------------

variable "release_name" {
  description = "Helm release name."
  type        = string
  default     = "donat"
}

variable "namespace" {
  description = "Namespace to install into."
  type        = string
  default     = "donat"
}

variable "create_namespace" {
  description = "Create the namespace when it does not exist."
  type        = bool
  default     = true
}

variable "chart" {
  description = "The chart: a local path (default: the chart beside this module) or a chart name in `repository`."
  type        = string
  default     = null
}

variable "repository" {
  description = "Chart repository URL, when `chart` is a name rather than a path."
  type        = string
  default     = null
}

variable "chart_version" {
  description = "Chart version, when installing from a repository."
  type        = string
  default     = null
}

variable "wait" {
  description = "Wait until every replica is ready before marking the release successful."
  type        = bool
  default     = true
}

variable "timeout" {
  description = "Seconds to wait for the migration Job and the rollout. Keep it above the chart's migrations.activeDeadlineSeconds (900), or the release gives up while the Job still applies DDL."
  type        = number
  default     = 1200
}

variable "atomic" {
  description = "Roll back a failed upgrade."
  type        = bool
  default     = false
}

# --- The image ---------------------------------------------------------------

variable "image_repository" {
  description = "Engine image, or your own image `FROM ghcr.io/donatlabs/donat` with the metadata baked in."
  type        = string
  default     = "ghcr.io/donatlabs/donat"
}

variable "image_tag" {
  description = "Image tag. Null takes the chart's appVersion."
  type        = string
  default     = null
}

variable "image_digest" {
  description = "Image digest (`sha256:…`); pins the bytes when set."
  type        = string
  default     = null

  validation {
    condition     = var.image_digest == null || can(regex("^sha256:[a-f0-9]{64}$", var.image_digest))
    error_message = "image_digest must look like sha256:<64 hex characters>."
  }
}

# --- Credentials, by reference -------------------------------------------------

variable "existing_secret" {
  description = "Secret whose every key becomes an environment variable of the engine, the migration Job and validate. Holds at least DONAT_DATABASE_URL."
  type        = string
  default     = "donat"
}

variable "extra_secrets" {
  description = "More Secrets wired the same way."
  type        = list(string)
  default     = []
}

variable "secret_env" {
  description = "Single variables from a key of another Secret: NAME => { secret_name, key }."
  type = map(object({
    secret_name = string
    key         = string
  }))
  default = {}
}

variable "env" {
  description = "Plain, non-secret DONAT_* settings. A name ending like a credential is refused: put it in a Secret."
  type        = map(string)
  default     = {}

  # The chart's own rule (donat.credentialPattern): anchored at the end, so
  # …_TOKEN_ENDPOINT and …_PASSWORD_MIN_LENGTH stay settings, and
  # DONAT_AUTH_PASSWORD, a true/false switch, is allowed.
  validation {
    condition = alltrue([
      for name in keys(var.env) :
      name == "DONAT_AUTH_PASSWORD" || !can(regex("(?i)(SECRET|PASSWORD|TOKEN|_KEY|DATABASE_URL|CREDENTIALS?)$", name))
    ])
    error_message = "env holds a name that ends like a credential (…SECRET, …PASSWORD, …TOKEN, …_KEY, …DATABASE_URL, …CREDENTIAL(S)). Put it in a Secret and reference it with existing_secret or secret_env."
  }
}

# --- Metadata and migrations -------------------------------------------------

variable "metadata_dir" {
  description = "A local metadata directory. Every file in it, except *_test.yaml and hidden files, is rendered into a ConfigMap (1 MiB at most). A directory with an extends.yaml needs metadata_image_path instead. Mutually exclusive with metadata_image_path."
  type        = string
  default     = null
}

variable "metadata_image_path" {
  description = "Where the metadata is baked into the image. Mutually exclusive with metadata_dir."
  type        = string
  default     = null
}

variable "metadata_sources" {
  description = "Metadata sources to deploy Process revisions for and validate. Empty means the only Postgres source."
  type        = list(string)
  default     = []
}

variable "migrations_dir" {
  description = "A local directory of the application's SQL migrations (V<timestamp>__name.sql, or V<timestamp>__name/up.sql). Mutually exclusive with migrations_image_path."
  type        = string
  default     = null
}

variable "migrations_image_path" {
  description = "Where the application's migrations are baked into the image. Mutually exclusive with migrations_dir."
  type        = string
  default     = null
}

variable "validate_where" {
  description = "Where `donat validate` runs: job, initContainer, both or none."
  type        = string
  default     = "job"

  validation {
    condition     = contains(["job", "initContainer", "both", "none"], var.validate_where)
    error_message = "validate_where must be one of job, initContainer, both, none."
  }
}

# --- Login, exposure, scale ------------------------------------------------------

variable "login_enabled" {
  description = "The Secret holds DONAT_AUTH_SESSION_KEY: set DONAT_AUTH_PUBLIC_URL from public_url or the ingress host."
  type        = bool
  default     = false
}

variable "public_url" {
  description = "The origin a browser uses (https://donat.example.com). When null, https://<ingress_host> if ingress_tls_secret_name is set; with TLS ended in front of the ingress, set it explicitly."
  type        = string
  default     = null
}

variable "ingress_host" {
  description = "Host to expose the engine on. Null renders no Ingress."
  type        = string
  default     = null
}

variable "ingress_class_name" {
  description = "IngressClass for the Ingress."
  type        = string
  default     = null
}

variable "ingress_tls_secret_name" {
  description = "TLS Secret for ingress_host. Set, the public URL is https."
  type        = string
  default     = null
}

variable "ingress_annotations" {
  description = "Annotations on the Ingress."
  type        = map(string)
  default     = {}
}

variable "replicas" {
  description = "Replicas when autoscaling is off."
  type        = number
  default     = 2
}

variable "autoscaling" {
  description = "A CPU HorizontalPodAutoscaler. Null leaves the replica count fixed."
  type = object({
    min_replicas = number
    max_replicas = number
    target_cpu   = optional(number, 75)
  })
  default = null
}

variable "pod_disruption_budget" {
  description = "Render a PodDisruptionBudget (maxUnavailable: 1)."
  type        = bool
  default     = false
}

variable "pg_ssl_root_cert_secret" {
  description = "Secret holding a private CA bundle under ca.crt, for sslmode=verify-ca / verify-full."
  type        = string
  default     = null
}

variable "values" {
  description = "Further chart values as YAML documents, applied after the module's own (later wins)."
  type        = list(string)
  default     = []
}
