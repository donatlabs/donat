---
type: decision
status: accepted
date: 2026-12-03
features:
  - "[[declarative-saas]]"
  - "[[008-file-attachments]]"
---

# A file can live on the engine's disk, behind the engine's own signature

Supersedes the paragraph of [[033-files-are-a-column-and-their-urls-are-signed-in-sql]]
that says bytes live in an object store and nowhere else, and its alternatives
row "Keep a local-disk store beside S3". Everything else in 033 stands.

## Context

ADR 033 removed a local-disk store, for reasons that were all true: it served
caller-supplied bytes from the API's own origin, made the engine a file server
on the request path, and needed a second signing scheme, a second download
route, a body-streaming limiter and a traversal guard.

What it cost was a deployment shape. A team installing donat for a small
customer — one machine, one engine, a handful of PDFs a week — had to run and
back up an object store for that, or give up attachments. The owner chose to
bring the disk back with each of the objections answered, and to do the file
I/O with a maintained library rather than hand-written path handling.

## Decision

`storage.yaml` gains `kind: local` with one field, `path`: an absolute
directory. It takes no credentials. A relative path is refused at load, so by
`validate` too. The directory itself is probed only by `serve`, at boot and
before a configuration release is followed: it must exist, be a directory,
take a file, and take a hard link (an upload is published with one, and some
shared file systems refuse them) — each refused by name. `validate` does not
probe it, because `validate` runs where the files volume is usually not
mounted: the Helm chart's pre-upgrade Job, a CI step. The engine never creates
the directory: one the operator did not make is one nobody backs up.

An embedding program (the wasm core behind the Go SDK) is refused a local
backend by name, in `validate --embedded` and when the core compiles its
snapshot: the URLs point at `/v1/files/{id}`, which only `donat serve` mounts.

**One signing scheme, not two.** The engine already issued one capability of
its own — the completion URL — as `HMAC(day key, "<purpose>:<id>:<expires>")`
with a day-scoped subkey derived in Rust. A local backend's upload and download
URLs are that same token under two more purposes, `upload` and `download`. The
upload URL is minted once per request, in Rust, like the completion URL. The
download URL is per row, so it is built by `donat.file_url` in the statement
from the day key passed in as a literal (`migrations/…__donat_file_url.sql`),
exactly as 033 requires of a per-row URL. A token for one purpose verifies for
no other, so a download URL does not upload and an upload URL does not read.

**No traversal surface.** The routes are `PUT` and `GET /v1/files/{id}`. The
path carries the upload id and nothing else; the bytes are found through the
row's `object_key`, which on a local backend is the id itself — no attachment
prefix, no tenant, nothing a caller chose. The disk layer refuses any key that
does not parse as a uuid before it reaches the file system, and the library
refuses `.` and `..` segments besides.

**The library does the I/O.** Every byte read, written, sized and deleted goes
through the `object_store` crate (Apache Arrow, Apache-2.0, `fs` feature only)
and its `LocalFileSystem`, in `crates/server/src/file_disk.rs`. An upload
streams into a staging object of its own and is published with create-only
semantics, so a reader never sees half a file and a second upload for one id
cannot replace the first; a refused or interrupted body is aborted and the
library removes what it wrote. Writes are fsynced before they are published.

**Serving from the API's origin is made inert.** A download answers with
`Content-Disposition: attachment` (the stored name reduced to its last segment,
control characters removed, an ASCII fallback and the RFC 8187 form),
`X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox;
default-src 'none'`, `Cross-Origin-Resource-Policy`,
`Referrer-Policy: no-referrer` and `Cache-Control: private, no-store`; the
stored media type is served only when it reads as one. A refusal carries the
same headers. The resource policy is `same-site` by default — a front end on
`app.example.com` beside an engine on `api.example.com` can show an image —
and `cross-origin` when `storage.yaml` `cors` declares browser origins, because
a deployment that names another site's origin expects that site to embed its
files (an S3 URL has no such limit either). The capability in the URL remains
the whole authorization; the policy only keeps an unrelated site from
embedding a URL it somehow obtained. Neither route reads a cookie, a token or a session: the signature
is the whole authorization, as it is for the completion call. Only a claimed
upload is downloadable.

