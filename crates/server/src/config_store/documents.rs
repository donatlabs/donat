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

/// Whether `path` is a document path: `/`-separated segments, none of them
/// empty, `.` or `..` — so no leading or trailing `/` and no `//`. One
/// spelling per file: two documents can never land on the same one, and none
/// outside the configuration. The `release_document.path` CHECK refuses the
/// same set.
pub fn is_document_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

/// Where a document lands under `root`, or why it may not.
fn place(root: &Path, path: &str) -> anyhow::Result<PathBuf> {
    let relative = Path::new(path);
    let plain = is_document_path(path)
        && relative
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
    if !plain {
        return Err(anyhow!(
            "`{path}` is not a document path: it would be written outside the configuration, \
             or under a second spelling of another document's"
        ));
    }
    Ok(root.join(relative))
}

/// Write `documents` under `dir`: parents created, each file readable by this
/// user alone. Refuses a document whose path is not a document path, before
/// writing anything.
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

/// Every file under `dir` as a document, by its path inside `dir` (phase 7:
/// a project that has a metadata directory brings it in once). A hidden file
/// or directory is skipped; a symbolic link, a file that is not UTF-8 text or
/// a name that is not a document path is refused, naming it.
pub fn read_dir(dir: &Path) -> anyhow::Result<Vec<Document>> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<Document>) -> anyhow::Result<()> {
        let mut entries = std::fs::read_dir(at)
            .with_context(|| format!("reading {}", at.display()))?
            .collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                anyhow::bail!(
                    "{} is a symbolic link; a configuration is its own files",
                    path.display()
                );
            }
            if kind.is_dir() {
                walk(root, &path, out)?;
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .expect("under the root")
                .components()
                .map(|part| {
                    part.as_os_str()
                        .to_str()
                        .map(str::to_string)
                        .ok_or_else(|| {
                            anyhow::anyhow!("{} has a name that is not UTF-8", path.display())
                        })
                })
                .collect::<anyhow::Result<Vec<_>>>()?
                .join("/");
            if !is_document_path(&relative) {
                anyhow::bail!("`{relative}` is not a document path");
            }
            let content = std::fs::read_to_string(&path)
                .with_context(|| format!("{} is not UTF-8 text", path.display()))?;
            out.push(Document {
                path: relative,
                content,
            });
        }
        Ok(())
    }
    let mut documents = Vec::new();
    walk(dir, dir, &mut documents)?;
    Ok(documents)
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

