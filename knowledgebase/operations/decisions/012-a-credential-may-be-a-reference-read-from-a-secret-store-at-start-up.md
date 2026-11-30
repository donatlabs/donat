---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[operations]]"
---

# A credential may be a reference, read from a secret store at start-up

> **Note, 2026-11-30.** Rotation no longer has to be a restart:
> [[014-a-secret-reference-may-be-read-again-and-a-credential-is-read-where-it-is-used]]
> adds `DONAT_SECRETS_REFRESH_SECONDS`, a drainable loop that reads every
> reference again into a store of its own — the environment is still written
> once, here — and makes every credential read where it is used take the value
> last read. What the engine consumes once at start-up (database URLs, the
> session key, `DONAT_CREDENTIAL_KEY`, TLS material) still takes a restart.

## Context

Every credential a deployment declares is named by an environment variable:
`from_env`, `value_from_env`, `DONAT_DATABASE_URL`, the session key. A
platform team keeps those values in a secret store (HashiCorp Vault first),
not in a manifest. Without the engine's help it needs a sidecar or an
operator to copy them into the environment, or a way to change every place
the engine reads one.

## Decision

An environment variable whose value is a **secret reference** is replaced by
the secret it names, once, at start-up (`crates/server/src/secrets.rs`):
before the runtime starts a thread, and before anything reads the
environment. Every declaration keeps working unchanged, `donat validate`
reads the same references, and a reference that cannot be read stops the
command. The refusal names the variable and the reference, never a value.

**The first store is HashiCorp Vault KV v2:** `vault://<mount>/<path>#<key>`.
The engine signs in with:

- `VAULT_TOKEN`;
- AppRole (`DONAT_VAULT_APPROLE_ROLE_ID`, `DONAT_VAULT_APPROLE_SECRET_ID`);
- or its Kubernetes service account (`DONAT_VAULT_KUBERNETES_ROLE`).

It connects at `VAULT_ADDR`, in `VAULT_NAMESPACE` when that is set. The URL
layout, the namespace header and the AppRole login follow the reference
recorded as `PORT-2026-033`.

**Rotation is a restart.** A rolling restart, after the store changes,
re-reads every reference. The environment of a running process is not
written again, because that is not safe once other threads exist. (Amended by
ADR 014: with `DONAT_SECRETS_REFRESH_SECONDS` set, references are read again
while the engine runs, into a store beside the environment.)

## Alternatives

- **A `value_from:` block on every credential field:** the same requirement
  spelled in a dozen places, and every one of them a place to forget.
- **Reading the store lazily, where each credential is used:** a credential
  that cannot be read would fail on first use, long after the deploy gate
  passed.
- **Re-reading in a background loop:** every credential the engine holds
  would need to be swappable. It is a later decision, if a store's lease is
  shorter than a deployment's life. (Taken in ADR 014, opt-in: the credentials
  read where they are used are swappable; those consumed at start-up are
  not, and the log names them.)

## Consequences

- AWS Secrets Manager, Azure Key Vault and Google Secret Manager are further
  schemes of the same reference. Each adds a sign-in and a read, never a
  change to a declaration. **AWS was added 2026-11-30**: `awssm://`, signed
  by the engine (SigV4, tested against AWS's published vectors), with static
  credentials or the web identity IRSA provides, exchanged with STS. No SDK
  and no code from elsewhere: the AWS documentation is the reference.
  The connectors crate has its own SigV4 signer, bound to connector request
  plans and credential fields; the engine's start-up signer is kept apart
  because it runs before any of that exists, and both are pinned to AWS's
  published vectors plus, here, the exact GetSecretValue request against an
  independent implementation. Regions of China, the isolated partitions and
  the European Sovereign Cloud are reached at their own domains. Instance profiles and `AWS_PROFILE` are not read yet; a deployment that
  uses them is told it needs credentials. A store's
  own credentials are never themselves references. **Azure Key Vault,
  Google Secret Manager and AWS container credentials (EKS Pod Identity, ECS)
  were added 2026-11-30** the same way: `azkv://` signs in to Entra ID with a
  client secret or the AKS federated token; `gcpsm://` takes the metadata
  server's token or signs the key file's RS256 assertion. Each reads only the
  variables the cloud's own SDKs read, sends a credential only over https (or
  to this host, for a stand) and, for Azure, signs in and reads in the cloud
  the authority host names. Instance profiles and Azure managed identity
  remain.
- A secret is in the process environment for the life of the process, as one
  given directly would be.
