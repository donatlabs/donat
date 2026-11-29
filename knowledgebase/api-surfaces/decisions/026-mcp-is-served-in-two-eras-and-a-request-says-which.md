---
type: decision
status: accepted
date: 2026-11-29
features:
  - "[[api-surfaces]]"
---

# MCP is served in two eras, and a request says which

## Context

MCP 2026-07-28 removed the `initialize` handshake and sessions. It moved the
protocol version and the client's capabilities into every request's `_meta`,
checked against new `Mcp-Method` and `Mcp-Name` headers, and made
elicitation a result a client answers by retrying (`InputRequiredResult`),
instead of a request the server sends. A legacy client cannot reach a
modern-only server, and nothing on the client's side can fix that. donat's
clients are whatever LLM client an employee already uses, and most of them
still speak 2025-06-18 or 2025-11-25. Skills served over MCP (spec 016) and
elicitation (spec 017) are written against 2026-07-28.

## Decision

`/mcp` serves `2026-07-28`, `2025-11-25` and `2025-06-18`
(`crates/server/src/mcp/protocol.rs`). The era of a request is the era of its
version, decided once its body is parsed:

- **Modern.** A request whose params carry
  `_meta["io.modelcontextprotocol/protocolVersion"]` must name `2026-07-28`.
  Its `MCP-Protocol-Version`, `Mcp-Method` and `Mcp-Name` headers must match
  the body (`-32020` otherwise), and its declared capabilities are checked.
  The request is judged on its own: nothing is remembered between requests,
  and a session id is neither checked nor minted.
- **Legacy.** `initialize`, and every request without that `_meta`, is
  answered exactly as before. A handshake settles on the version asked for
  when it is a legacy one, otherwise `2025-11-25`.
- **Version errors.** A modern-shaped request naming any other version gets
  `-32022` with the versions served. A legacy-shaped request whose header
  says `2026-07-28` is told its `_meta` is missing.

Modern answers carry `resultType`, the server's identity in `_meta`, and
caching hints on `tools/list` and `server/discover`. The hint is `private`
wherever the answer depends on the role. A method 2026-07-28 does not have
(`ping`, `subscriptions/listen`) is a `404`.

The engine issues no `requestState`. Every multi-round-trip flow is rebuilt
from the retried request and the verified session, so there is no state for a
client to forge and no key to keep. A request that carries `requestState` is
refused. `inputResponses` the engine never asked for are ignored.

## Alternatives

- **Modern only:** cuts off every legacy client, with no recovery.
- **Legacy only:** skills and elicitation over MCP cannot be built.
- **A signed `requestState`:** needs a deployment-wide key, and still proves
  nothing the session does not.
- **A modern-shaped request naming a legacy version, served by legacy rules:**
  two answers to one shape.
- **`listChanged` with `subscriptions/listen`:** the tool list changes only on
  redeploy, and a one-minute `ttlMs` covers that without a long-lived stream.

## Consequences

- Two answer shapes are maintained until 2025-06-18 is dropped. Dropping it is
  a later decision, made when the conformance fixtures can move.
- A modern unknown method is a `404`; a legacy one stays a `200`.
- Whether a well-formed version header is served is decided after the body is
  read. A request that is wrong in several ways at once may now be refused
  for another of them first: an unsupported version together with a bad
  `Accept` header gets `406` before the version is judged.
- The panel's client and the test kit stay on 2025-06-18; nothing there
  changes.
