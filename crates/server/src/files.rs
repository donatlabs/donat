//! The engine-served half of file attachments (spec 008): the completion route,
//! the `local` backend's upload and download routes, and the background
//! collector.
//!
//! On S3 no byte passes through the engine — the object store presigns both
//! the upload and the download — so the only call the engine answers is the one
//! reporting an upload finished. A `local` backend (ADR declarative-saas/105)
//! has no store to presign anything, so the engine serves `PUT` and `GET` on
//! `/v1/files/{id}` itself, through `crate::file_disk`, and every protection
//! that serving caller-supplied bytes from the API's origin needs is applied
//! there: a running byte count, an attachment-only download in a sandbox, and
//! no cookie or session read on the way.
//!
//! Authorization here is the signature, not a session: the URL was minted by a
//! statement that had already passed the role's own permission on the owning
//! row. The route verifies that capability and nothing else, and it never
//! accepts a path, a bucket, or a key from the caller.

use std::time::Duration;

/// What marks an object as staged rather than claimed. Set where the key is
/// minted (`donat_storage::AttachmentSpec::staging_key_in`); read here.
const STAGING_SUFFIX: &str = ".part";

use axum::Router;
use axum::body::Body;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{post, put};
use chrono::Utc;
use futures_util::StreamExt;
use serde::Deserialize;
use uuid::Uuid;

use donat_storage::{Backend, PURPOSE_COMPLETE, PURPOSE_DOWNLOAD, PURPOSE_UPLOAD};

use crate::file_disk::{self, DiskError};

use crate::state::SharedState;

/// The signature and expiry the completion URL carries.
#[derive(Debug, Deserialize)]
pub struct Capability {
    exp: i64,
    sig: String,
}

/// Mount the file routes, or nothing at all when the deployment declares no
/// attachment. A deployment without them has no `/v1/files` surface to probe.
pub fn router(state: &SharedState) -> Option<Router<SharedState>> {
    if state.storage.is_empty() {
        return None;
    }
    // Deliberately no `DefaultBodyLimit` layer. It would not do anything here:
    // the upload takes the raw `Body` so it can stream, and that extractor never
    // consults the limit — a layer would only imply a protection the surface
    // does not have. The real gate is the running byte count in `upload`, which
    // holds the body to the column's own `max_bytes` and abandons it mid-stream.
    let mut router =
        Router::new().route("/v1/files/complete/{id}", post(complete).options(preflight));
    // The engine serves bytes only for a backend that has no store of its own.
    // A deployment whose files all live in S3 has no route that reads a disk.
    if state
        .storage
        .attachments()
        .any(|spec| matches!(state.storage.backend_for(spec), Some(Backend::Local(_))))
    {
        router = router.route(
            "/v1/files/{id}",
            put(upload).get(download).options(preflight),
        );
    }
    Some(router)
}

/// `POST /v1/files/complete/{id}`
async fn complete(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(capability): Query<Capability>,
    headers: HeaderMap,
) -> Response {
    let mut response = complete_inner(State(state.clone()), AxumPath(id), Query(capability)).await;
    apply_cors(&state, &headers, &mut response);
    log_outcome("complete", id, &response);
    response
}

/// Answer a browser's preflight. Reporting an upload finished is a cross-origin
/// POST, which no browser will send unasked.
async fn preflight(State(state): State<SharedState>, headers: HeaderMap) -> Response {
    let mut response = StatusCode::NO_CONTENT.into_response();
    apply_cors(&state, &headers, &mut response);
    response
}

/// Add the cross-origin headers this deployment declared, if the request came
/// from an origin it allows. Declaring none mounts no CORS at all.
fn apply_cors(state: &SharedState, request: &HeaderMap, response: &mut Response) {
    let cors = state.storage.cors();
    if cors.is_empty() {
        return;
    }
    let Some(origin) = request
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
    else {
        return;
    };
    if !cors.allows(origin) {
        return;
    }
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(origin) {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
    }
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, PUT, POST, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("content-type"),
    );
    if let Ok(value) = HeaderValue::from_str(&cors.max_age_seconds.to_string()) {
        headers.insert(header::ACCESS_CONTROL_MAX_AGE, value);
    }
    // The allowed origin varies by request, so a cache must not reuse one
    // origin's response for another.
    headers.insert(header::VARY, HeaderValue::from_static("Origin"));
}

