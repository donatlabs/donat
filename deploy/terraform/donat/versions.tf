# Contains adapted third-party material; see THIRD_PARTY_NOTICES.md.
#
# The module declares which providers it needs and configures none of them:
# the caller's root module configures `helm` (which cluster, which
# credentials), so this module can be called with count, for_each and
# depends_on, and under any provider alias.
terraform {
  required_version = ">= 1.9.0"

  required_providers {
    helm = {
      source  = "hashicorp/helm"
      version = ">= 3.0.0, < 4.0.0"
    }
  }
}
