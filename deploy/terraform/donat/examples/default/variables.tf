variable "kubeconfig_path" {
  description = "Kubeconfig of the cluster to install into."
  type        = string
  default     = "~/.kube/config"
}

variable "kubeconfig_context" {
  description = "Context in that kubeconfig. Null uses its current context."
  type        = string
  default     = null
}

variable "host" {
  description = "Host a browser reaches the engine on."
  type        = string
  default     = "donat.example.com"
}

variable "tls_secret_name" {
  description = "TLS certificate Secret for that host."
  type        = string
  default     = "donat-tls"
}