/// Every file-route outcome, at one event per request.
///
/// Without this the surface is silent: a forged signature, an object that was
/// never uploaded and an unreachable store all look identical to a deployment
/// reading its logs.
fn log_outcome(route: &'static str, id: Uuid, response: &Response) {
    let status = response.status();
    if status.is_success() || status == StatusCode::NOT_MODIFIED {
        tracing::info!(target: "donat::files", route, %id, status = status.as_u16(), "file request");
    } else {
        tracing::warn!(target: "donat::files", route, %id, status = status.as_u16(), "file request refused");
    }
}

/// One upload row, as the routes need it.
struct Upload {
    id: Uuid,
    attachment: String,
    backend: String,
    object_key: String,
    declared_bytes: u64,
    media_type: String,
    /// What the engine measured, once it has.
    byte_size: Option<i64>,
    state: String,
}

/// Load one upload row and the limits of the column it belongs to.
async fn load_upload(state: &SharedState, id: Uuid) -> Option<(Upload, AttachmentLimits)> {
    let pool = storage_pool(state).await?;
    let client = pool.get().await.ok()?;
    let row = client
        .query_opt(
            "SELECT id, attachment, backend, object_key, declared_bytes, media_type, \
             byte_size, state \
             FROM donat.file_uploads WHERE id = $1 AND expires_at > now()",
            &[&id],
        )
        .await
        .ok()??;
    let upload = Upload {
        id: row.get("id"),
        attachment: row.get("attachment"),
        backend: row.get("backend"),
        object_key: row.get("object_key"),
        declared_bytes: row.get::<_, i64>("declared_bytes").max(0) as u64,
        media_type: row.get("media_type"),
        byte_size: row.get("byte_size"),
        state: row.get("state"),
    };
    let spec = state.storage.attachment(&upload.attachment)?;
    let limits = AttachmentLimits {
        max_bytes: spec.max_bytes,
    };
    Some((upload, limits))
}

/// The part of the declaration the route needs, copied out so the borrow on the
/// registry ends with the lookup.
struct AttachmentLimits {
    max_bytes: u64,
}

/// The pool holding `donat.file_uploads`. Attachments are Postgres-only and
/// every declaration was checked against a Postgres source at load time.
async fn storage_pool(state: &SharedState) -> Option<deadpool_postgres::Pool> {
    let source = state.storage.attachments().next()?.source.clone();
    match state.source_pool(&source).await {
        Some(pool) => Some(pool),
        None => state.default_pool().await,
    }
}