/// The directories this process holds now: never swept, whatever their pid.
static LIVE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Remove what an earlier run left under `base`: `<prefix>-<pid>-…`
/// directories owned by `uid` whose process is gone, or which carry this
/// process's own pid without being one it holds — a container's pid 1 killed
/// and restarted finds its last run's copy of the configuration there. A
/// directory somebody else owns, or one a live process holds, is left alone.
fn sweep(base: &Path, prefix: &str, uid: u32) {
    use std::os::unix::fs::MetadataExt;
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    let own = std::process::id();
    // Held for the whole sweep, as `new_in` holds it from creating a
    // directory to listing it: a directory this process is creating is never
    // taken for its leftover.
    let Ok(live) = LIVE.lock() else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name
            .to_str()
            .and_then(|name| name.strip_prefix(&format!("{prefix}-")))
        else {
            continue;
        };
        let Some(pid) = rest
            .split('-')
            .next()
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        let path = entry.path();
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_dir() || metadata.uid() != uid || live.contains(&path) {
            continue;
        }
        let gone = pid == own || !Path::new(&format!("/proc/{pid}")).exists();
        if gone {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// A directory only this user can open, removed when dropped: where the
/// current release is written for the loader to read.
#[derive(Debug)]
pub struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    /// A fresh directory under the system's temporary directory. Its name is
    /// random: a process that is pid 1 in every container, restarted after it
    /// was killed, finds its last run's directory still there and must not be
    /// stopped by it.
    pub fn new(prefix: &str) -> anyhow::Result<Self> {
        let base = std::env::temp_dir();
        let dir = Self::new_in(&base, prefix, || {
            format!(
                "{}-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4().simple(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )
        })?;
        {
            use std::os::unix::fs::MetadataExt;
            if let Ok(metadata) = std::fs::metadata(dir.path()) {
                sweep(&base, prefix, metadata.uid());
            }
        }
        Ok(dir)
    }

    /// The same, under `base`, naming candidates with `suffix` until one is
    /// free. A name somebody else holds — a leftover, a planted directory or
    /// link — is skipped, never entered and never removed.
    fn new_in(
        base: &Path,
        prefix: &str,
        mut suffix: impl FnMut() -> String,
    ) -> anyhow::Result<Self> {
        let mut last = None;
        for _ in 0..16 {
            let path = base.join(format!("{prefix}-{}", suffix()));
            let mut live = LIVE
                .lock()
                .map_err(|_| anyhow!("the list of private directories is poisoned"))?;
            match std::fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => {
                    live.push(path.clone());
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    last = Some(path);
                }
                Err(error) => {
                    return Err(error).with_context(|| format!("creating {}", path.display()));
                }
            }
        }
        Err(anyhow!(
            "no free directory name under {} (last tried {})",
            base.display(),
            last.map(|path| path.display().to_string())
                .unwrap_or_default()
        ))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        if let Ok(mut live) = LIVE.lock() {
            live.retain(|path| path != &self.path);
        }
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
    fn a_document_path_has_one_spelling() {
        for path in [
            "version.yaml",
            "databases/default/tables/tables.yaml",
            "a\\b",
            ".hidden",
        ] {
            assert!(is_document_path(path), "{path}");
        }
        for path in [
            "", "/a", "a/", "a//b", "./a", "a/./b", "a/.", "..", "a/../b", "x.yaml/.",
        ] {
            assert!(!is_document_path(path), "{path}");
        }
    }

    #[test]
    fn a_path_that_is_not_a_document_path_is_refused_and_nothing_is_written() {
        for path in [
            "../escape.yaml",
            "/etc/passwd",
            "a/../../b",
            "./x.yaml",
            "",
            "a//b",
            "x.yaml/.",
        ] {
            let dir = PrivateDir::new("donat-test-release").unwrap();
            let error = write_dir(
                dir.path(),
                &[doc("version.yaml", "version: 3\n"), doc(path, "")],
            )
            .expect_err(path);
            assert!(
                error.to_string().contains("not a document path"),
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
    fn a_taken_name_is_skipped_never_entered_or_removed() {
        let base = PrivateDir::new("donat-test-base").unwrap();
        // What a killed run left behind, and what somebody planted.
        std::fs::create_dir(base.path().join("donat-release-taken")).unwrap();
        std::os::unix::fs::symlink("/", base.path().join("donat-release-link")).unwrap();
        let mut names = ["taken", "link", "free"].into_iter().map(String::from);
        let dir =
            PrivateDir::new_in(base.path(), "donat-release", || names.next().unwrap()).unwrap();
        assert_eq!(dir.path(), base.path().join("donat-release-free"));
        drop(dir);
        assert!(base.path().join("donat-release-taken").exists());
        assert!(
            base.path()
                .join("donat-release-link")
                .symlink_metadata()
                .is_ok()
        );
    }

    #[test]
    fn what_an_earlier_run_left_is_swept_and_nothing_else() {
        use std::os::unix::fs::MetadataExt;
        let base = PrivateDir::new("donat-test-sweep-base").unwrap();
        let uid = std::fs::metadata(base.path()).unwrap().uid();
        let own = std::process::id();
        // This process's pid, not held by it: a restarted pid 1's leftover.
        let leftover = base.path().join(format!("donat-release-{own}-old-0"));
        // A pid no process has.
        let orphan = base.path().join("donat-release-4294967294-x-0");
        // Held now by this process.
        let held =
            PrivateDir::new_in(base.path(), "donat-release", || format!("{own}-held-0")).unwrap();
        // A live process's (this one's parent), and somebody else's name.
        let parent = base.path().join(format!(
            "donat-release-{}-y-0",
            std::os::unix::process::parent_id()
        ));
        let unrelated = base.path().join("donat-other-1-z");
        for dir in [&leftover, &orphan, &parent, &unrelated] {
            std::fs::create_dir(dir).unwrap();
        }
        sweep(base.path(), "donat-release", uid);
        assert!(!leftover.exists() && !orphan.exists());
        assert!(held.path().exists() && parent.exists() && unrelated.exists());
    }

    #[test]
    fn a_directory_reads_back_as_the_documents_written_to_it() {
        let dir = PrivateDir::new("donat-test-read").unwrap();
        let documents = vec![
            doc("a/b.yaml", "x: 1\n"),
            doc("version.yaml", "version: 3\n"),
        ];
        write_dir(dir.path(), &documents).unwrap();
        std::fs::write(dir.path().join(".hidden"), "skipped").unwrap();
        assert_eq!(read_dir(dir.path()).unwrap(), documents);
        std::os::unix::fs::symlink("/etc/passwd", dir.path().join("link.yaml")).unwrap();
        assert!(
            read_dir(dir.path())
                .unwrap_err()
                .to_string()
                .contains("symbolic link")
        );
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
