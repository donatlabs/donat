//! File attachments on the engine's own disk (ADR declarative-saas/105).
//!
//! A `local` backend has no object store to presign anything, so the engine
//! serves `PUT` and `GET /v1/files/{id}` itself, under the same signature the
//! completion call carries. These cases follow the round trip a client makes
//! and every refusal that makes serving caller-supplied bytes from the API's
//! origin safe: a capability for one purpose only, a body held to its limit
//! while it streams, a download a browser can only save, and a collector that
//! removes from disk what nothing references.
//!
//! It needs no object store, which is why it lives with the contract suites
//! rather than beside `tests/system/file_attachments.rs`.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use donat_conformance::{Suite, VALIDATE_SESSION_ENV, engine_binary};
use serde_json::{Value as Json, json};

const SIGNING_SECRET: &str = "donat-conformance-local-file-signing-secret";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n-- pretend this is an image --";

fn client(db_url: &str) -> postgres::Client {
    postgres::Client::connect(db_url, postgres::NoTls).expect("connect suite db")
}

/// A directory of the suite's own, removed when the test ends.
struct Directory(PathBuf);

impl Directory {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "donat-conf-files-local-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&path).expect("create the files directory");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Every entry, staging files included.
    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn headers(user: &str) -> Vec<(String, String)> {
    vec![
        ("X-Donat-Role".to_string(), "customer".to_string()),
        ("X-Donat-User-Id".to_string(), user.to_string()),
    ]
}

fn graphql(s: &donat_conformance::Running, user: &str, query: &str) -> Json {
    let (status, body) = s.post("/v1/graphql", &json!({ "query": query }), &headers(user));
    assert_eq!(status, 200, "unexpected status for {query}: {body}");
    body
}

/// A suite whose `pet.photo` is kept in `dir`.
fn suite(tag: &str, dir: &Directory) -> donat_conformance::Running {
    suite_with(tag, dir, json!({}))
}

/// The same, with `extra_storage` merged into `storage.yaml`.
fn suite_with(tag: &str, dir: &Directory, extra_storage: Json) -> donat_conformance::Running {
    let suite = Suite::new(&format!("files_local_{tag}"))
        .with_migrations()
        .env("DONAT_FILE_SIGNING_SECRET", SIGNING_SECRET)
        .env("DONAT_FILES_GC_INTERVAL_SECONDS", "1")
        .start();
    client(suite.db_url())
        .batch_execute(
            "CREATE TABLE public.pet (\
               id       uuid PRIMARY KEY DEFAULT gen_random_uuid(), \
               name     text NOT NULL, \
               owner_id text NOT NULL, \
               photo    uuid)",
        )
        .expect("create pet table");
    suite.add_select_permission_document(
        "pet",
        "customer",
        json!({ "columns": "*", "filter": { "owner_id": { "_eq": "X-Donat-User-Id" } } }),
    );
    suite.add_insert_permission_document(
        "pet",
        "customer",
        json!({
            "columns": ["name", "owner_id", "photo"],
            "check": { "owner_id": { "_eq": "X-Donat-User-Id" } }
        }),
    );
    suite.add_attachment(
        "pet",
        json!({
            "column": "photo",
            "backend": "disk",
            "max_bytes": 64,
            "media_types": ["image/png"]
        }),
    );
    let mut storage = json!({
        "backends": [{
            "name": "disk",
            "kind": "local",
            "path": dir.path().to_str().unwrap()
        }],
        "signing": { "secret": { "value_from_env": "DONAT_FILE_SIGNING_SECRET" } }
    });
    for (key, value) in extra_storage.as_object().cloned().unwrap_or_default() {
        storage[key] = value;
    }
    suite.set_storage(serde_json::from_value(storage).expect("storage metadata"));
    suite
}

fn request_upload(s: &donat_conformance::Running, user: &str, size: usize) -> Json {
    let body = graphql(
        s,
        user,
        &format!(
            "mutation {{ donat_request_file_upload(attachment: public_pet_photo, \
             file_name: \"cat.png\", media_type: \"image/png\", size: {size}) \
             {{ id url method headers {{ name value }} complete_url expires_at }} }}"
        ),
    );
    assert!(
        body.get("errors").is_none(),
        "upload request failed: {body}"
    );
    body["data"]["donat_request_file_upload"].clone()
}

/// PUT the bytes where the engine said, with the headers it said to send.
fn put_bytes(s: &donat_conformance::Running, upload: &Json, bytes: &[u8]) -> u16 {
    let sent: Vec<(String, String)> = upload["headers"]
        .as_array()
        .expect("headers")
        .iter()
        .filter(|h| h["name"] != json!("Content-Length"))
        .map(|h| {
            (
                h["name"].as_str().unwrap().to_string(),
                h["value"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let borrowed: Vec<(&str, &str)> = sent
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    s.request_url("PUT", upload["url"].as_str().unwrap(), bytes, &borrowed)
        .0
}

fn insert_pet(s: &donat_conformance::Running, user: &str, name: &str, id: &str) -> Json {
    graphql(
        s,
        user,
        &format!(
            "mutation {{ insert_pet_one(object: {{name: \"{name}\", owner_id: \"{user}\", \
             photo: \"{id}\"}}) {{ id }} }}"
        ),
    )
}

/// The whole flow up to a stored, claimed file. Returns the upload id.
fn store_file(s: &donat_conformance::Running, user: &str, name: &str) -> String {
    let upload = request_upload(s, user, PNG.len());
    let id = upload["id"].as_str().unwrap().to_string();
    assert_eq!(put_bytes(s, &upload, PNG), 200, "the engine took the PUT");
    let inserted = insert_pet(s, user, name, &id);
    assert!(
        inserted.get("errors").is_none(),
        "insert failed: {inserted}"
    );
    id
}

fn download_url(s: &donat_conformance::Running, user: &str) -> String {
    let read = graphql(s, user, "query { pet { photo { url } } }");
    read["data"]["pet"][0]["photo"]["url"]
        .as_str()
        .expect("download url")
        .to_string()
}

/// An engine URL for `id`, signed in the database from the deployment secret
/// the way the engine signs: the day key is `HMAC(context || secret, day)`,
/// and `donat.file_url` does the rest. Lets a case mint what the engine never
/// would — a URL for another purpose, or one that has already expired.
fn self_signed(s: &donat_conformance::Running, purpose: &str, id: &str, expires: i64) -> String {
    let day = chrono_day(expires);
    client(s.db_url())
        .query_one(
            "SELECT donat.file_url(\
               hmac(convert_to($1, 'UTF8'), convert_to('donat-file-v1' || $2, 'UTF8'), 'sha256'), \
               $3, '/v1/files/', $4::text::uuid, $5)",
            &[&day, &SIGNING_SECRET, &purpose, &id, &expires],
        )
        .expect("sign in SQL")
        .get(0)
}

/// `YYYYMMDD` of a Unix time, in UTC.
fn chrono_day(epoch: i64) -> String {
    let days = epoch.div_euclid(86_400);
    // Civil-from-days (Howard Hinnant), so the test needs no date crate.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}")
}

fn now_epoch() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn wait_until(mut condition: impl FnMut() -> bool, timeout: Duration, what: &str) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if condition() {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    panic!("timed out waiting for: {what}");
}

// ---------------------------------------------------------------------------
// The round trip
// ---------------------------------------------------------------------------

#[test]
fn a_file_travels_from_an_engine_url_to_disk_to_a_protected_download() {
    let dir = Directory::new("round_trip");
    let s = suite("round_trip", &dir);

    let upload = request_upload(&s, "u-1", PNG.len());
    let id = upload["id"].as_str().unwrap().to_string();
    let url = upload["url"].as_str().unwrap();
    assert_eq!(upload["method"], json!("PUT"));
    assert!(
        url.starts_with(&format!("/v1/files/{id}?exp=")) && url.contains("&sig="),
        "an engine-served upload URL carrying only the id was expected, got {url}"
    );

    assert_eq!(put_bytes(&s, &upload, PNG), 200);
    assert_eq!(
        dir.entries(),
        vec![id.clone()],
        "the bytes are kept under the id and nothing else"
    );
    assert_eq!(std::fs::read(dir.path().join(&id)).unwrap(), PNG);

    // Nothing left to verify, but the call a client written for S3 makes is
    // still answered.
    let (status, _) = s.request_url("POST", upload["complete_url"].as_str().unwrap(), b"", &[]);
    assert_eq!(status, 204, "completion is accepted");

    let inserted = insert_pet(&s, "u-1", "Kit", &id);
    assert!(
        inserted.get("errors").is_none(),
        "insert failed: {inserted}"
    );
    let read = graphql(
        &s,
        "u-1",
        "query { pet { photo { id file_name media_type size url } } }",
    );
    let photo = &read["data"]["pet"][0]["photo"];
    assert_eq!(photo["id"], json!(id));
    assert_eq!(
        photo["size"],
        json!(PNG.len()),
        "the size the engine counted"
    );

    // Signed per row by `donat.file_url` in the statement; the route verifies
    // it in Rust. A 200 is the two halves agreeing.
    let download = photo["url"].as_str().unwrap();
    assert!(
        download.starts_with(&format!("/v1/files/{id}?exp=")),
        "{download}"
    );
    let (status, body) = s.request_url("GET", download, b"", &[]);
    assert_eq!(status, 200, "the SQL-signed download URL was accepted");
    assert_eq!(body, PNG);

    let (status, headers) = s.request_url_with_headers("GET", download, b"", &[]);
    assert_eq!(status, 200);
    assert_eq!(header(&headers, "content-type"), Some("image/png"));
    assert_eq!(
        header(&headers, "content-disposition"),
        Some("attachment; filename=\"cat.png\"; filename*=UTF-8''cat.png")
    );
    assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
    assert_eq!(
        header(&headers, "content-security-policy"),
        Some("sandbox; default-src 'none'")
    );
    assert_eq!(
        header(&headers, "cross-origin-resource-policy"),
        Some("same-site"),
        "no browser origin is declared, so only the engine's own site embeds it"
    );
    assert_eq!(header(&headers, "set-cookie"), None);

    // The scheme is the documented one: a URL minted from the deployment
    // secret in SQL, by the same steps, is accepted too.
    let expires = now_epoch() + 120;
    let (status, body) = s.request_url("GET", &self_signed(&s, "download", &id, expires), b"", &[]);
    assert_eq!(status, 200);
    assert_eq!(body, PNG);
}

// ---------------------------------------------------------------------------
// The capability
// ---------------------------------------------------------------------------

#[test]
fn a_tampered_expired_or_wrong_purpose_url_is_refused() {
    let dir = Directory::new("capability");
    let s = suite("capability", &dir);
    let id = store_file(&s, "u-1", "Kit");
    let download = download_url(&s, "u-1");

    let tampered = download.replace("&sig=", "&sig=A");
    assert_eq!(s.request_url("GET", &tampered, b"", &[]).0, 403);
    let unsigned = download.split('?').next().unwrap().to_string();
    assert_eq!(
        s.request_url("GET", &unsigned, b"", &[]).0,
        400,
        "a URL without its capability does not even parse"
    );

    // Signed correctly, but expired a minute ago.
    let expired = self_signed(&s, "download", &id, now_epoch() - 60);
    assert_eq!(s.request_url("GET", &expired, b"", &[]).0, 403);

    // Signed correctly for another purpose: an upload URL does not read, and
    // the completion capability does not either.
    let future = now_epoch() + 120;
    for purpose in ["upload", "complete"] {
        let url = self_signed(&s, purpose, &id, future);
        assert_eq!(
            s.request_url("GET", &url, b"", &[]).0,
            403,
            "a {purpose} URL must not download"
        );
    }

    // And a download URL does not upload.
    let (status, _) = s.request_url("PUT", &download, PNG, &[("Content-Type", "image/png")]);
    assert_eq!(status, 403, "a download URL must not upload");

    // A refusal carries the same protections as a file would.
    let (_, headers) = s.request_url_with_headers("GET", &tampered, b"", &[]);
    assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
    assert_eq!(
        header(&headers, "content-security-policy"),
        Some("sandbox; default-src 'none'")
    );
}

#[test]
fn an_upload_nobody_claimed_cannot_be_downloaded() {
    let dir = Directory::new("unclaimed");
    let s = suite("unclaimed", &dir);
    let upload = request_upload(&s, "u-1", PNG.len());
    let id = upload["id"].as_str().unwrap().to_string();
    assert_eq!(put_bytes(&s, &upload, PNG), 200);

    let url = self_signed(&s, "download", &id, now_epoch() + 120);
    assert_eq!(
        s.request_url("GET", &url, b"", &[]).0,
        404,
        "bytes no row holds are nobody's to read"
    );
}

// ---------------------------------------------------------------------------
// The upload
// ---------------------------------------------------------------------------

#[test]
fn a_body_over_the_limit_is_refused_and_nothing_is_kept() {
    let dir = Directory::new("too_large");
    let s = suite("too_large", &dir);

    // A declared length over the size the URL was requested for.
    let upload = request_upload(&s, "u-1", 10);
    assert_eq!(put_bytes(&s, &upload, PNG), 413);
    assert!(dir.entries().is_empty(), "{:?}", dir.entries());

    // A body that declares no length at all, and runs past the limit while it
    // streams: refused mid-body, and the partial write is gone.
    let url = upload["url"].as_str().unwrap();
    let status = put_chunked(&s.base_url(), url, "image/png", &[&[b'x'; 8], &[b'y'; 8]]);
    assert_eq!(status, 413);
    assert!(dir.entries().is_empty(), "{:?}", dir.entries());

    // A refusal consumed nothing: the same URL still takes a body that fits.
    let (status, _) = s.request_url("PUT", url, b"0123456789", &[("Content-Type", "image/png")]);
    assert_eq!(status, 200);
    let id = upload["id"].as_str().unwrap().to_string();
    assert_eq!(dir.entries(), vec![id]);
}

#[test]
fn an_upload_takes_one_body_of_the_declared_type() {
    let dir = Directory::new("one_body");
    let s = suite("one_body", &dir);
    let upload = request_upload(&s, "u-1", PNG.len());
    let url = upload["url"].as_str().unwrap();

    let (status, _) = s.request_url("PUT", url, PNG, &[("Content-Type", "text/html")]);
    assert_eq!(
        status, 415,
        "the body must be the type the URL was asked for"
    );
    assert!(dir.entries().is_empty());

    assert_eq!(put_bytes(&s, &upload, PNG), 200);
    let replaced = put_bytes(&s, &upload, b"\x89PNG replaced");
    assert_eq!(replaced, 409, "stored bytes are not replaced");
    let id = upload["id"].as_str().unwrap();
    assert_eq!(std::fs::read(dir.path().join(id)).unwrap(), PNG);
}

/// A `PUT` with `Transfer-Encoding: chunked`, so the engine learns the size
/// only by counting. Returns the status line's code.
fn put_chunked(base_url: &str, path: &str, media_type: &str, chunks: &[&[u8]]) -> u16 {
    let authority = base_url.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = std::net::TcpStream::connect(authority).expect("connect to the engine");
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let head = format!(
        "PUT {path} HTTP/1.1\r\nHost: {authority}\r\nContent-Type: {media_type}\r\n\
         Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).unwrap();
    for chunk in chunks {
        // The engine may answer and close before the last chunk; a write
        // error after that is the refusal, not a failure of the test.
        if stream
            .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
            .and_then(|_| stream.write_all(chunk))
            .and_then(|_| stream.write_all(b"\r\n"))
            .is_err()
        {
            break;
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n");
    let mut response = Vec::new();
    let _ = stream.read_to_end(&mut response);
    let text = String::from_utf8_lossy(&response);
    text.split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line in {text:?}"))
}

// ---------------------------------------------------------------------------
// The collector
// ---------------------------------------------------------------------------

#[test]
fn the_collector_removes_orphans_and_abandoned_uploads_from_disk() {
    let dir = Directory::new("collect");
    let s = suite("collect", &dir);

    let live = store_file(&s, "u-1", "Kit");
    let orphan = store_file(&s, "u-1", "Gone");
    client(s.db_url())
        .execute("DELETE FROM public.pet WHERE name = 'Gone'", &[])
        .expect("delete the owning row");
    // Bytes that arrived but were never bound to a column.
    let abandoned = request_upload(&s, "u-1", PNG.len());
    assert_eq!(put_bytes(&s, &abandoned, PNG), 200);
    let abandoned = abandoned["id"].as_str().unwrap().to_string();

    let mut all = vec![live.clone(), orphan.clone(), abandoned.clone()];
    all.sort();
    assert_eq!(dir.entries(), all);

    // What a crash between the end of a write and its publish leaves: a
    // staging file no row names, old enough not to be a write still running.
    let leftover = format!("{orphan}.{abandoned}.part");
    std::fs::File::create(dir.path().join(&leftover))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(3 * 86_400))
        .unwrap();

    client(s.db_url())
        .batch_execute(
            "UPDATE donat.file_uploads SET claimed_at = now() - interval '3 days' \
                WHERE state = 'claimed'; \
             UPDATE donat.file_uploads SET expires_at = now() - interval '3 days' \
                WHERE state = 'pending'",
        )
        .expect("backdate uploads");

    wait_until(
        || dir.entries() == vec![live.clone()],
        Duration::from_secs(20),
        "the orphan and the abandoned upload to leave the disk",
    );
    let rows: i64 = client(s.db_url())
        .query_one("SELECT count(*) FROM donat.file_uploads", &[])
        .unwrap()
        .get(0);
    assert_eq!(rows, 1, "only the referenced upload's row survives");
    let (status, body) = s.request_url("GET", &download_url(&s, "u-1"), b"", &[]);
    assert_eq!(status, 200, "the live file is untouched");
    assert_eq!(body, PNG);
}

// ---------------------------------------------------------------------------
// The directory
// ---------------------------------------------------------------------------

fn validate(s: &donat_conformance::Running, metadata_dir: &Path) -> (bool, String) {
    let output = Command::new(engine_binary())
        .args(["validate", "--metadata-dir"])
        .arg(metadata_dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_FILE_SIGNING_SECRET", SIGNING_SECRET)
        .output()
        .expect("run donat validate");
    let mut combined = String::from_utf8_lossy(&output.stdout).into_owned();
    combined.push_str(&String::from_utf8_lossy(&output.stderr));
    (output.status.success(), combined)
}

#[test]
fn validate_leaves_the_directory_to_serve_which_refuses_a_missing_one() {
    let dir = Directory::new("validate");
    let s = suite("validate", &dir);
    let metadata_dir = s.metadata_dir();

    // `validate` runs where the files volume is often not mounted — a Helm
    // pre-upgrade Job, a CI step — so it does not look at the directory.
    std::fs::remove_dir_all(dir.path()).unwrap();
    let (ok, output) = validate(&s, &metadata_dir);
    assert!(ok, "validate does not probe the directory: {output}");

    // `serve` does, and refuses by name.
    let said = refused_boot(&s, &metadata_dir);
    assert!(
        said.contains("storage backend `disk`") && said.contains("does not exist"),
        "serve names the backend and the problem: {said}"
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir.path()).unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o555)).unwrap();
        // A superuser writes through any mode bit; there is nothing to prove.
        if std::fs::write(dir.path().join("probe"), b"").is_err() {
            let said = refused_boot(&s, &metadata_dir);
            assert!(
                said.contains("storage backend `disk`") && said.contains("is not writable"),
                "serve names the backend and the problem: {said}"
            );
        }
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// `serve` against `metadata_dir`: what it said before it exited. Panics if it
/// kept serving.
fn refused_boot(s: &donat_conformance::Running, metadata_dir: &Path) -> String {
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let output = Command::new(engine_binary())
        .args(["--port", &port.to_string(), "--metadata-dir"])
        .arg(metadata_dir)
        .env(VALIDATE_SESSION_ENV.0, VALIDATE_SESSION_ENV.1)
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_FILE_SIGNING_SECRET", SIGNING_SECRET)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("run donat");
    let mut child = output;
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if child.try_wait().expect("poll donat").is_some() {
            break;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("the engine kept serving a directory it cannot use");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = child.wait_with_output().expect("collect donat output");
    assert!(
        !output.status.success(),
        "serve must refuse, not exit cleanly"
    );
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

// ---------------------------------------------------------------------------
// Recovery and the browser
// ---------------------------------------------------------------------------

/// Bytes on disk whose size never reached the row — the PUT stored them and
/// then lost the database — are measured and recorded, by the completion call
/// or by a retried PUT, instead of leaving an upload that can neither be
/// written again nor claimed.
#[test]
fn bytes_stored_without_their_size_are_recovered() {
    let dir = Directory::new("recover");
    let s = suite("recover", &dir);
    let forget = |id: &str| {
        client(s.db_url())
            .execute(
                "UPDATE donat.file_uploads SET byte_size = NULL WHERE id::text = $1",
                &[&id],
            )
            .expect("forget the size");
    };
    let recorded = |id: &str| -> Option<i64> {
        client(s.db_url())
            .query_one(
                "SELECT byte_size FROM donat.file_uploads WHERE id::text = $1",
                &[&id],
            )
            .unwrap()
            .get(0)
    };

    // Through the completion call.
    let upload = request_upload(&s, "u-1", PNG.len());
    let id = upload["id"].as_str().unwrap().to_string();
    assert_eq!(put_bytes(&s, &upload, PNG), 200);
    forget(&id);
    let (status, _) = s.request_url("POST", upload["complete_url"].as_str().unwrap(), b"", &[]);
    assert_eq!(status, 204, "completion measures what is on disk");
    assert_eq!(recorded(&id), Some(PNG.len() as i64));
    let inserted = insert_pet(&s, "u-1", "Kit", &id);
    assert!(
        inserted.get("errors").is_none(),
        "the claim succeeds: {inserted}"
    );

    // Through a retried PUT, which keeps the bytes that are there.
    let upload = request_upload(&s, "u-1", PNG.len());
    let id = upload["id"].as_str().unwrap().to_string();
    assert_eq!(put_bytes(&s, &upload, PNG), 200);
    forget(&id);
    assert_eq!(put_bytes(&s, &upload, PNG), 409);
    assert_eq!(recorded(&id), Some(PNG.len() as i64));
    let inserted = insert_pet(&s, "u-1", "Rex", &id);
    assert!(
        inserted.get("errors").is_none(),
        "the claim succeeds: {inserted}"
    );
}

/// A deployment that declares browser origins expects a front end on another
/// site to show these files, so the download lets it.
#[test]
fn declared_browser_origins_let_another_site_embed_a_download() {
    let dir = Directory::new("cors");
    let s = suite_with(
        "cors",
        &dir,
        json!({ "cors": { "allow_origins": ["http://shop.example.com"] } }),
    );
    store_file(&s, "u-1", "Kit");
    let (status, headers) = s.request_url_with_headers(
        "GET",
        &download_url(&s, "u-1"),
        b"",
        &[("Origin", "http://shop.example.com")],
    );
    assert_eq!(status, 200);
    assert_eq!(
        header(&headers, "cross-origin-resource-policy"),
        Some("cross-origin")
    );
    assert_eq!(
        header(&headers, "access-control-allow-origin"),
        Some("http://shop.example.com")
    );
    assert_eq!(header(&headers, "x-content-type-options"), Some("nosniff"));
}

/// An embedding program serves no `/v1/files` route, so a local backend's URLs
/// would point at nothing: `validate --embedded` refuses it by name.
#[test]
fn validate_for_an_embedding_program_refuses_a_local_backend() {
    let dir = Directory::new("embedded");
    let s = suite("embedded", &dir);
    let metadata_dir = s.metadata_dir();
    let output = Command::new(engine_binary())
        .args(["validate", "--embedded", "--metadata-dir"])
        .arg(&metadata_dir)
        .env("DONAT_DATABASE_URL", s.db_url())
        .env("DONAT_FILE_SIGNING_SECRET", SIGNING_SECRET)
        .output()
        .expect("run donat validate --embedded");
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!output.status.success(), "must refuse: {said}");
    assert!(
        said.contains("storage backend `disk` is local"),
        "names the backend: {said}"
    );
}