/// `POST /v1/files/complete/{id}` — the S3 backend's completion call.
///
/// The bytes never pass through the engine, so the engine asks the provider
/// what it actually received. Recording a size the client merely promised
/// would let a claim succeed for an object that was never uploaded.
async fn complete_inner(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(capability): Query<Capability>,
) -> Response {
    if !state
        .storage
        .verify_token(PURPOSE_COMPLETE, id, capability.exp, &capability.sig)
    {
        return (StatusCode::FORBIDDEN, "invalid or expired completion URL").into_response();
    }
    let Some((upload, spec)) = load_upload(&state, id).await else {
        return (StatusCode::NOT_FOUND, "unknown upload").into_response();
    };
    if upload.state != "pending" {
        return (StatusCode::CONFLICT, "upload is already claimed").into_response();
    }
    let s3 = match state.storage.backend(&upload.backend) {
        Some(Backend::S3(s3)) => s3,
        // The engine measured the bytes itself as the PUT streamed them in, so
        // there is nothing left to ask a store. Answered all the same, so one
        // client works against either backend.
        Some(Backend::Local(local)) => {
            if matches!(upload.byte_size, Some(size) if size > 0) {
                return StatusCode::NO_CONTENT.into_response();
            }
            // The bytes may be on disk with their size never recorded — the
            // PUT stored them and then lost the database. Measuring them here
            // is the disk's equivalent of asking S3, and what lets the upload
            // be claimed after all.
            return match adopt_stored(&state, &upload, &spec, local).await {
                Some(Ok(())) => StatusCode::NO_CONTENT.into_response(),
                Some(Err(response)) => response,
                None => (StatusCode::NOT_FOUND, "the object was not uploaded").into_response(),
            };
        }
        None => return (StatusCode::NOT_FOUND, "unknown upload").into_response(),
    };

    // Already finished. A staging key is `<key>/<id>.part` and a final key is
    // `<key>/<id>`, so the row naming its final key can only mean an earlier
    // call got all the way through — and a client whose POST timed out after
    // the server had finished is exactly the caller who retries. Running the
    // rest again would presign a copy from the final key to itself, which S3
    // refuses with a 400 this handler reports as a 502: a failure for a file
    // that is stored and claimable. The comment below already promised this
    // was safe to repeat; now it is.
    // A staging key ends in `.part` and a final key does not, so a row naming
    // a final key can only mean an earlier call got all the way through — and
    // a client whose POST timed out after the server had finished is exactly
    // the caller who retries.
    //
    // Tested on the suffix rather than by recomputing the canonical key: once
    // an object lives under its tenant's prefix, recomputing needs the tenant,
    // and the tenant is a property of the *request that minted it* rather than
    // of the one completing it. The stored key is the engine's own, written
    // when the URL was signed, and this handler already trusts it as the HEAD
    // target and the copy source.
    if !upload.object_key.ends_with(STAGING_SUFFIX) {
        return StatusCode::NO_CONTENT.into_response();
    }

    let url = s3.presign("HEAD", &upload.object_key, Utc::now(), 60);
    let response = match state
        .http
        .head(&url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => {
            return (StatusCode::BAD_GATEWAY, "storage did not answer").into_response();
        }
    };
    if !response.status().is_success() {
        return (StatusCode::NOT_FOUND, "the object was not uploaded").into_response();
    }
    // Read the header rather than the decoded body: a HEAD response has no
    // body, so the body's length is always zero and would fail every check.
    let Some(size) = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<i64>().ok())
    else {
        return (StatusCode::BAD_GATEWAY, "storage reported no size").into_response();
    };
    if size <= 0 || size as u64 > spec.max_bytes || size as u64 > upload.declared_bytes {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "the stored object exceeds the accepted size",
        )
            .into_response();
    }

    // Move the verified bytes out from under the presigned URL that wrote them.
    // That URL stays valid for its whole lifetime and cannot be revoked, so
    // leaving the file at the address it writes to would let a caller replace
    // content the claim had already certified. Whatever a late PUT stores at the
    // staging key afterwards is an orphan nothing references.
    if state.storage.attachment(&upload.attachment).is_none() {
        return (StatusCode::NOT_FOUND, "unknown upload").into_response();
    }
    let staging_key = upload.object_key.clone();
    // The destination is the staging address without its suffix, so the bytes
    // land in the same prefix they were staged in — a tenant's own, when the
    // deployment has tenants.
    let final_key = staging_key
        .strip_suffix(STAGING_SUFFIX)
        .unwrap_or(&staging_key)
        .to_string();
    let (copy_url, copy_headers) = s3.presign_copy(&staging_key, &final_key, Utc::now(), 60);
    let mut request = state.http.put(&copy_url).timeout(Duration::from_secs(20));
    for (name, value) in &copy_headers {
        request = request.header(name, value);
    }
    match request.send().await {
        Ok(response) if response.status().is_success() => {}
        Ok(response) => {
            tracing::warn!(target: "donat::files", %id, status = %response.status(),
                "storage refused to finalize an upload");
            return (
                StatusCode::BAD_GATEWAY,
                "storage refused to finalize the upload",
            )
                .into_response();
        }
        Err(_) => {
            return (StatusCode::BAD_GATEWAY, "storage did not answer").into_response();
        }
    }
    // Point the row at the final key *before* dropping the staging object. The
    // other order loses a file to a crash in between: the row would still name
    // an object that no longer exists, and the copy nothing points at is an
    // orphan the collector cannot see. This way the worst case is one stale
    // staging object, and repeating the call still works.
    if let Err(message) = finalize_upload(&state, upload.id, &final_key, size).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, message).into_response();
    }

    let delete_url = s3.presign("DELETE", &staging_key, Utc::now(), 60);
    if let Err(error) = state
        .http
        .delete(&delete_url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
    {
        tracing::warn!(target: "donat::files", %id, error = %error,
            "cannot delete a staged object");
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Record the verified size and the address the bytes now live at.
async fn finalize_upload(
    state: &SharedState,
    id: Uuid,
    object_key: &str,
    size: i64,
) -> Result<(), &'static str> {
    let pool = storage_pool(state).await.ok_or("no storage source")?;
    let client = pool.get().await.map_err(|_| "no storage source")?;
    let updated = client
        .execute(
            "UPDATE donat.file_uploads SET byte_size = $2, object_key = $3 \
             WHERE id = $1 AND state = 'pending'",
            &[&id, &size, &object_key],
        )
        .await
        .map_err(|_| "cannot record the upload")?;
    if updated == 0 {
        return Err("the upload was claimed before it was finalized");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The local backend's own routes
// ---------------------------------------------------------------------------

/// `PUT /v1/files/{id}` — a `local` backend's upload.
///
/// The capability is the signature; no cookie, token or session is read. The
/// path is the upload id and nothing else, and the bytes go to the key the
/// engine recorded for that id — which, on a local backend, is the id again.
async fn upload(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(capability): Query<Capability>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let mut response = upload_inner(&state, id, capability, &headers, body).await;
    apply_cors(&state, &headers, &mut response);
    log_outcome("upload", id, &response);
    response
}

async fn upload_inner(
    state: &SharedState,
    id: Uuid,
    capability: Capability,
    headers: &HeaderMap,
    body: Body,
) -> Response {
    if !state
        .storage
        .verify_token(PURPOSE_UPLOAD, id, capability.exp, &capability.sig)
    {
        return (StatusCode::FORBIDDEN, "invalid or expired upload URL").into_response();
    }
    let Some((upload, spec)) = load_upload(state, id).await else {
        return (StatusCode::NOT_FOUND, "unknown upload").into_response();
    };
    let Some(Backend::Local(local)) = state.storage.backend(&upload.backend) else {
        return (StatusCode::NOT_FOUND, "unknown upload").into_response();
    };
    if upload.state != "pending" || upload.byte_size.is_some() {
        return (StatusCode::CONFLICT, "the upload already has its bytes").into_response();
    }
    // Bytes stored by an earlier PUT whose size never reached the row: record
    // them rather than refuse every retry, which would leave an upload that
    // can neither be written nor claimed.
    match adopt_stored(state, &upload, &spec, local).await {
        Some(Ok(())) => {
            return (StatusCode::CONFLICT, "the upload already has its bytes").into_response();
        }
        Some(Err(response)) => return response,
        None => {}
    }
    // The media type was checked against the column when the URL was minted;
    // the body must be what was declared, exactly as a presigned S3 URL that
    // binds `content-type` would require.
    let sent_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if sent_type != upload.media_type {
        return (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "the content type is not the one the upload was requested for",
        )
            .into_response();
    }
    // Never more than the column admits, nor more than the caller declared.
    let limit = spec.max_bytes.min(upload.declared_bytes);
    // A declared length over the limit is refused before a byte is read; the
    // running count below is what holds a body that lies about its length.
    if let Some(length) = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        && length > limit
    {
        return (
            StatusCode::PAYLOAD_TOO_LARGE,
            "the body exceeds the accepted size",
        )
            .into_response();
    }

    let stream = body.into_data_stream().boxed();
    let size = match file_disk::write_stream(local, &upload.object_key, limit, stream).await {
        Ok(size) => size,
        Err(DiskError::TooLarge) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                "the body exceeds the accepted size",
            )
                .into_response();
        }
        Err(DiskError::AlreadyExists) => {
            // Another PUT for this id published first; its bytes stand.
            if let Some(Err(response)) = adopt_stored(state, &upload, &spec, local).await {
                return response;
            }
            return (StatusCode::CONFLICT, "the upload already has its bytes").into_response();
        }
        Err(DiskError::Body) => {
            return (StatusCode::BAD_REQUEST, "the body was interrupted").into_response();
        }
        Err(error) => {
            tracing::warn!(target: "donat::files", %id, error = %error,
                "cannot store an upload on disk");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the upload could not be stored",
            )
                .into_response();
        }
    };
    if size == 0 {
        // Nothing a claim may certify; the empty object is removed again so
        // the id stays usable for the upload it was minted for.
        let _ = file_disk::delete(local, &upload.object_key).await;
        return (StatusCode::BAD_REQUEST, "the body is empty").into_response();
    }
    // The size the claim gate requires is the one the engine counted. The row
    // already names the key the bytes were written to, so only the size moves.
    if let Err(message) = record_size(state, upload.id, size as i64).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, message).into_response();
    }
    StatusCode::OK.into_response()
}

