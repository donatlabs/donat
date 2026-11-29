# Contains adapted third-party material; see THIRD_PARTY_NOTICES.md.
#
# The provider is configured here, in the root, and not in the module: a
# module that configures its own provider cannot be called with count,
# for_each or depends_on, and gives the caller no way to choose the cluster
# or its credentials. Point it at your cluster however you already do: a
# kubeconfig and context, as here, or `host` / `cluster_ca_certificate` /
# `exec` from your cloud's cluster data source.
provider "helm" {
  kubernetes = {
    config_path    = var.kubeconfig_path
    config_context = var.kubeconfig_context
  }
}
