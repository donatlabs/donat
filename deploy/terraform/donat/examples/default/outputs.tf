output "public_url" {
  description = "Where to sign in."
  value       = module.donat.public_url
}

output "service_url" {
  description = "The engine inside the cluster."
  value       = module.donat.service_url
}