/// Record the size of bytes already on disk for a pending upload whose row has
/// none. `None` when nothing is stored; otherwise the outcome of recording.
///
/// Only bytes this engine wrote can be there — the key is the upload id and the
/// write that put them there held them to this same limit — but the limit is
/// applied again, so a file placed by hand cannot be claimed past it.
async fn adopt_stored(
    state: &SharedState,
    upload: &Upload,
    spec: &AttachmentLimits,
    local: &donat_storage::LocalBackend,
) -> Option<Result<(), Response>> {
    let size = match file_disk::size(local, &upload.object_key).await {
        Ok(Some(size)) => size,
        Ok(None) => return None,
        Err(error) => {
            tracing::warn!(target: "donat::files", id = %upload.id, error = %error,
                "cannot measure an upload on disk");
            return Some(Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                "the upload could not be measured",
            )
                .into_response()));
        }
    };
    if size == 0 || size > spec.max_bytes.min(upload.declared_bytes) {
        return Some(Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "the stored object exceeds the accepted size",
        )
            .into_response()));
    }
    match record_size(state, upload.id, size as i64).await {
        Ok(()) => Some(Ok(())),
        Err(message) => Some(Err(
            (StatusCode::INTERNAL_SERVER_ERROR, message).into_response()
        )),
    }
}

