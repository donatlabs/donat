output "release_name" {
  description = "The Helm release."
  value       = helm_release.this.name
}

output "namespace" {
  description = "Where it is installed."
  value       = helm_release.this.namespace
}

output "chart_version" {
  description = "The chart version installed."
  value       = helm_release.this.metadata.version
}

output "app_version" {
  description = "The engine version the chart defaults to."
  value       = helm_release.this.metadata.app_version
}

output "service_name" {
  description = "The engine's Service."
  value       = local.release_fullname
}

output "service_url" {
  description = "The engine inside the cluster."
  value       = "http://${local.release_fullname}.${var.namespace}.svc.cluster.local:8080"
}

output "public_url" {
  description = "The origin a browser uses, when one is known."
  value       = local.public_url
}

output "metadata_files" {
  description = "The metadata files rendered into the ConfigMap, by path."
  value       = sort(keys(local.metadata_files))
}
