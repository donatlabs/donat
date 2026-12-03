//! The bytes of a `local` storage backend (ADR declarative-saas/105).
//!
//! Every byte an attachment on the engine's disk has is read, written, sized
//! and deleted here, and here only through the `object_store` crate's
//! `LocalFileSystem` — not through hand-written path handling. What that buys:
//!
//! - a write lands in a staging file beside its destination and is renamed
//!   into place only when it is complete, so a reader never sees half a file
//!   and an abandoned write leaves no object behind;
//! - publishing an object can be refused when one already exists, which is
//!   what keeps two racing uploads for one id from replacing each other;
//! - a key is a `Path` the crate parses, which refuses `.` and `..` segments,
//!   and every key handed to it here is an upload id (a uuid) besides.
//!
//! The directory is checked when `serve` starts
//! (`donat_storage::StorageRegistry::check_directories`); a store is opened per call, which costs
//! one `canonicalize`, so no handle outlives a change of the directory.

use axum::body::Bytes;
use futures_util::StreamExt;
use object_store::local::LocalFileSystem;
use object_store::path::Path as ObjectPath;
use object_store::{
    GetResult, ObjectStore, ObjectStoreExt, PutMode, PutOptions, PutPayload, WriteMultipart,
};
use uuid::Uuid;

use donat_storage::LocalBackend;

/// Why a disk operation did not happen.
#[derive(Debug)]
pub enum DiskError {
    /// The key is not an upload id. Never produced by the engine's own rows;
    /// refused rather than resolved, so a damaged row cannot address a path.
    Key,
    NotFound,
    /// An object already exists at the destination.
    AlreadyExists,
    /// The body passed the limit; nothing was kept.
    TooLarge,
    /// The body ended in an error before it was complete; nothing was kept.
    Body,
    Store(object_store::Error),
}

impl std::fmt::Display for DiskError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Key => write!(formatter, "the object key is not an upload id"),
            Self::NotFound => write!(formatter, "no such object"),
            Self::AlreadyExists => write!(formatter, "the object already exists"),
            Self::TooLarge => write!(formatter, "the body exceeds the accepted size"),
            Self::Body => write!(formatter, "the body was interrupted"),
            Self::Store(error) => write!(formatter, "{error}"),
        }
    }
}

impl From<object_store::Error> for DiskError {
    fn from(error: object_store::Error) -> Self {
        match error {
            object_store::Error::NotFound { .. } => Self::NotFound,
            object_store::Error::AlreadyExists { .. } => Self::AlreadyExists,
            other => Self::Store(other),
        }
    }
}

/// The store rooted at the backend's directory. Writes are flushed to disk
/// before they are published: a file a claim certified must survive a crash.
fn open(backend: &LocalBackend) -> Result<LocalFileSystem, DiskError> {
    Ok(LocalFileSystem::new_with_prefix(&backend.path)?.with_fsync(true))
}

/// The location of one object. A key that is not a uuid is refused here, so
/// nothing below this function ever sees a string a caller could have shaped.
fn location(key: &str) -> Result<ObjectPath, DiskError> {
    let id = Uuid::parse_str(key).map_err(|_| DiskError::Key)?;
    // `hyphenated` re-renders the id, so the path is the engine's spelling of
    // it even if the row's spelling differed in case.
    ObjectPath::parse(id.hyphenated().to_string()).map_err(|_| DiskError::Key)
}

/// Stream a body to `key`, refusing it the moment it passes `limit`. Returns
/// the number of bytes stored.
///
/// The bytes are written to a staging object of their own and published to
/// `key` only once complete, with create-only semantics: a second upload for
/// the same id fails with [`DiskError::AlreadyExists`] instead of replacing
/// bytes the first one stored. A refused or interrupted body is aborted, and
/// `LocalFileSystem` removes what it had written.
pub async fn write_stream<S, E>(
    backend: &LocalBackend,
    key: &str,
    limit: u64,
    mut body: S,
) -> Result<u64, DiskError>
where
    S: futures_util::Stream<Item = Result<Bytes, E>> + Unpin,
{
    let target = location(key)?;
    let store = open(backend)?;
    // A staging name of its own per request, so two racing uploads never
    // write into one file. It is never a uuid, so no row can name it.
    let staging = ObjectPath::parse(format!("{target}.{}.part", Uuid::new_v4()))
        .map_err(|_| DiskError::Key)?;
    let upload = store.put_multipart(&staging).await?;
    let mut writer = WriteMultipart::new(upload);
    let mut received: u64 = 0;
    while let Some(chunk) = body.next().await {
        let chunk = match chunk {
            Ok(chunk) => chunk,
            Err(_) => {
                let _ = writer.abort().await;
                return Err(DiskError::Body);
            }
        };
        received = received.saturating_add(chunk.len() as u64);
        if received > limit {
            let _ = writer.abort().await;
            return Err(DiskError::TooLarge);
        }
        writer.put(chunk);
    }
    writer.finish().await?;
    if let Err(error) = store.rename_if_not_exists(&staging, &target).await {
        let _ = store.delete(&staging).await;
        return Err(error.into());
    }
    Ok(received)
}