/// Record what the engine counted, once.
async fn record_size(state: &SharedState, id: Uuid, size: i64) -> Result<(), &'static str> {
    let pool = storage_pool(state).await.ok_or("no storage source")?;
    let client = pool.get().await.map_err(|_| "no storage source")?;
    let updated = client
        .execute(
            "UPDATE donat.file_uploads SET byte_size = $2 \
             WHERE id = $1 AND state = 'pending' AND byte_size IS NULL",
            &[&id, &size],
        )
        .await
        .map_err(|_| "cannot record the upload")?;
    if updated == 0 {
        return Err("the upload changed while its bytes were stored");
    }
    Ok(())
}

/// `GET /v1/files/{id}` — a `local` backend's download.
///
/// Whatever the bytes are, the response makes a browser treat them as a file
/// to save and never as a page of the API's origin: `attachment`, `nosniff`,
/// a sandboxing CSP that allows nothing, and a resource policy that keeps
/// other origins from embedding it.
async fn download(
    State(state): State<SharedState>,
    AxumPath(id): AxumPath<Uuid>,
    Query(capability): Query<Capability>,
    headers: HeaderMap,
) -> Response {
    let mut response = download_inner(&state, id, capability).await;
    protect(&mut response, !state.storage.cors().is_empty());
    apply_cors(&state, &headers, &mut response);
    log_outcome("download", id, &response);
    response
}

async fn download_inner(state: &SharedState, id: Uuid, capability: Capability) -> Response {
    if !state
        .storage
        .verify_token(PURPOSE_DOWNLOAD, id, capability.exp, &capability.sig)
    {
        return (StatusCode::FORBIDDEN, "invalid or expired download URL").into_response();
    }
    let Some(stored) = load_stored(state, id).await else {
        return (StatusCode::NOT_FOUND, "no such file").into_response();
    };
    let Some(Backend::Local(local)) = state.storage.backend(&stored.backend) else {
        return (StatusCode::NOT_FOUND, "no such file").into_response();
    };
    let result = match file_disk::read(local, &stored.object_key).await {
        Ok(result) => result,
        Err(DiskError::NotFound) => {
            return (StatusCode::NOT_FOUND, "no such file").into_response();
        }
        Err(error) => {
            tracing::warn!(target: "donat::files", %id, error = %error,
                "cannot read a file from disk");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                "the file could not be read",
            )
                .into_response();
        }
    };
    let size = result.meta.size;
    let mut response = Response::new(Body::from_stream(result.into_stream()));
    let headers = response.headers_mut();
    let media_type = HeaderValue::from_str(&stored.media_type)
        .ok()
        .filter(is_media_type)
        .unwrap_or_else(|| HeaderValue::from_static("application/octet-stream"));
    headers.insert(header::CONTENT_TYPE, media_type);
    if let Ok(value) = HeaderValue::from_str(&size.to_string()) {
        headers.insert(header::CONTENT_LENGTH, value);
    }
    if let Ok(value) = HeaderValue::from_str(&content_disposition(&stored.file_name)) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    // The URL is a capability, and the bytes may be anybody's document: no
    // cache keeps them, a shared one least of all.
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    response
}

/// The headers every answer of the download route carries, an error included.
///
/// `Cross-Origin-Resource-Policy` is `same-site` unless the deployment declared
/// browser origins in `storage.yaml` `cors`: then a front end on another site is
/// expected to show these files (an `<img>` of an avatar), and `cross-origin`
/// is what lets it. The capability in the URL is still the whole authorization
/// either way; the policy only stops an unrelated site from embedding a URL it
/// somehow holds, which is all it can do.
fn protect(response: &mut Response, cross_origin: bool) {
    let headers = response.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("sandbox; default-src 'none'"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static(if cross_origin {
            "cross-origin"
        } else {
            "same-site"
        }),
    );
    // The capability is in the query string; a page that links onward must
    // not hand it to the next site.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    if !response.status().is_success() {
        return;
    }
    if !response.headers().contains_key(header::CONTENT_DISPOSITION) {
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }
}

