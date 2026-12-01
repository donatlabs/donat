//! A release's documents, their digest, and the directory the loader reads.

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, anyhow};
use sha2::{Digest, Sha256};

/// One file of a release: its path relative to the configuration's root
/// (`databases/default/tables/tables.yaml`) and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub path: String,
    pub content: String,
}

/// Where a document lands under `root`, or why it may not: only plain names,
/// never a leading `/`, `..`, `.` or a prefix — a release cannot place a file
/// outside the configuration.
fn place(root: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let relative = Path::new(path);
    let plain = !path.is_empty()
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if !plain {
        return Err(anyhow!(
            "document `{path}` would be written outside the configuration"
        ));
    }
    Ok(root.join(relative))
}

/// Write `documents` under `dir`: parents created, each file readable by this
/// user alone. Refuses a document whose path leaves `dir`, before writing
/// anything.
pub fn write_dir(dir: &Path, documents: &[Document]) -> anyhow::Result<()> {
    let placed = documents
        .iter()
        .map(|document| place(dir, &document.path).map(|path| (path, document)))
        .collect::<anyhow::Result<Vec<_>>>()?;
    for (path, document) in placed {
        if let Some(parent) = path.parent() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .with_context(|| format!("writing {}", path.display()))?;
        file.write_all(document.content.as_bytes())
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}

/// The name of a set of documents, whatever order it was read in:
/// `sha256:` and the hex of `path \0 content \0` over the set sorted by path.
pub fn digest(documents: &[Document]) -> String {
    let mut sorted: Vec<&Document> = documents.iter().collect();
    sorted.sort_by(|left, right| left.path.cmp(&right.path));
    let mut hasher = Sha256::new();
    for document in sorted {
        hasher.update(document.path.as_bytes());
        hasher.update([0]);
        hasher.update(document.content.as_bytes());
        hasher.update([0]);
    }
    let bytes = hasher.finalize();
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("sha256:{hex}")
}

static NEXT: AtomicU64 = AtomicU64::new(0);

/// A directory only this user can open, removed when dropped: where the
/// current release is written for the loader to read.
#[derive(Debug)]
pub struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    pub fn new(prefix: &str) -> anyhow::Result<Self> {
        let path = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .with_context(|| format!("creating {}", path.display()))?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn doc(path: &str, content: &str) -> Document {
        Document {
            path: path.into(),
            content: content.into(),
        }
    }

    #[test]
    fn documents_become_a_directory_the_loader_reads() {
        let dir = PrivateDir::new("donat-test-release").unwrap();
        write_dir(
            dir.path(),
            &[
                doc("version.yaml", "version: 3\n"),
                doc("databases/databases.yaml", "[]\n"),
            ],
        )
        .unwrap();
        donat_metadata::load_metadata_dir(dir.path()).expect("the written release loads");
        let mode = std::fs::metadata(dir.path().join("version.yaml"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(
            std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    #[test]
    fn a_path_out_of_the_configuration_is_refused_and_nothing_is_written() {
        for path in ["../escape.yaml", "/etc/passwd", "a/../../b", "./x.yaml", ""] {
            let dir = PrivateDir::new("donat-test-release").unwrap();
            let error = write_dir(
                dir.path(),
                &[doc("version.yaml", "version: 3\n"), doc(path, "")],
            )
            .expect_err(path);
            assert!(
                error.to_string().contains("outside the configuration"),
                "{path}: {error}"
            );
            assert!(
                !dir.path().join("version.yaml").exists(),
                "{path}: wrote before refusing"
            );
        }
    }

    #[test]
    fn the_digest_names_the_set_not_the_order_it_was_read_in() {
        let set = vec![doc("a", "1"), doc("b", "2")];
        let mut reversed = set.clone();
        reversed.reverse();
        assert_eq!(digest(&set), digest(&reversed));
        assert!(digest(&set).starts_with("sha256:"));
        assert_ne!(digest(&set), digest(&[doc("a", "2"), doc("b", "2")]));
        // A path and its content are not confused for another split of the same bytes.
        assert_ne!(digest(&[doc("ab", "")]), digest(&[doc("a", "b")]));
    }

    #[test]
    fn a_private_directory_is_gone_when_dropped() {
        let dir = PrivateDir::new("donat-test-release").unwrap();
        let path = dir.path().to_path_buf();
        assert!(path.exists());
        drop(dir);
        assert!(!path.exists());
    }
}