/// Write bytes the engine produced itself to `key`, refusing to replace an
/// object that is already there.
pub async fn write_all(backend: &LocalBackend, key: &str, bytes: Vec<u8>) -> Result<(), DiskError> {
    let target = location(key)?;
    let store = open(backend)?;
    store
        .put_opts(
            &target,
            PutPayload::from(bytes),
            PutOptions::from(PutMode::Create),
        )
        .await?;
    Ok(())
}

/// Open an object for reading. The result carries its size, and streams.
pub async fn read(backend: &LocalBackend, key: &str) -> Result<GetResult, DiskError> {
    let target = location(key)?;
    let store = open(backend)?;
    Ok(store.get(&target).await?)
}

/// Read an object whole, refusing one larger than `limit` before a byte of it
/// is read.
pub async fn read_all(backend: &LocalBackend, key: &str, limit: u64) -> Result<Vec<u8>, DiskError> {
    let result = read(backend, key).await?;
    if result.meta.size > limit {
        return Err(DiskError::TooLarge);
    }
    Ok(result.bytes().await?.to_vec())
}

/// The size of a stored object, or `None` when there is none.
pub async fn size(backend: &LocalBackend, key: &str) -> Result<Option<u64>, DiskError> {
    let target = location(key)?;
    let store = open(backend)?;
    match store.head(&target).await {
        Ok(meta) => Ok(Some(meta.size)),
        Err(object_store::Error::NotFound { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// How long a staging file may sit before the collector treats it as left
/// over from a write that never finished. Far longer than any upload streams.
pub const STAGING_GRACE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Remove staging files older than `older_than`: what a crash between the
/// end of a write and its publish leaves behind. No row names one, so the
/// row-driven collection never would. Returns how many were removed.
///
/// Two kinds, each matched by its exact shape and nothing else: this module's
/// own `<uuid>.<uuid>.part`, listed and deleted through the store, and
/// `LocalFileSystem`'s `<name>#<n>`, which the store hides from listings by
/// design and so is removed directly.
pub async fn sweep_staging(
    backend: &LocalBackend,
    older_than: std::time::Duration,
) -> Result<usize, DiskError> {
    let store = open(backend)?;
    let cutoff = chrono::Utc::now()
        - chrono::Duration::from_std(older_than).unwrap_or(chrono::Duration::days(1));
    let mut removed = 0;
    let mut listing = store.list(None);
    let mut stale = Vec::new();
    while let Some(meta) = listing.next().await {
        let meta = meta?;
        if is_own_staging(meta.location.as_ref()) && meta.last_modified < cutoff {
            stale.push(meta.location);
        }
    }
    for location in stale {
        match store.delete(&location).await {
            Ok(()) | Err(object_store::Error::NotFound { .. }) => removed += 1,
            Err(error) => return Err(error.into()),
        }
    }

    let directory = backend.path.clone();
    let cutoff = std::time::SystemTime::now()
        .checked_sub(older_than)
        .unwrap_or(std::time::UNIX_EPOCH);
    removed += tokio::task::spawn_blocking(move || {
        let mut removed = 0;
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return 0;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !is_library_staging(&name) {
                continue;
            }
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .is_ok_and(|modified| modified < cutoff);
            if old && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        removed
    })
    .await
    .unwrap_or(0);
    Ok(removed)
}

/// `<uuid>.<uuid>.part`, the staging name [`write_stream`] gives a body.
fn is_own_staging(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".part") else {
        return false;
    };
    let Some((target, request)) = stem.split_once('.') else {
        return false;
    };
    Uuid::parse_str(target).is_ok() && Uuid::parse_str(request).is_ok()
}

/// `<uuid>#<n>` or `<uuid>.<uuid>.part#<n>`: `LocalFileSystem`'s own staging
/// file for a write to one of ours.
fn is_library_staging(name: &str) -> bool {
    let Some((base, suffix)) = name.rsplit_once('#') else {
        return false;
    };
    !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && (Uuid::parse_str(base).is_ok() || is_own_staging(base))
}

/// Delete an object. One that is already gone counts as deleted: that is the
/// state the caller wanted.
pub async fn delete(backend: &LocalBackend, key: &str) -> Result<(), DiskError> {
    let target = location(key)?;
    let store = open(backend)?;
    match store.delete(&target).await {
        Ok(()) | Err(object_store::Error::NotFound { .. }) => Ok(()),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn backend(tag: &str) -> LocalBackend {
        let path = std::env::temp_dir().join(format!(
            "donat-file-disk-{tag}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&path).unwrap();
        LocalBackend {
            name: "disk".into(),
            path,
        }
    }

    fn entries(backend: &LocalBackend) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&backend.path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn body(
        chunks: &[&'static [u8]],
    ) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Unpin {
        futures_util::stream::iter(
            chunks
                .iter()
                .map(|chunk| Ok(Bytes::from_static(chunk)))
                .collect::<Vec<_>>(),
        )
    }

    #[tokio::test]
    async fn a_body_is_stored_under_its_id_and_read_back() {
        let backend = backend("round_trip");
        let id = Uuid::new_v4().to_string();
        let stored = write_stream(&backend, &id, 10, body(&[b"hello", b" you"]))
            .await
            .unwrap();
        assert_eq!(stored, 9);
        assert_eq!(
            entries(&backend),
            vec![id.clone()],
            "no staging file remains"
        );
        assert_eq!(read_all(&backend, &id, 9).await.unwrap(), b"hello you");
        assert!(matches!(
            read_all(&backend, &id, 8).await,
            Err(DiskError::TooLarge)
        ));
        delete(&backend, &id).await.unwrap();
        delete(&backend, &id)
            .await
            .expect("a missing object counts as deleted");
        assert!(entries(&backend).is_empty());
        std::fs::remove_dir_all(&backend.path).unwrap();
    }

    #[tokio::test]
    async fn a_body_past_the_limit_leaves_nothing_on_disk() {
        let backend = backend("too_large");
        let id = Uuid::new_v4().to_string();
        let result = write_stream(&backend, &id, 6, body(&[b"hello", b" you"])).await;
        assert!(matches!(result, Err(DiskError::TooLarge)), "{result:?}");
        assert!(entries(&backend).is_empty(), "{:?}", entries(&backend));
        std::fs::remove_dir_all(&backend.path).unwrap();
    }

    #[tokio::test]
    async fn a_second_upload_for_one_id_does_not_replace_the_first() {
        let backend = backend("twice");
        let id = Uuid::new_v4().to_string();
        write_stream(&backend, &id, 10, body(&[b"first"]))
            .await
            .unwrap();
        let second = write_stream(&backend, &id, 10, body(&[b"second"])).await;
        assert!(
            matches!(second, Err(DiskError::AlreadyExists)),
            "{second:?}"
        );
        assert_eq!(read_all(&backend, &id, 10).await.unwrap(), b"first");
        assert_eq!(entries(&backend), vec![id]);
        std::fs::remove_dir_all(&backend.path).unwrap();
    }

    #[tokio::test]
    async fn a_key_that_is_not_an_upload_id_is_refused() {
        let backend = backend("keys");
        for key in ["../escape", "a/b", "", "..", "photo.png"] {
            assert!(
                matches!(read(&backend, key).await, Err(DiskError::Key)),
                "{key} must be refused"
            );
            assert!(matches!(delete(&backend, key).await, Err(DiskError::Key)));
        }
        std::fs::remove_dir_all(&backend.path).unwrap();
    }

    #[tokio::test]
    async fn the_sweep_removes_old_staging_files_and_nothing_else() {
        let backend = backend("sweep");
        let live = Uuid::new_v4().to_string();
        write_stream(&backend, &live, 10, body(&[b"live"]))
            .await
            .unwrap();
        let own = format!("{}.{}.part", Uuid::new_v4(), Uuid::new_v4());
        let library = format!("{}#1", Uuid::new_v4());
        let foreign = "notes.txt".to_string();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3 * 86_400);
        for name in [&own, &library, &foreign] {
            let file = std::fs::File::create(backend.path.join(name)).unwrap();
            file.set_modified(old).unwrap();
        }
        // A staging file of a write that may still be running is spared.
        let young = format!("{}.{}.part", Uuid::new_v4(), Uuid::new_v4());
        std::fs::write(backend.path.join(&young), b"").unwrap();

        let removed = sweep_staging(&backend, STAGING_GRACE).await.unwrap();
        assert_eq!(removed, 2);
        let mut expected = vec![live, foreign, young];
        expected.sort();
        assert_eq!(entries(&backend), expected);
        std::fs::remove_dir_all(&backend.path).unwrap();
    }

    #[tokio::test]
    async fn produced_bytes_are_written_once() {
        let backend = backend("produced");
        let id = Uuid::new_v4().to_string();
        write_all(&backend, &id, b"report".to_vec()).await.unwrap();
        assert!(matches!(
            write_all(&backend, &id, b"other".to_vec()).await,
            Err(DiskError::AlreadyExists)
        ));
        assert_eq!(read_all(&backend, &id, 100).await.unwrap(), b"report");
        std::fs::remove_dir_all(&backend.path).unwrap();
    }
}