/// A stored media type is served only when it reads as one: `type/subtype`,
/// optionally with parameters, in visible ASCII. Anything else is served as
/// opaque bytes.
fn is_media_type(value: &HeaderValue) -> bool {
    let Ok(text) = value.to_str() else {
        return false;
    };
    let essence = text.split(';').next().unwrap_or_default().trim();
    let Some((kind, subtype)) = essence.split_once('/') else {
        return false;
    };
    let token = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&-^_.+".contains(&b))
    };
    token(kind) && token(subtype)
}

/// `attachment; filename="…"; filename*=UTF-8''…` (RFC 6266, RFC 8187).
///
/// The name is the one recorded when the URL was minted, which a caller chose,
/// so it is reduced to its last path segment and stripped of control
/// characters; the quoted fallback keeps only printable ASCII without quotes
/// or backslashes, and the extended form percent-encodes everything else.
fn content_disposition(file_name: &str) -> String {
    let base = file_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>();
    let base = base.trim();
    let base = if base.is_empty() || base == "." || base == ".." {
        "file"
    } else {
        base
    };
    let fallback: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut encoded = String::new();
    for byte in base.bytes() {
        if byte.is_ascii_alphanumeric() || b"!#$&+-.^_`|~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

/// A claimed file, as the download route needs it.
struct Stored {
    backend: String,
    object_key: String,
    file_name: String,
    media_type: String,
}

/// A claimed upload, whatever its upload window was: a download outlives it.
/// A pending one is bytes nobody bound to a column yet, which no row's select
/// permission could have produced a URL for.
async fn load_stored(state: &SharedState, id: Uuid) -> Option<Stored> {
    let pool = storage_pool(state).await?;
    let client = pool.get().await.ok()?;
    let row = client
        .query_opt(
            "SELECT backend, object_key, file_name, media_type \
             FROM donat.file_uploads WHERE id = $1 AND state = 'claimed'",
            &[&id],
        )
        .await
        .ok()??;
    Some(Stored {
        backend: row.get("backend"),
        object_key: row.get("object_key"),
        file_name: row.get("file_name"),
        media_type: row.get("media_type"),
    })
}

// ---------------------------------------------------------------------------
// The collector
// ---------------------------------------------------------------------------

/// Start the collector, or nothing when no table declares an attachment.
pub fn spawn(
    state: SharedState,
    shutdown: tokio_util::sync::CancellationToken,
    tasks: &tokio_util::task::TaskTracker,
) {
    if state.storage.is_empty() {
        return;
    }
    tasks.spawn(async move { run(state, shutdown).await });
}

async fn run(state: SharedState, shutdown: tokio_util::sync::CancellationToken) {
    // Days by declaration, seconds by environment: the interval is a
    // deployment's policy, but a test needs to watch one pass finish.
    let interval = match std::env::var("DONAT_FILES_GC_INTERVAL_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        Some(seconds) => Duration::from_secs(seconds.max(1)),
        None => Duration::from_secs(state.storage.gc().every_days.max(1) as u64 * 86_400),
    };
    tracing::info!(
        interval_seconds = interval.as_secs(),
        "file collector started"
    );
    loop {
        if let Err(error) = collect(&state).await {
            tracing::warn!(error = %error, "file collection failed");
        }
        // An object the pass did not reach stays claimed by its row, so the
        // next start collects it. Nothing is lost by stopping here.
        if !crate::shutdown::idle(interval, &shutdown).await {
            tracing::info!("file collector stopped");
            return;
        }
    }
}

/// How many candidates one query considers. Also the signal that there may be
/// more behind it: a short batch is the end of the queue.
const COLLECT_BATCH: usize = 500;

/// One collection pass. Returns how many objects it reclaimed.
pub async fn collect(state: &SharedState) -> anyhow::Result<usize> {
    let gc = state.storage.gc().clone();
    let pool = storage_pool(state)
        .await
        .ok_or_else(|| anyhow::anyhow!("no storage source"))?;
    let mut client = pool.get().await?;
    let mut reclaimed = 0;

    // 1. Uploads nobody claimed. Their expiry has already passed; the TTL is
    //    the extra grace on top of it.
    //
    //    Batched, but drained: a pass that stopped after one batch would delete
    //    at most `COLLECT_BATCH` objects per interval, which a caller can
    //    out-create by orders of magnitude. Candidates are only listed here —
    //    each one is claimed inside `reclaim`, which is what keeps two engine
    //    replicas off the same row.
    loop {
        let pending = client
            .query(
                "SELECT id FROM donat.file_uploads \
                 WHERE state = 'pending' AND expires_at < now() - ($1 || ' days')::interval \
                 ORDER BY expires_at LIMIT $2",
                &[&gc.pending_ttl_days.to_string(), &(COLLECT_BATCH as i64)],
            )
            .await?;
        let batch = pending.len();
        let progressed = reclaim_all(state, &mut client, pending).await?;
        reclaimed += progressed;
        if !drain_continues(batch, progressed) {
            break;
        }
    }

    // 2. Objects no row references any more. The declaration knows which
    //    column points at them, so this is one NOT EXISTS per declaration
    //    rather than a scan of the whole database.
    for attachment in state.storage.attachments() {
        let sql = format!(
            "SELECT f.id FROM donat.file_uploads f \
             WHERE f.attachment = $1 AND f.state = 'claimed' \
               AND f.claimed_at < now() - ($2 || ' days')::interval \
               AND NOT EXISTS (SELECT 1 FROM {schema}.{table} t WHERE t.{column} = f.id) \
             ORDER BY f.claimed_at LIMIT $3",
            schema = quote_ident(&attachment.schema),
            table = quote_ident(&attachment.table),
            column = quote_ident(&attachment.column),
        );
        loop {
            let orphans = client
                .query(
                    &sql,
                    &[
                        &attachment.key,
                        &gc.orphan_grace_days.to_string(),
                        &(COLLECT_BATCH as i64),
                    ],
                )
                .await?;
            let batch = orphans.len();
            let progressed = reclaim_all(state, &mut client, orphans).await?;
            reclaimed += progressed;
            if !drain_continues(batch, progressed) {
                break;
            }
        }
    }

    // 3. On a `local` backend, staging files a crash left between the end of a
    //    write and its publish. No row names them, so steps 1 and 2 never do.
    for local in state.storage.local_backends() {
        match file_disk::sweep_staging(local, file_disk::STAGING_GRACE).await {
            Ok(removed) => reclaimed += removed,
            Err(error) => {
                tracing::warn!(backend = %local.name, error = %error,
                    "cannot sweep staging files");
            }
        }
    }
    Ok(reclaimed)
}

/// Whether the drain should ask for another batch.
///
/// A short batch is the end of the queue. A full batch that reclaimed nothing
/// means every candidate is either held by another replica or currently
/// unreclaimable — an unreachable object store, most likely. Asking again
/// would re-read the same rows forever, holding a pooled connection and
/// retrying each object on its own 20-second timeout; the next scheduled pass
/// is the right place to try again.
fn drain_continues(batch: usize, reclaimed: usize) -> bool {
    batch >= COLLECT_BATCH && reclaimed > 0
}

/// Reclaim each candidate, counting the ones that were actually collected.
async fn reclaim_all(
    state: &SharedState,
    client: &mut deadpool_postgres::Client,
    candidates: Vec<tokio_postgres::Row>,
) -> anyhow::Result<usize> {
    let mut reclaimed = 0;
    for row in candidates {
        let id: Uuid = row.get("id");
        reclaimed += reclaim(state, client, id).await? as usize;
    }
    Ok(reclaimed)
}

/// Delete one object, then its row.
///
/// The row is claimed for the whole sequence with `FOR UPDATE SKIP LOCKED`, so
/// a second replica collecting at the same moment skips it rather than
/// deleting the same object twice. The claim has to be a transaction: outside
/// one, every statement commits on its own and the lock is gone before the
/// object is.
///
/// The order inside it is deliberate: a storage failure leaves the row in
/// place, so the next pass retries instead of forgetting an object nobody can
/// reach any more. A missing object counts as deleted — that is the state the
/// row was claiming.
async fn reclaim(
    state: &SharedState,
    client: &mut deadpool_postgres::Client,
    id: Uuid,
) -> anyhow::Result<bool> {
    let transaction = client.transaction().await?;
    let Some(row) = transaction
        .query_opt(
            "SELECT backend, object_key FROM donat.file_uploads \
             WHERE id = $1 FOR UPDATE SKIP LOCKED",
            &[&id],
        )
        .await?
    else {
        // Another replica holds it, or it is already gone.
        return Ok(false);
    };
    let backend: String = row.get("backend");
    let object_key: String = row.get("object_key");

    let removed = match state.storage.backend(&backend) {
        Some(Backend::Local(local)) => match file_disk::delete(local, &object_key).await {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(%id, error = %error, "cannot delete a file from disk");
                false
            }
        },
        Some(Backend::S3(s3)) => {
            let url = s3.presign("DELETE", &object_key, Utc::now(), 60);
            match state
                .http
                .delete(&url)
                .timeout(Duration::from_secs(20))
                .send()
                .await
            {
                Ok(response) if response.status().is_success() || response.status() == 404 => true,
                Ok(response) => {
                    tracing::warn!(%id, status = %response.status(), "storage refused a delete");
                    false
                }
                Err(error) => {
                    tracing::warn!(%id, error = %error, "cannot reach storage to delete");
                    false
                }
            }
        }
        // The backend is gone from metadata: the row would otherwise be
        // retried forever, and the engine cannot reach the object either way.
        None => {
            tracing::warn!(%id, %backend, "collecting a row whose backend is no longer declared");
            true
        }
    };
    if !removed {
        // Releases the claim; the row stays for the next pass.
        transaction.rollback().await?;
        return Ok(false);
    }
    transaction
        .execute("DELETE FROM donat.file_uploads WHERE id = $1", &[&id])
        .await?;
    transaction.commit().await?;
    Ok(true)
}

fn quote_ident(ident: &str) -> String {
    donat_sqlgen::quote_ident(ident)
}

#[cfg(test)]
mod tests {
    use super::{COLLECT_BATCH, content_disposition, drain_continues, is_media_type};
    use axum::http::HeaderValue;

    /// The name a caller chose is reduced to something a header can carry and
    /// a browser cannot read as a path, with the full name in RFC 8187 form.
    #[test]
    fn a_download_names_the_file_without_trusting_the_name() {
        assert_eq!(
            content_disposition("cat.png"),
            "attachment; filename=\"cat.png\"; filename*=UTF-8''cat.png"
        );
        assert_eq!(
            content_disposition("../../etc/passwd"),
            "attachment; filename=\"passwd\"; filename*=UTF-8''passwd"
        );
        assert_eq!(
            content_disposition("a\"b\r\nSet-Cookie: x.txt"),
            "attachment; filename=\"a_bSet-Cookie: x.txt\"; \
             filename*=UTF-8''a%22bSet-Cookie%3A%20x.txt"
        );
        assert_eq!(
            content_disposition("счёт.pdf"),
            "attachment; filename=\"____.pdf\"; \
             filename*=UTF-8''%D1%81%D1%87%D1%91%D1%82.pdf"
        );
        assert_eq!(
            content_disposition(".."),
            "attachment; filename=\"file\"; filename*=UTF-8''file"
        );
        // Every result is a valid header value.
        for name in ["cat.png", "a\u{0}b", "x\ty", "😀.png"] {
            assert!(
                HeaderValue::from_str(&content_disposition(name)).is_ok(),
                "{name}"
            );
        }
    }

    #[test]
    fn only_a_media_type_is_served_as_one() {
        for good in [
            "image/png",
            "text/plain; charset=utf-8",
            "application/vnd.ms-excel",
        ] {
            assert!(is_media_type(&HeaderValue::from_static(good)), "{good}");
        }
        for bad in ["png", "image/", "/png", "text/html<script>", "a b/c"] {
            assert!(!is_media_type(&HeaderValue::from_static(bad)), "{bad}");
        }
    }

    /// The drain keeps going while there is more to collect, and stops when
    /// there is not — including the case that used to spin forever: a full
    /// batch that reclaims nothing because the object store is unreachable.
    #[test]
    fn a_drain_that_cannot_progress_stops() {
        // More behind this batch, and progress being made: ask again.
        assert!(drain_continues(COLLECT_BATCH, COLLECT_BATCH));
        assert!(drain_continues(COLLECT_BATCH, 1));

        // A short batch is the end of the queue.
        assert!(!drain_continues(COLLECT_BATCH - 1, COLLECT_BATCH - 1));
        assert!(!drain_continues(0, 0));

        // A full batch that collected nothing: every candidate is held by
        // another replica or currently unreclaimable. Asking again would
        // re-read the same rows until the object store comes back, one
        // 20-second timeout at a time, holding a pooled connection throughout.
        assert!(!drain_continues(COLLECT_BATCH, 0));
    }
}
