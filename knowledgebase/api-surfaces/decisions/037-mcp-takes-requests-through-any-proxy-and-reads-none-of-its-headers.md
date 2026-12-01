---
type: decision
status: accepted
date: 2026-12-01
features:
  - "[[mcp]]"
---

# MCP takes requests through any proxy and reads none of its headers

## Context

`/mcp` refused every request carrying a header a reverse proxy, load
balancer or mesh adds: `X-Forwarded-*`, `Forwarded`, `X-Real-IP`,
`CF-Connecting-IP`, the identity headers an authenticating proxy sets
(`X-Forwarded-User`, `X-Auth-Request-Email`, `X-Forwarded-Client-Cert`…),
host and scheme overrides, trace context, and `Connection: upgrade`. Every
remote deployment is behind one, so every remote deployment was refused: a
team running donat behind Caddy could connect no assistant and approve
nothing from the panel, which calls the same tools. `/v1/graphql` never
refused them.

## Decision

`/mcp` neither refuses nor reads those headers. Who a caller is comes from its
credential — the engine's session, a verified JWT — or from an
authentication hook, which is sent the request's headers on `/mcp` exactly as
on `/v1/graphql`. A caller's trace context is not continued on `/mcp` (the
engine starts its own trace, ADR operations/013), but a mesh's choice not to
sample a request is honoured as on every route. Asking to switch protocol
(`Upgrade`) is still refused; the `Connection: upgrade` token a proxy that
also carries websockets sends is not.

## Alternatives

| Option | Why Not |
|--------|---------|
| Keep refusing, add a "trusted proxy" setting | Every deployment would have to find and set it before anything worked, to protect against headers the engine does not read. |
| Refuse identity headers only when an authentication hook is configured | The hook already receives them on `/v1/graphql` and REST; refusing on `/mcp` alone protects nothing and breaks oauth2-proxy deployments on one surface. |
| Strip identity headers before calling the hook | A hook written for an authenticating proxy needs exactly those headers; the hook is the deployment's code and its trust is the deployment's decision. |

## Consequences

Any proxy works in front of `/mcp` with no setting
(`mcp_answers_through_a_reverse_proxy_as_it_does_directly` covers nginx,
Apache, Cloudflare, AWS and Google load balancers, Envoy/Istio, oauth2-proxy
and Heroku-style routers). A deployment whose hook trusts a proxy's identity
header must keep the engine reachable only through that proxy — the same
condition `/v1/graphql` always had; the `donat-authentication` skill says so.
