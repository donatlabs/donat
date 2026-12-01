//! `donat.test.yaml` — the application's side of a stand.
//!
//! It sits at the application root beside `metadata/` and `migrations/` and
//! says what is true of the application on every machine: where its metadata
//! and migrations are, and which environment the engine needs, with
//! `${providers}` standing for the runner's provider stub. Where Postgres is
//! and which binary runs are properties of the machine and come from the
//! command line or the environment instead.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

pub const FILE_NAME: &str = "donat.test.yaml";

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppTestConfig {
    /// Metadata directory, relative to the config file.
    #[serde(default = "default_metadata")]
    pub metadata: PathBuf,
    /// Application migrations directory, relative to the config file; absent
    /// means the application has none.
    #[serde(default)]
    pub migrations: Option<PathBuf>,
    /// The source whose Process revisions `migrate` deploys.
    #[serde(default = "default_source")]
    pub source: String,
    /// Environment for `migrate` and `serve`. `${providers}` in a value is
    /// the provider stub's base URL.
    #[serde(default)]
    pub engine_env: BTreeMap<String, String>,
    /// Whether the tests beside the metadata this application extends run
    /// too, against the composition. On unless a base's tests describe it
    /// alone (an overlay that adds tenancy, say) and are run where it lives.
    #[serde(default = "default_base_tests")]
    pub base_tests: bool,
    /// The metadata directories `metadata` extends (`extends.yaml`, followed
    /// through the bases' own), in the order they compose: a base before
    /// whatever extends it. Found, never written.
    #[serde(skip)]
    pub bases: Vec<Base>,
}

/// One directory the application's metadata extends, and the migrations that
/// create its tables: the `migrations` its own `donat.test.yaml` names, or the
/// `migrations/` beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Base {
    pub metadata: PathBuf,
    pub migrations: Option<PathBuf>,
    /// The engine environment the base's own `donat.test.yaml` gives it; the
    /// application's own wins where both name a variable.
    pub engine_env: BTreeMap<String, String>,
    /// The source the base's own `donat.test.yaml` tests, when it has one.
    pub source: Option<String>,
}

fn default_metadata() -> PathBuf {
    PathBuf::from("metadata")
}

fn default_base_tests() -> bool {
    true
}

fn default_source() -> String {
    "default".to_string()
}

impl AppTestConfig {
    /// Read `<app_dir>/donat.test.yaml`, resolving its paths against `app_dir`.
    pub fn load(app_dir: &Path) -> Result<Self> {
        let path = app_dir.join(FILE_NAME);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        let mut cfg: Self =
            serde_yaml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        cfg.metadata = app_dir.join(&cfg.metadata);
        cfg.migrations = cfg.migrations.as_ref().map(|m| app_dir.join(m));
        cfg.bases = bases(&cfg.metadata)?;
        // A composition serves one source: a base whose own tests name
        // another would be tested as something it never declared.
        if cfg.base_tests
            && let Some(base) = cfg.bases.iter().find(|base| {
                base.source
                    .as_ref()
                    .is_some_and(|source| *source != cfg.source)
            })
        {
            anyhow::bail!(
                "{} tests source `{}`, and this application tests `{}`; a composition serves \
                 one source — give both the same, or set base_tests: false",
                base.metadata.display(),
                base.source.as_deref().unwrap_or_default(),
                cfg.source
            );
        }
        Ok(cfg)
    }
}

#[derive(Deserialize)]
struct ExtendsFile {
    #[serde(default)]
    extends: Vec<ExtendsEntry>,
}

#[derive(Deserialize)]
struct ExtendsEntry {
    path: PathBuf,
}

/// Every directory `metadata_dir` extends, depth first, a base before what
/// extends it, each once.
pub fn bases(metadata_dir: &Path) -> Result<Vec<Base>> {
    let mut found = Vec::new();
    let mut seen = Vec::new();
    walk_bases(metadata_dir, &mut found, &mut seen)?;
    Ok(found)
}

fn walk_bases(dir: &Path, found: &mut Vec<Base>, seen: &mut Vec<PathBuf>) -> Result<()> {
    let path = dir.join("extends.yaml");
    if !path.exists() {
        return Ok(());
    }
    let text =
        std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    let file: ExtendsFile =
        serde_yaml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    for entry in file.extends {
        // Resolved, so `..` in a path is the directory it names and the
        // base's application directory is its real parent.
        let base = dir.join(&entry.path);
        let base = base.canonicalize().unwrap_or(base);
        if seen.contains(&base) {
            continue;
        }
        seen.push(base.clone());
        walk_bases(&base, found, seen)?;
        let application = base_application(&base)?;
        found.push(Base {
            migrations: application.migrations,
            engine_env: application.engine_env,
            source: application.source,
            metadata: base,
        });
    }
    Ok(())
}

/// What a base's own application says about testing it.
#[derive(Default)]
struct BaseApplication {
    migrations: Option<PathBuf>,
    engine_env: BTreeMap<String, String>,
    source: Option<String>,
}

/// A base's migrations and engine environment: what its application's
/// `donat.test.yaml` names, or else the `migrations/` beside its metadata
/// directory and no environment.
fn base_application(metadata: &Path) -> Result<BaseApplication> {
    let Some(app_dir) = metadata.parent() else {
        return Ok(BaseApplication::default());
    };
    if app_dir.join(FILE_NAME).exists() {
        let text = std::fs::read_to_string(app_dir.join(FILE_NAME))
            .with_context(|| format!("reading {}", app_dir.join(FILE_NAME).display()))?;
        let cfg: AppTestConfig = serde_yaml::from_str(&text)
            .with_context(|| format!("parsing {}", app_dir.join(FILE_NAME).display()))?;
        if app_dir.join(&cfg.metadata).canonicalize().ok() == metadata.canonicalize().ok() {
            let beside = app_dir.join("migrations");
            let migrations = cfg
                .migrations
                .map(|m| app_dir.join(m))
                .or(beside.is_dir().then_some(beside));
            return Ok(BaseApplication {
                migrations,
                engine_env: cfg.engine_env,
                source: Some(cfg.source),
            });
        }
    }
    let beside = app_dir.join("migrations");
    Ok(BaseApplication {
        migrations: beside.is_dir().then_some(beside),
        ..BaseApplication::default()
    })
}