**The limit runs while the body streams.** An upload is held to the smaller of
the column's `max_bytes` and the size the caller declared. A `Content-Length`
over it is refused before a byte is read; a body without one, or one that lies,
is refused at the first byte past the limit, and nothing is kept. The body must
carry the media type the URL was requested for, as a presigned S3 URL binding
`content-type` would require. The size the claim gate needs is the one the
engine counted. When bytes reached the disk but their size never reached the
row (the database failed in between), the completion call — or a retried PUT,
which keeps the bytes already there — measures the stored file and records it,
so the upload stays claimable instead of refusing every retry.

**Everything after the bytes is shared.** The pending row, the per-session
budget, the claim gate, the collector and the size the gate requires are the
S3 ones; the code branches on the backend only where bytes move. The completion
call is still offered and answered (204 once the PUT has stored bytes), so a
client written for S3 works unchanged. Process-produced artifacts and stored
sources (`local.document`, `local.ingest`) read and write through the same disk
layer.

**Single replica, or a shared volume.** Nothing coordinates two engines' disks.
The skill says so; the engine refuses nothing on that account, because a
shared volume is a legitimate deployment and the engine cannot tell one from a
local directory.

## Alternatives

| Option | Why Not |
| --- | --- |
| Keep S3 only (ADR 033 as it was) | A small deployment pays for and backs up a second service to hold a few files. The objections to the disk were each answerable; none was a reason to refuse the shape outright. |
| Hand-written `tokio::fs` reads and writes | Staged writes, atomic publish, create-only publish and path validation are exactly what a maintained library already gets right; owning them again is how a traversal or a torn file gets in. |
| A separate signing scheme for disk URLs | 033's objection. The completion capability already is a signing scheme; a purpose tag in its payload is all a second and third capability need. |
| Sign the download URL in Rust per row | Rewrites the response row by row, which the one-statement invariant forbids. |
| Keep the tenant and attachment prefix in the disk key | The prefix exists for bucket policy and per-tenant erasure in a store. On disk it would put a caller-influenced string into a path for no operational gain; the row still records which attachment and session the file belongs to. |
| Allow `public: true` on a local backend | An unsigned, permanent address on the API's own origin is a file server open to whoever holds a link, and no CDN fronts it. Refused at load; publishing stays on S3 with a `public_base_url`. |
| Serve the stored media type inline | A caller chooses it; `text/html` inline on the API origin is a stored XSS. The bytes are always an attachment in a sandbox. |
| Probe the directory in `validate` too | `validate` gates the Helm upgrade from a Job that does not mount the files volume, so every upgrade would be refused for a directory the serving pods do have. `serve` probes it where it matters. |
| `Cross-Origin-Resource-Policy: same-origin` always | Breaks an `<img>` in a front end served from a sibling host or another declared origin, which an S3 deployment never had to think about. |
| Refuse more than one replica | The engine cannot tell a shared volume from a local directory, and refusing a working deployment to prevent a misconfigured one is the wrong trade. Documented instead. |

## Consequences

A deployment can run attachments with nothing beside the engine and Postgres.
Its backup is the database and the directory, taken together, with the same
ordering rule 033 gives for a store.

The engine is a file server on its request path for such a deployment: a large
download holds a connection and a file handle for as long as it streams. The
column's `max_bytes` bounds it; a deployment expecting large files belongs on
S3.

`object_store` brings `humantime`, which RustSec marks unmaintained; it is
excused by name in `.cargo/audit.toml` with the reachability argument (only the
cloud builders' option parsing uses it, and none is built).

A staging file can outlive a crash between the end of a write and its publish.
No row names one, so the collector sweeps them separately: a `<id>.<uuid>.part`
or a library `…#<n>` file older than a day is removed on each pass.

Every statement whose download URL is signed in SQL carries a day key as a
literal, `donat.file_url(` as much as `donat.s3_presigned_url(`; the SQL trace
describes such a statement instead of printing it
(`donat_storage::SIGNED_URL_SQL_MARKERS`).
