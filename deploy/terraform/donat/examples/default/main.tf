# The repository's default deployment (deploy/metadata: the engine's own login
# and the people in it) on a cluster, behind one HTTPS host.
#
# Before `terraform apply`, create the Secret it references, in the namespace
# it installs into. Its keys are the environment variables deploy/metadata
# names; generate each value, never commit one:
#
#   kubectl create namespace donat
#   kubectl -n donat create secret generic donat \
#     --from-literal=DONAT_GRAPHQL_DATABASE_URL='postgresql://…?sslmode=require' \
#     --from-literal=DONAT_AUTH_SESSION_KEY="$(openssl rand -base64 48)" \
#     --from-literal=DONAT_FILE_SIGNING_SECRET="$(openssl rand -base64 48)" \
#     --from-literal=DONAT_S3_KEY=… --from-literal=DONAT_S3_SECRET=…
#
# deploy/metadata/storage.yaml points at the compose stack's object store; point its
# `endpoint` at your bucket first. Then the first operator, from the cluster:
#
#   kubectl -n donat exec -it deploy/donat -- \
#     donat auth invite --email you@example.com --role operator
module "donat" {
  source = "../.."

  namespace       = "donat"
  existing_secret = "donat"

  metadata_dir = "${path.module}/../../../../metadata"

  login_enabled           = true
  ingress_host            = var.host
  ingress_class_name      = "nginx"
  ingress_tls_secret_name = var.tls_secret_name
  ingress_annotations = {
    # A GraphQL subscription is a websocket that outlives any request.
    "nginx.ingress.kubernetes.io/proxy-read-timeout" = "3600"
  }

  replicas              = 2
  pod_disruption_budget = true
}
