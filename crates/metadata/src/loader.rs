//! Loader for the Donat v2 metadata *directory* format (version 3):
//!
//! ```text
//! metadata/
//! ├─ version.yaml                  # version: 3
//! └─ databases/
//!    ├─ databases.yaml             # sources; tables via `!include`
//!    └─ <source>/tables/
//!       ├─ tables.yaml             # list of `!include <table>.yaml`
//!       └─ public_author.yaml
//! ```
//!
//! `!include` paths are resolved relative to the directory of the file that
//! contains them, matching donat-cli behaviour.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_yaml::Value;

use crate::types::{CustomTypes, McpMetadata, Metadata, Source, StorageMetadata};

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("failed to parse {path}: {source}")]
    Yaml {
        path: PathBuf,
        source: serde_yaml::Error,
    },
    #[error("invalid !include in {path}: expected a string path")]
    BadInclude { path: PathBuf },
    #[error("!include cycle detected at {path}")]
    IncludeCycle { path: PathBuf },
    #[error(
        "`!include {include}` in {path} resolves outside the metadata directory {root}; a \
         metadata directory includes only its own files"
    )]
    IncludeOutsideDirectory {
        path: PathBuf,
        include: String,
        root: PathBuf,
    },
    #[error(
        "{path} is a symbolic link to {target}, outside the metadata directory {root}; a \
         metadata directory is read from its own files only"
    )]
    LinkOutsideDirectory {
        path: PathBuf,
        target: PathBuf,
        root: PathBuf,
    },
    #[error(
        "{path} is missing: a metadata directory declares its sources there, unless it extends \
         a base that does (extends.yaml)"
    )]
    NoDatabases { path: PathBuf },
    #[error("unsupported metadata version {0} (only version 3 is supported)")]
    UnsupportedVersion(u32),
    #[error("invalid MCP metadata in {path}: {message}")]
    Mcp { path: PathBuf, message: String },
    #[error("invalid storage metadata ({path}): {message}")]
    Storage { path: PathBuf, message: String },
    #[error("invalid cron trigger metadata ({path}): {message}")]
    CronTriggers { path: PathBuf, message: String },
    #[error("invalid event trigger metadata (under {path}): {message}")]
    EventTriggers { path: PathBuf, message: String },
    #[error("invalid document template metadata ({path}): {message}")]
    Templates { path: PathBuf, message: String },
    #[error("invalid media metadata ({path}): {message}")]
    Media { path: PathBuf, message: String },
    #[error("invalid ingest metadata ({path}): {message}")]
    Ingest { path: PathBuf, message: String },
    #[error("invalid recurrence metadata ({path}): {message}")]
    Recurrence { path: PathBuf, message: String },
    #[error("invalid process metadata ({path}): {message}")]
    Processes { path: PathBuf, message: String },
    #[error("invalid tenancy metadata ({path}): {message}")]
    Tenancy { path: PathBuf, message: String },
    #[error("invalid scim metadata ({path}): {message}")]
    Scim { path: PathBuf, message: String },
    #[error("invalid notifications metadata ({path}): {message}")]
    Notifications { path: PathBuf, message: String },
    #[error("invalid extends ({path}): {message}")]
    Extends { path: PathBuf, message: String },
    #[error("invalid iam metadata ({path}): {message}")]
    Iam { path: PathBuf, message: String },
    #[error("invalid quota metadata ({path}): {message}")]
    Quotas { path: PathBuf, message: String },
    #[error("permission bounds ({path}): {message}")]
    PermissionBounds { path: PathBuf, message: String },
    #[error("invalid knowledge file {path}: {message}")]
    Knowledge { path: PathBuf, message: String },
    #[error("invalid column mask ({path}): {message}")]
    Masks { path: PathBuf, message: String },
    #[error("invalid cube metadata ({path}): {message}")]
    Cubes { path: PathBuf, message: String },
}

/// Compose one metadata directory onto another.
///
/// `extends.yaml` names one or more base directories, loaded first, with this
/// directory loaded second and merged on top. It exists so that "the base is
/// unchanged" can be structural rather than aspirational: there is no copy of
/// the base to drift out of sync, and `git diff` against it is the proof.
///
/// `!include` cannot do this. An include resolves to a nested *value*, while
/// the source list, the command index, the rule catalogue and the table index
/// each merge at a different level of the document.
///
/// The merge is deliberately unclever, and refusing to override is the
/// important half of it: an overlay that could quietly replace a base
/// permission would make every audit of the base meaningless, because you
/// would have to read both directories to know what is being served.
#[derive(Debug, Deserialize)]
struct ExtendsFile {
    #[serde(default)]
    extends: Vec<ExtendsEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtendsEntry {
    path: String,
}

/// Load and fully resolve a metadata directory.
pub fn load_metadata_dir(dir: &Path) -> Result<Metadata, LoadError> {
    let metadata = load_metadata_dir_tracked(dir, &mut Vec::new(), &mut Vec::new())?;
    validate_composed(dir, &metadata).map_err(|error| composed_from(dir, error))?;
    Ok(metadata)
}

/// Say where the declaration might actually live.
///
/// Validation runs over the composition, so its errors are reported against the
/// directory that was loaded — and where that directory extends another, the
/// file named may well belong to a base. The path is still the right place to
/// start; the sentence stops it from being read as the only one.
fn composed_from(dir: &Path, error: LoadError) -> LoadError {
    if !dir.join("extends.yaml").exists() {
        return error;
    }
    let note = |message: String| {
        format!("{message} (this directory extends another, so the declaration may be in a base)")
    };
    match error {
        LoadError::Tenancy { path, message } => LoadError::Tenancy {
            path,
            message: note(message),
        },
        LoadError::Iam { path, message } => LoadError::Iam {
            path,
            message: note(message),
        },
        LoadError::Quotas { path, message } => LoadError::Quotas {
            path,
            message: note(message),
        },
        LoadError::PermissionBounds { path, message } => LoadError::PermissionBounds {
            path,
            message: note(message),
        },
        LoadError::Mcp { path, message } => LoadError::Mcp {
            path,
            message: note(message),
        },
        other => other,
    }
}

fn load_metadata_dir_tracked(
    dir: &Path,
    loading: &mut Vec<PathBuf>,
    composed: &mut Vec<PathBuf>,
) -> Result<Metadata, LoadError> {
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    if loading.contains(&canonical) {
        return Err(LoadError::Extends {
            path: dir.join("extends.yaml"),
            message: format!("`{}` extends itself", dir.display()),
        });
    }
    refuse_links_out(dir)?;
    loading.push(canonical);
    let result = load_one_metadata_dir(dir, loading, composed);
    loading.pop();
    result
}

/// Refuse a metadata directory that holds a symbolic link leading out of it.
///
/// Every file the loader reads is reached by joining a name onto the
/// directory — the top-level files, a template's body, a knowledge rule, an
/// upstream's pin — and opening it follows a link wherever it points. A
/// directory somebody else wrote (a hosted organization's bundle) could
/// otherwise ship `templates/receipt/body.txt -> /proc/self/environ` and have
/// the engine's own environment rendered into a document. One walk of the
/// whole tree, before anything is read, is the one place that covers every
/// reader; `!include` keeps its own check for a path spelled with `..`.
/// A link that stays inside the directory is ordinary and left alone.
fn refuse_links_out(dir: &Path) -> Result<(), LoadError> {
    let Ok(root) = dir.canonicalize() else {
        return Ok(());
    };
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                let target = path
                    .canonicalize()
                    .unwrap_or_else(|_| std::fs::read_link(&path).unwrap_or_else(|_| path.clone()));
                if !target.starts_with(&root) {
                    return Err(LoadError::LinkOutsideDirectory {
                        path,
                        target,
                        root: dir.to_path_buf(),
                    });
                }
                // A link inside the directory is walked where it points, as
                // the real directory it names; never followed twice.
                continue;
            }
            if meta.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

/// One base, loaded once however many overlays reach it.
///
/// Only a directory reaching *itself* is a cycle. A base two overlays share is
/// an ordinary diamond, and merging it twice would refuse the second copy for
/// declaring everything the first already had — which reads as a collision and
/// is not one.
fn compose_base(
    metadata: Metadata,
    base_dir: &Path,
    loading: &mut Vec<PathBuf>,
    composed: &mut Vec<PathBuf>,
) -> Result<Metadata, LoadError> {
    let canonical = base_dir
        .canonicalize()
        .unwrap_or_else(|_| base_dir.to_path_buf());
    if composed.contains(&canonical) {
        return Ok(metadata);
    }
    composed.push(canonical);
    let base = load_metadata_dir_tracked(base_dir, loading, composed)?;
    merge_metadata(base, metadata).map_err(|message| LoadError::Extends {
        path: base_dir.join("extends.yaml"),
        message: format!("composing `{}`: {message}", base_dir.display()),
    })
}

fn load_one_metadata_dir(
    dir: &Path,
    loading: &mut Vec<PathBuf>,
    composed: &mut Vec<PathBuf>,
) -> Result<Metadata, LoadError> {
    #[derive(Deserialize)]
    struct VersionFile {
        version: u32,
    }

    let version_path = dir.join("version.yaml");
    let version: VersionFile = parse_file(&version_path)?;
    if version.version != 3 {
        return Err(LoadError::UnsupportedVersion(version.version));
    }

    // An overlay with no tables of its own leaves `databases.yaml` out:
    // every source it serves comes from the base it extends.
    let databases_path = dir.join("databases").join("databases.yaml");
    // An overlay that has table files of its own but no `databases.yaml`
    // forgot it: those tables would be dropped without a word.
    let has_table_files = dir.join("databases").is_dir()
        && std::fs::read_dir(dir.join("databases"))
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false);
    let sources =
        if !databases_path.exists() && dir.join("extends.yaml").exists() && !has_table_files {
            Vec::new()
        } else if !databases_path.exists() {
            return Err(LoadError::NoDatabases {
                path: databases_path,
            });
        } else {
            let sources_value = load_yaml_resolved(dir, &databases_path)?;
            serde_yaml::from_value(sources_value).map_err(|source| LoadError::Yaml {
                path: databases_path,
                source,
            })?
        };

    // Actions and their custom type system live together in `actions.yaml`,
    // which has two top-level keys: `actions:` (a list) and `custom_types:`
    // (a mapping). Both are optional. This mirrors the donat-cli export.
    let (actions, custom_types) = load_actions(dir)?;
    let mcp = load_mcp(dir)?;
    let knowledge = crate::knowledge::load_knowledge(dir)?;

    // Optional top-level sections, in the Donat v3 export layout. Each file
    // is a list (with `!include` allowed); absent files mean "none". This is
    // what lets the whole metadata surface boot from the filesystem with no
    // runtime admin/metadata API.
    let mut metadata = Metadata {
        version: version.version,
        sources,
        inherited_roles: load_section(dir, "inherited_roles.yaml")?,
        query_collections: load_section(dir, "query_collections.yaml")?,
        allowlist: load_section(dir, "allow_list.yaml")?,
        remote_schemas: load_section(dir, "remote_schemas.yaml")?,
        actions,
        custom_types,
        cron_triggers: load_section(dir, "cron_triggers.yaml")?,
        rest_endpoints: load_section(dir, "rest_endpoints.yaml")?,
        commands: load_section(dir, "commands.yaml")?,
        rules: load_section(dir, "rules.yaml")?,
        connectors: load_section(dir, "connectors.yaml")?,
        processes: load_section(dir, "flows.yaml")?,
        mcp,
        storage: load_section(dir, "storage.yaml")?,
        templates: load_templates(dir)?,
        media: load_section(dir, "media.yaml")?,
        ingest_schemas: load_ingest_schemas(dir)?,
        recurrence: load_section(dir, "recurrence.yaml")?,
        limits: load_section(dir, "limits.yaml")?,
        permissions: load_section(dir, "permissions.yaml")?,
        tenancy: load_section(dir, "tenancy.yaml")?,
        iam: load_section(dir, "iam.yaml")?,
        quotas: load_section(dir, "quotas.yaml")?,
        scim: load_section(dir, "scim.yaml")?,
        notifications: load_section(dir, "notifications.yaml")?,
        cubes: load_section(dir, "cubes.yaml")?,
        knowledge,
    };
    // A pin is derived, so a declared one is refused here rather than
    // overwritten by the stamp below — before anything else reads the process.
    if let Some(message) = declared_template_pin(&metadata) {
        return Err(LoadError::Processes {
            path: dir.join("flows.yaml"),
            message,
        });
    }
    // Templates are read before anything validates them, and the pin is
    // stamped before anything hashes a process: after this point the loaded
    // metadata carries the exact material a definition revision is taken over.
    resolve_html_paths(&mut metadata);
    stamp_template_pins(&mut metadata);
    stamp_ingest_pins(&mut metadata);
    // Compose bases underneath this directory before *anything* validates it.
    // Every rule below is a rule about the merged document: a process in the
    // overlay may reference a recurrence policy or a document template the
    // base declared, and tenancy has to see every table the deployment serves.
    // Validating this directory alone first would refuse exactly the
    // cross-directory references composition exists to allow.
    let extends_path = dir.join("extends.yaml");
    if extends_path.exists() {
        let file: ExtendsFile = parse_file(&extends_path)?;
        for entry in &file.extends {
            metadata = compose_base(metadata, &dir.join(&entry.path), loading, composed)?;
        }
    }

    Ok(metadata)
}

/// Every rule that is decided once, over the composition that will be served.
///
/// Deliberately not run on each directory as it is composed. A base that
/// declares tenancy over tables *its own* base tracks is refused when read
/// alone, and whether it is read alone used to depend on the order an
/// overlay happened to list its bases in — `[C, B]` skipping C inside B
/// because C was already merged, while `[B, C]` worked. What a deployment
/// serves is the composition, so the composition is what is checked.
fn validate_composed(dir: &Path, metadata: &Metadata) -> Result<(), LoadError> {
    let template_errors = crate::documents::validate_document_templates(metadata);
    if !template_errors.is_empty() {
        return Err(LoadError::Templates {
            path: dir.join("documents.yaml"),
            message: template_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    let ingest_errors = crate::ingest::validate_ingest_schemas(metadata);
    if !ingest_errors.is_empty() {
        return Err(LoadError::Ingest {
            path: dir.join("ingest.yaml"),
            message: ingest_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    let media_errors = crate::media::validate_media_declarations(metadata);
    if !media_errors.is_empty() {
        return Err(LoadError::Media {
            path: dir.join("media.yaml"),
            message: media_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    let recurrence_errors = crate::recurrence::validate_recurrence_declarations(metadata);
    if !recurrence_errors.is_empty() {
        return Err(LoadError::Recurrence {
            path: dir.join("recurrence.yaml"),
            message: recurrence_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    if let Some(message) = mask_problem(metadata) {
        return Err(LoadError::Masks {
            path: dir.join("databases"),
            message,
        });
    }
    // Named after the directory the analyst has to open: the table is
    // tracked there, whatever `mcp.yaml` says.
    if let Some(message) = crate::knowledge::tracked_store_table(metadata)
        .or_else(|| crate::supervision::tracked_approval_table(metadata))
        .or_else(|| crate::journal::tracked_journal_table(metadata))
        .or_else(|| crate::unanswered::tracked_unanswered_table(metadata))
        .or_else(|| crate::notifications::tracked_notification_table(metadata))
        .or_else(|| tracked_configuration_table(metadata))
    {
        return Err(LoadError::Mcp {
            path: dir.join("databases"),
            message,
        });
    }
    // What each directory's `mcp.yaml` was held to, held again over the
    // composition: a tool name unique in each may collide across them (an
    // upstream's tool and the other's saved query), and a limit that depends
    // on two sections — `context` beside `metrics` — can only be judged with
    // both in hand.
    validate_mcp(&metadata.mcp)
        .and_then(|()| crate::supervision::approvals_used(&metadata.mcp))
        .map_err(|message| LoadError::Mcp {
            path: dir.join("mcp.yaml"),
            message,
        })?;
    validate_mcp_references(metadata).map_err(|message| LoadError::Mcp {
        path: dir.join("mcp.yaml"),
        message,
    })?;
    // A role served through MCP only is one the deployment declares.
    if let Some(role) = metadata
        .mcp
        .mcp_only_roles
        .iter()
        .find(|role| !crate::roles::declared_roles(metadata).contains(*role))
    {
        return Err(LoadError::Mcp {
            path: dir.join("mcp.yaml"),
            message: format!(
                "mcp_only_roles names `{role}`, which holds no permission anywhere in this deployment"
            ),
        });
    }
    // A RESTified endpoint that verifies its own caller runs as the role it
    // names, past the session check `mcp_only_roles` is enforced at; it may
    // not name a role served through MCP only.
    if let Some((endpoint, role)) = metadata.rest_endpoints.iter().find_map(|endpoint| {
        endpoint
            .authenticate
            .as_ref()
            .filter(|auth| metadata.is_mcp_only_role(&auth.run_as))
            .map(|auth| (endpoint.name.clone(), auth.run_as.clone()))
    }) {
        return Err(LoadError::Mcp {
            path: dir.join("mcp.yaml"),
            message: format!(
                "mcp_only_roles names `{role}`, which rest endpoint `{endpoint}` runs as (authenticate.run_as); a role served through MCP only has no REST endpoint"
            ),
        });
    }
    // Knowledge is served by `mcp.yaml`'s `context:` and either may come from
    // a base, so the pair is judged here and not while a directory is read.
    crate::knowledge::validate_knowledge(metadata)?;
    crate::knowledge::validate_knowledge_references(metadata)?;
    // Cubes are served by `mcp.yaml`'s `metrics:`, name tables, relationships
    // and roles other sections declared, and either file may come from a base.
    crate::cubes::validate_cubes(metadata).map_err(|refusal| LoadError::Cubes {
        path: dir.join(if refusal.in_mcp {
            "mcp.yaml"
        } else {
            "cubes.yaml"
        }),
        message: refusal.message,
    })?;
    validate_storage(metadata).map_err(|message| LoadError::Storage {
        path: dir.join("storage.yaml"),
        message,
    })?;
    validate_cron_triggers(metadata).map_err(|message| LoadError::CronTriggers {
        path: dir.join("cron_triggers.yaml"),
        message,
    })?;
    // An `invoke` names things other sections declared — an action, a
    // command, a role on them — so it is checked once they are all loaded.
    let invoke_errors = crate::invoke::validate_invoke_targets(metadata);
    if !invoke_errors.is_empty() {
        // Named after the file the analyst has to open: a cron trigger's
        // problem is in cron_triggers.yaml, an event trigger's is beside
        // its table.
        let (cron, event): (Vec<_>, Vec<_>) = invoke_errors
            .into_iter()
            .partition(|e| e.starts_with("cron trigger"));
        if !cron.is_empty() {
            return Err(LoadError::CronTriggers {
                path: dir.join("cron_triggers.yaml"),
                message: cron.join("; "),
            });
        }
        return Err(LoadError::EventTriggers {
            path: dir.join("tables"),
            message: event.join("; "),
        });
    }
    // Tenancy is checked last because every rule it applies is a rule about
    // something another section declared: a source, a tracked table, a
    // relationship, a permission.
    let mut tenancy_errors = crate::tenancy::validate_tenancy_declaration(metadata);
    tenancy_errors.extend(crate::tenancy::validate_untenanted_commands(metadata));
    if !tenancy_errors.is_empty() {
        return Err(LoadError::Tenancy {
            path: dir.join("tenancy.yaml"),
            message: tenancy_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    // What SCIM reads and writes is a role's permissions on the users
    // table, so it is checked once the tables are (ADR api-surfaces/032).
    let scim_errors = crate::scim::problems(metadata);
    if !scim_errors.is_empty() {
        return Err(LoadError::Scim {
            path: dir.join("scim.yaml"),
            message: scim_errors.join("; "),
        });
    }
    // Which event tells whom names roles, processes, connectors, supervised
    // tools and `context.unanswered`, any of which may come from a base.
    let notification_errors = crate::notifications::problems(metadata);
    if !notification_errors.is_empty() {
        return Err(LoadError::Notifications {
            path: dir.join("notifications.yaml"),
            message: notification_errors.join("; "),
        });
    }
    let iam_errors = crate::iam::validate_iam_declaration(metadata);
    if !iam_errors.is_empty() {
        return Err(LoadError::Iam {
            path: dir.join("iam.yaml"),
            message: iam_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    let quota_errors = crate::quotas::validate_quota_declaration(metadata);
    if !quota_errors.is_empty() {
        return Err(LoadError::Quotas {
            path: dir.join("quotas.yaml"),
            message: quota_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    // Last, because it reads the tenancy declaration to know which variable is
    // the tenant's — and a tenant bound is deliberately not a caller bound.
    let bounds_errors = crate::bounds::validate_permission_bounds(metadata);
    if !bounds_errors.is_empty() {
        return Err(LoadError::PermissionBounds {
            path: dir.join("permissions.yaml"),
            message: bounds_errors
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        });
    }
    Ok(())
}

/// Check the timezone half of a cron declaration. A schedule that names a zone
/// the engine cannot resolve, or names one without saying what it does at a
/// DST transition, would otherwise boot and then fire at a time nobody chose —
/// so it stops the boot instead (ADR-034: a declaration the runtime ignores is
/// a defect).
///
/// The cron expression itself is not parsed here: `croner` lives in the
/// serving binary, and this crate stays free of it.
/// A select permission's `masks` name columns the permission grants, on a
/// Postgres source: a mask is computed in the database, by its SQL.
fn mask_problem(metadata: &Metadata) -> Option<String> {
    for source in &metadata.sources {
        for entry in &source.tables {
            for permission in &entry.select_permissions {
                let masks = &permission.permission.masks;
                if masks.is_empty() {
                    continue;
                }
                let at = format!(
                    "{}.{} select permission for role `{}`",
                    entry.table.schema(),
                    entry.table.name(),
                    permission.role
                );
                if source.kind != crate::types::SourceKind::Postgres {
                    return Some(format!(
                        "{at}: masks are computed by Postgres, and source `{}` is not a Postgres source",
                        source.name
                    ));
                }
                for column in masks.keys() {
                    let granted = match &permission.permission.columns {
                        crate::types::Columns::Star => true,
                        crate::types::Columns::List(columns) => columns.iter().any(|c| c == column),
                    };
                    if !granted {
                        return Some(format!(
                            "{at}: masks `{column}`, which the permission's columns do not grant"
                        ));
                    }
                }
            }
        }
    }
    None
}

fn validate_cron_triggers(metadata: &Metadata) -> Result<(), String> {
    for trigger in &metadata.cron_triggers {
        match (&trigger.timezone, &trigger.dst) {
            (Some(zone), Some(_)) => {
                if zone.parse::<chrono_tz::Tz>().is_err() {
                    return Err(format!(
                        "cron trigger '{}': '{zone}' is not an IANA timezone name \
                         (for example Europe/Berlin, UTC)",
                        trigger.name
                    ));
                }
            }
            (Some(zone), None) => {
                return Err(format!(
                    "cron trigger '{}' is declared in timezone '{zone}' but has no `dst` \
                     policies; a wall-clock schedule must say what it does at the local \
                     time a DST transition skips and at the one it repeats",
                    trigger.name
                ));
            }
            (None, Some(_)) => {
                return Err(format!(
                    "cron trigger '{}' declares `dst` policies but no `timezone`; a UTC \
                     schedule has no DST transitions, so the policies would never be read",
                    trigger.name
                ));
            }
            (None, None) => {}
        }
    }
    Ok(())
}

/// Cross-check the table-local attachment declarations against the
/// deployment-wide `storage.yaml`. Everything here is refused at load time: a
/// declaration the engine cannot honour must stop the boot rather than
/// silently drop a file column.
fn validate_storage(metadata: &Metadata) -> Result<(), String> {
    use std::collections::HashMap;

    let storage = &metadata.storage;
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut needs_signing_secret = false;

    // Checked before the per-attachment loop so that a deployment that forgot
    // storage.yaml entirely is told exactly that, instead of being sent after
    // a backend name that could not have resolved either way.
    if storage.backends.is_empty() && metadata.attachments().next().is_some() {
        return Err("attachments are declared but storage.yaml has no backends".to_string());
    }

    // `donat.file_uploads` lives in the source's own database, and the file
    // routes and the collector each hold one connection to it. Attachments
    // spread across two sources would have their rows written to one database
    // and looked up in another, so the binding is refused while it is still
    // readable — the same answer the connector registry gives an ambiguous
    // source binding.
    let mut sources = metadata
        .attachments()
        .map(|a| a.source.to_string())
        .collect::<Vec<_>>();
    sources.sort();
    sources.dedup();
    if sources.len() > 1 {
        return Err(format!(
            "attachments are declared on more than one source ({}), but the upload catalog \
             belongs to a single database",
            sources.join(", ")
        ));
    }

    for a in metadata.attachments() {
        let key = a.key();
        if seen.insert(key.clone(), ()).is_some() {
            return Err(format!("column {key} is declared as an attachment twice"));
        }

        let Some(source) = metadata.sources.iter().find(|s| s.name == a.source) else {
            return Err(format!("attachment {key}: unknown source '{}'", a.source));
        };
        // Signing, presigning, and the claim gate are all compiled as Postgres
        // SQL in this milestone. Refusing here is the honest answer; the other
        // backends would otherwise accept the declaration and never serve it.
        if !matches!(source.kind, crate::types::SourceKind::Postgres) {
            return Err(format!(
                "attachment {key}: file columns require a postgres source, but '{}' is {:?}",
                a.source, source.kind
            ));
        }

        // The store presigns the upload and the download, but the call the
        // client makes to report an upload finished is the engine's own and
        // carries no other proof.
        needs_signing_secret = true;
        match storage.backend(&a.attachment.backend) {
            // A public attachment is served from a stable URL that carries no
            // signature, so the deployment has to say where that URL is rooted.
            // On S3 there is no safe guess at all: the engine cannot know the
            // bucket is world-readable, and inventing an origin would publish
            // links that 403.
            Some(crate::types::StorageBackend::S3(s3))
                if a.attachment.public && s3.public_base_url.is_none() =>
            {
                return Err(format!(
                    "attachment {key} is public, but storage backend '{}' declares no \
                     public_base_url (the bucket's public origin or its CDN)",
                    a.attachment.backend
                ));
            }
            Some(crate::types::StorageBackend::S3(_)) => {}
            // A local backend serves every byte through the engine's own
            // signed route. An unsigned, immutable address on the API's own
            // origin would be a file server open to anyone holding a link, so
            // publishing is left to a store that a CDN can front.
            Some(crate::types::StorageBackend::Local(_)) if a.attachment.public => {
                return Err(format!(
                    "attachment {key} is public, but storage backend '{}' is local: a local \
                     backend serves only signed URLs; publish through an s3 backend with a \
                     public_base_url",
                    a.attachment.backend
                ));
            }
            Some(crate::types::StorageBackend::Local(_)) => {}
            None => {
                return Err(format!(
                    "attachment {key}: unknown storage backend '{}'",
                    a.attachment.backend
                ));
            }
        }

        if a.attachment.max_bytes == 0 {
            return Err(format!(
                "attachment {key}: max_bytes must be greater than 0"
            ));
        }
        if let Some(bad) = a
            .attachment
            .media_types
            .iter()
            .find(|m| m.contains('*') || !m.contains('/'))
        {
            return Err(format!(
                "attachment {key}: '{bad}' is not an exact media type (wildcards are not accepted)"
            ));
        }
    }

    let mut names = HashSet::new();
    for backend in &storage.backends {
        if !names.insert(backend.name().to_string()) {
            return Err(format!(
                "storage backend '{}' is declared twice",
                backend.name()
            ));
        }
        // Relative to what? The working directory of whichever process reads
        // the metadata — `validate` in CI and `serve` in a container need not
        // agree, and the bytes would land somewhere nobody looked. Whether the
        // directory exists and is writable is a property of the machine, not
        // of the metadata, so it is checked where the backend is resolved.
        if let crate::types::StorageBackend::Local(local) = backend
            && !std::path::Path::new(&local.path).is_absolute()
        {
            return Err(format!(
                "storage backend '{}': path '{}' must be an absolute directory",
                local.name, local.path
            ));
        }
    }

    if needs_signing_secret && storage.signing.is_none() {
        return Err(
            "signing.secret is required whenever a table declares an attachment".to_string(),
        );
    }
    if let Some(signing) = &storage.signing {
        // A signature is verified against the day it was issued, and the
        // verifier recovers that day from the expiry. That only works while a
        // URL cannot outlive the day it was minted by more than a day.
        for (field, seconds) in [
            ("upload_ttl_seconds", signing.upload_ttl_seconds),
            ("download_ttl_seconds", signing.download_ttl_seconds),
        ] {
            if seconds == 0 || seconds > 86_400 {
                return Err(format!(
                    "signing.{field} must be between 1 and 86400 seconds, got {seconds}"
                ));
            }
        }
    }
    // A command writes tables directly, and its steps never pass the claim gate
    // that ordinary writes carry — so a command could point a file column at an
    // upload nobody verified. Until command steps can carry the gate, saying so
    // at deploy time is the only honest answer; the ordinary insert/update path
    // is where a file column is filled.
    for command in &metadata.commands {
        for step in &command.steps {
            for (table, column) in written_columns(step) {
                let key = format!("{}.{}.{column}", table.schema(), table.name());
                if seen.contains_key(&key) {
                    return Err(format!(
                        "command '{}' writes {key}, which is a declared file column. A file \
                         column is filled by an ordinary insert or update, whose claim gate \
                         proves the upload was verified and belongs to the caller",
                        command.name
                    ));
                }
            }
        }
    }

    let identity = &storage.identity.session_variable;
    if !identity.starts_with("x-donat-") && !identity.starts_with("x-hasura-") {
        return Err(format!(
            "identity.session_variable '{identity}' is not a session variable name"
        ));
    }
    if storage.gc.every_days == 0 {
        return Err("gc.every_days must be greater than 0".to_string());
    }
    Ok(())
}

/// Load the optional MCP presentation layer. Unlike the other top-level
/// sections this file is a mapping, not a list, so it gets a dedicated loader.
fn load_mcp(dir: &Path) -> Result<crate::types::McpMetadata, LoadError> {
    let path = dir.join("mcp.yaml");
    if !path.exists() {
        return Ok(Default::default());
    }
    let value = load_yaml_resolved(dir, &path)?;
    let mut mcp: crate::types::McpMetadata = if value.is_null() {
        Default::default()
    } else {
        serde_yaml::from_value(value).map_err(|source| LoadError::Yaml {
            path: path.clone(),
            source,
        })?
    };
    // Presence switches MCP into the explicit publication mode even when the
    // mapping is empty. An operator may deliberately use an empty mapping to
    // publish no tools.
    mcp.mark_configured();
    crate::upstreams::load_pins(dir, &mut mcp.upstreams)?;
    validate_mcp(&mcp).map_err(|message| LoadError::Mcp { path, message })?;
    Ok(mcp)
}

/// `<dir>/tenancy.yaml` as declared, when there is one: what `donat mcp pin`
/// reads beside the upstreams, to spell a holder's tenant and find the source
/// an upstream's credential is kept in before the pinned catalogs exist.
pub fn load_tenancy(dir: &Path) -> Result<Option<crate::TenancyMetadata>, LoadError> {
    load_section(dir, "tenancy.yaml")
}

/// The `upstreams:` of `<dir>/mcp.yaml` as declared, without asking for
/// their pinned catalogs: what `donat mcp pin` reads to write them.
pub fn load_upstreams(dir: &Path) -> Result<Vec<crate::upstreams::McpUpstream>, LoadError> {
    let path = dir.join("mcp.yaml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let value = load_yaml_resolved(dir, &path)?;
    if value.is_null() {
        return Ok(Vec::new());
    }
    let mcp: crate::types::McpMetadata =
        serde_yaml::from_value(value).map_err(|source| LoadError::Yaml { path, source })?;
    Ok(mcp.upstreams)
}

fn validate_mcp(mcp: &crate::types::McpMetadata) -> Result<(), String> {
    if mcp.resources.schema.enabled {
        return Err("MCP schema resources are not supported".to_string());
    }
    if let Some(context) = &mcp.context {
        crate::knowledge::validate_context(context, mcp.metrics.is_some())?;
        crate::unanswered::validate_unanswered(context)?;
    }
    if let Some(metrics) = &mcp.metrics {
        crate::cubes::validate_metrics(metrics)?;
    }
    crate::journal::validate_journal(mcp)?;
    let mut names = HashSet::new();
    for tool in &mcp.tools {
        if tool.name.is_empty() {
            return Err("tool name must not be empty".to_string());
        }
        reserved_tool_name(&tool.name)?;
        if !names.insert(tool.name.as_str()) {
            return Err(format!("duplicate tool name '{}'", tool.name));
        }
        let source_count = usize::from(tool.source.saved_query.is_some())
            + usize::from(tool.source.action.is_some());
        if source_count != 1 {
            return Err(format!(
                "tool '{}' must declare exactly one of source.saved_query or source.action",
                tool.name
            ));
        }
        if tool.permissions.is_empty() {
            return Err(format!(
                "tool '{}' must declare at least one role",
                tool.name
            ));
        }
    }
    for table_tool in &mcp.table_tools {
        for operation in &table_tool.operations {
            if operation.name.is_empty() {
                return Err("table tool name must not be empty".to_string());
            }
            reserved_tool_name(&operation.name)?;
            if !names.insert(operation.name.as_str()) {
                return Err(format!("duplicate tool name '{}'", operation.name));
            }
            if operation.permissions.is_empty() {
                return Err(format!(
                    "table tool '{}' must declare at least one role",
                    operation.name
                ));
            }
        }
    }
    let mut taken: HashSet<String> = names.iter().map(|name| name.to_string()).collect();
    crate::upstreams::validate_upstreams(&mcp.upstreams, &mut taken)?;
    crate::supervision::validate_supervision(mcp)
}

/// The engine serves its context, metric and supervision tools under fixed
/// names, in the same list as the tools a deployment publishes. A published
/// tool with one of those names would be two tools an agent cannot tell apart
/// — and the names are the engine's whether or not this deployment has a
/// `context:`, `metrics:` or `preview:` section, or an `approval:`, yet.
pub(crate) fn reserved_tool_name(name: &str) -> Result<(), String> {
    if crate::knowledge::is_context_tool_name(name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's context tools"
        ));
    }
    if crate::CONFIGURATION_TOOL_NAMES.contains(&name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's configuration tools"
        ));
    }
    if crate::cubes::METRIC_TOOL_NAMES.contains(&name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's metric tools"
        ));
    }
    if crate::supervision::is_supervision_tool_name(name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's supervision tools"
        ));
    }
    if name == crate::upstreams::DESCRIBE_UPSTREAMS
        || name == crate::upstreams::DESCRIBE_MY_CONNECTIONS
    {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's gateway tools"
        ));
    }
    if crate::journal::is_journal_tool_name(name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's journal tools"
        ));
    }
    if crate::unanswered::is_unanswered_tool_name(name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's unanswered-question tools"
        ));
    }
    if crate::notifications::is_notification_tool_name(name) {
        return Err(format!(
            "tool name `{name}` is reserved for the engine's notification tools"
        ));
    }
    Ok(())
}

/// Verify that the publication layer names real GraphQL entrypoints before
/// booting the server. Publishing a broken tool is worse than rejecting the
/// deployment because MCP clients discover it before they can learn it fails.
fn validate_mcp_references(metadata: &Metadata) -> Result<(), String> {
    for tool in &metadata.mcp.tools {
        if let Some(source) = &tool.source.saved_query {
            let found = metadata
                .query_collections
                .iter()
                .find(|collection| collection.name == source.collection)
                .is_some_and(|collection| {
                    collection
                        .definition
                        .queries
                        .iter()
                        .any(|query| query.name == source.query)
                });
            if !found {
                return Err(format!(
                    "tool '{}' references unknown saved query '{}.{}'",
                    tool.name, source.collection, source.query
                ));
            }
        }
        if let Some(action_name) = &tool.source.action {
            let Some(action) = metadata
                .actions
                .iter()
                .find(|action| action.name == *action_name)
            else {
                return Err(format!(
                    "tool '{}' references unknown action '{}'",
                    tool.name, action_name
                ));
            };
            if action_output_has_relationships(
                &metadata.custom_types,
                &action.definition.output_type,
                &mut HashSet::new(),
            ) {
                return Err(format!(
                    "tool '{}' references action '{}' with unsupported output relationships",
                    tool.name, action_name
                ));
            }
        }
    }
    for table_tool in &metadata.mcp.table_tools {
        let tracked = metadata
            .sources
            .iter()
            .flat_map(|source| &source.tables)
            .any(|entry| {
                entry.table.schema() == table_tool.table.schema()
                    && entry.table.name() == table_tool.table.name()
            });
        if !tracked {
            return Err(format!(
                "MCP table tool references untracked table '{}.{}'",
                table_tool.table.schema(),
                table_tool.table.name()
            ));
        }
    }
    // A role nothing grants anything to is, most often, a misspelling, and a
    // context published to it is published to nobody.
    if let Some(context) = &metadata.mcp.context {
        let declared = crate::roles::declared_roles(metadata);
        if let Some(role) = context
            .permissions
            .iter()
            .find(|role| !declared.contains(*role))
        {
            return Err(format!(
                "context role `{role}` holds no permission anywhere in this deployment"
            ));
        }
    }
    crate::knowledge::validate_store_query_references(metadata)?;
    crate::upstreams::validate_upstream_references(metadata)?;
    crate::upstreams::validate_connector_credentials(metadata)?;
    crate::journal::validate_journal_references(metadata)?;
    crate::unanswered::validate_unanswered_references(metadata)?;
    crate::supervision::validate_supervision_references(metadata)
}

fn action_output_has_relationships(
    custom_types: &crate::types::CustomTypes,
    type_: &str,
    ancestors: &mut HashSet<String>,
) -> bool {
    let name = type_.trim_matches(|ch| matches!(ch, '[' | ']' | '!'));
    let Some(object) = custom_types
        .objects
        .iter()
        .find(|object| object.name == name)
    else {
        return false;
    };
    if !ancestors.insert(object.name.clone()) {
        return false;
    }
    let has_relationship = !object.relationships.is_empty()
        || object
            .fields
            .iter()
            .any(|field| action_output_has_relationships(custom_types, &field.type_, ancestors));
    ancestors.remove(&object.name);
    has_relationship
}

/// Load `actions.yaml`, which carries both the action list and the custom
/// type system. Returns empties when the file is absent or blank.
fn load_actions(
    dir: &Path,
) -> Result<(Vec<crate::types::ActionEntry>, crate::types::CustomTypes), LoadError> {
    #[derive(Deserialize, Default)]
    struct ActionsFile {
        #[serde(default)]
        actions: Vec<crate::types::ActionEntry>,
        #[serde(default)]
        custom_types: crate::types::CustomTypes,
    }

    let path = dir.join("actions.yaml");
    if !path.exists() {
        return Ok(Default::default());
    }
    let value = load_yaml_resolved(dir, &path)?;
    if value.is_null() {
        return Ok(Default::default());
    }
    let parsed: ActionsFile =
        serde_yaml::from_value(value).map_err(|source| LoadError::Yaml { path, source })?;
    Ok((parsed.actions, parsed.custom_types))
}

/// Load `documents.yaml` and freeze every template it declares.
///
/// "Freeze" is the whole of spec 019 §3's file-resolution rule: the source and
/// every declared include are read here, keyed by a virtual path rooted at the
/// source's own directory, and nothing reads the filesystem again. A renderer
/// therefore cannot be made to open a file, because by the time it runs there
/// is no path left to open — only a map.
fn load_templates(dir: &Path) -> Result<Vec<crate::documents::DocumentTemplate>, LoadError> {
    #[derive(Deserialize, Default)]
    struct DocumentsFile {
        #[serde(default)]
        templates: Vec<crate::documents::DocumentTemplate>,
    }

    let path = dir.join("documents.yaml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let value = load_yaml_resolved(dir, &path)?;
    if value.is_null() {
        return Ok(Vec::new());
    }
    let parsed: DocumentsFile =
        serde_yaml::from_value(value).map_err(|source| LoadError::Yaml {
            path: path.clone(),
            source,
        })?;

    let mut templates = parsed.templates;
    for template in &mut templates {
        freeze(dir, template).map_err(|message| LoadError::Templates {
            path: path.clone(),
            message,
        })?;
    }
    Ok(templates)
}

/// Read one template's file set and record its hash.
fn freeze(dir: &Path, template: &mut crate::documents::DocumentTemplate) -> Result<(), String> {
    let source = safe_relative(dir, &template.source).ok_or_else(|| {
        format!(
            "template `{}`: `{}` escapes the metadata directory",
            template.name, template.source
        )
    })?;
    let root = source
        .parent()
        .ok_or_else(|| {
            format!(
                "template `{}`: `{}` has no directory",
                template.name, template.source
            )
        })?
        .to_path_buf();

    let mut files = std::collections::BTreeMap::new();
    let entry = virtual_path(&root, &source).ok_or_else(|| {
        format!(
            "template `{}`: `{}` is not inside its own directory",
            template.name, template.source
        )
    })?;
    files.insert(entry.clone(), read_template_file(&source, &template.name)?);

    for include in &template.includes {
        let included = safe_relative(dir, include).ok_or_else(|| {
            format!(
                "template `{}`: include `{include}` escapes the metadata directory",
                template.name
            )
        })?;
        // The template's own directory is the whole of its world. An include
        // that reaches outside it is refused here, while the declaration is
        // still readable, rather than becoming a render-time file error.
        let key = virtual_path(&root, &included).ok_or_else(|| {
            format!(
                "template `{}`: include `{include}` is outside the template's directory",
                template.name
            )
        })?;
        if files
            .insert(key.clone(), read_template_file(&included, &template.name)?)
            .is_some()
        {
            return Err(format!(
                "template `{}`: `{key}` is included twice",
                template.name
            ));
        }
    }

    // A spreadsheet or calendar layout is YAML in the metadata directory and
    // JSON by the time the renderer sees it: the renderer parses its own
    // layout, and this workspace keeps exactly one YAML reader.
    if template.kind.is_layout() {
        for text in files.values_mut() {
            let value: serde_yaml::Value = serde_yaml::from_str(text)
                .map_err(|error| format!("template `{}`: {error}", template.name))?;
            let json = serde_json::to_value(&value)
                .map_err(|error| format!("template `{}`: {error}", template.name))?;
            *text = serde_json::to_string(&json)
                .map_err(|error| format!("template `{}`: {error}", template.name))?;
        }
    }

    template.entry = entry;
    template.files = files;
    // Last, and over the whole template: the hash pins the declaration that
    // says how the file set is executed as well as the set itself.
    template.content_hash = crate::documents::content_hash(template);
    Ok(())
}

/// Resolve each template's HTML input paths against the deployment's type
/// system, once the whole of it is loaded.
///
/// This is spec 019 §4's "a field carrying HTML must be declared as such",
/// answered here rather than in the renderer: what comes out is a set of dotted
/// paths, and the renderer escapes everything that is not in it.
fn resolve_html_paths(metadata: &mut Metadata) {
    let types = metadata.custom_types.clone();
    for template in &mut metadata.templates {
        template.html_paths = template
            .inputs
            .iter()
            .flat_map(|(name, declared)| crate::documents::html_paths(&types, name, declared))
            .collect();
    }
}

fn read_template_file(path: &Path, template: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|error| {
        format!(
            "template `{template}`: cannot read {}: {error}",
            path.display()
        )
    })
}

/// Join a declared, metadata-relative path without letting it leave the
/// directory it is relative to.
fn safe_relative(base: &Path, declared: &str) -> Option<PathBuf> {
    let candidate = Path::new(declared);
    if candidate.is_absolute() {
        return None;
    }
    let mut resolved = base.to_path_buf();
    for component in candidate.components() {
        match component {
            std::path::Component::Normal(part) => resolved.push(part),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(resolved)
}

/// The path a file is known by inside the template's frozen set: `/` plus its
/// path relative to the template's own directory.
fn virtual_path(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let mut out = String::new();
    for component in relative.components() {
        let std::path::Component::Normal(part) = component else {
            return None;
        };
        out.push('/');
        out.push_str(part.to_str()?);
    }
    (!out.is_empty()).then_some(out)
}

/// The first process state that declares a `template_pin`, described.
///
/// A pin is derived from the template the activity selects, so a written one is
/// a defect: it claims a revision the deployment did not earn. The field
/// deserializes — it has to, because the engine reads its own persisted
/// definitions back through these very types — so this walk, not
/// `deny_unknown_fields`, is what keeps a pin out of a deployment's hands.
fn declared_template_pin(metadata: &Metadata) -> Option<String> {
    use crate::types::{ProcessForEachState, ProcessStateOperation};

    for process in &metadata.processes {
        for state in &process.states {
            let declared = match &state.operation {
                ProcessStateOperation::Request { request } => request.template_pin.is_some(),
                ProcessStateOperation::ForEach { for_each } => {
                    matches!(
                        for_each.as_ref(),
                        ProcessForEachState::Request { request, .. } if request.template_pin.is_some()
                    )
                }
                _ => false,
            };
            if declared {
                return Some(format!(
                    "process `{}.{}` state `{}` declares `template_pin`, which is derived from the template it selects and cannot be written",
                    process.source, process.name, state.id
                ));
            }
        }
    }
    None
}

/// Stamp `<template>@<hash>` onto every `local.document` activity.
///
/// The stamp is derived from the declaration the activity already made, so it
/// adds no configuration; what it adds is that the process's serialized
/// definition — and therefore its revision — changes when the template's bytes
/// change.
fn stamp_template_pins(metadata: &mut Metadata) {
    use crate::documents::{DOCUMENT_CAPABILITY, template_pin};
    use crate::types::{ProcessForEachState, ProcessStateOperation, ProcessValue};

    let pins: std::collections::BTreeMap<String, String> = metadata
        .templates
        .iter()
        .map(|template| (template.name.clone(), template_pin(template)))
        .collect();
    fn pin_for(
        pins: &std::collections::BTreeMap<String, String>,
        connector: &str,
        input: &std::collections::BTreeMap<String, ProcessValue>,
    ) -> Option<String> {
        if connector != DOCUMENT_CAPABILITY {
            return None;
        }
        let ProcessValue::Literal {
            literal: serde_json::Value::String(name),
        } = input.get("template")?
        else {
            return None;
        };
        pins.get(name).cloned()
    }

    for process in &mut metadata.processes {
        for state in &mut process.states {
            match &mut state.operation {
                ProcessStateOperation::Request { request } => {
                    request.template_pin = pin_for(&pins, &request.connector, &request.input);
                }
                ProcessStateOperation::ForEach { for_each } => {
                    if let ProcessForEachState::Request { request, .. } = for_each.as_mut() {
                        request.template_pin = pin_for(&pins, &request.connector, &request.input);
                    }
                }
                _ => {}
            }
        }
    }
}

/// Load an optional top-level section (`!include`-resolved). Returns the
/// section's default value when the file is absent or blank.
/// Load `ingest.yaml`, whose one top-level key is `schemas:`.
///
/// Unlike a document template there is nothing to freeze: a schema *is* its
/// declaration, so what the loader reads is what the reader runs on.
fn load_ingest_schemas(dir: &Path) -> Result<Vec<crate::ingest::IngestSchema>, LoadError> {
    #[derive(Deserialize, Default)]
    struct IngestFile {
        #[serde(default)]
        schemas: Vec<crate::ingest::IngestSchema>,
    }

    let path = dir.join("ingest.yaml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let value = load_yaml_resolved(dir, &path)?;
    if value.is_null() {
        return Ok(Vec::new());
    }
    let parsed: IngestFile =
        serde_yaml::from_value(value).map_err(|source| LoadError::Yaml { path, source })?;
    Ok(parsed.schemas)
}

/// Stamp `<schema>@<hash>` onto every `local.ingest` activity.
///
/// The same mechanism, and the same reason, as the document template pin: a
/// column's declared type decides what an import means, so editing one changes
/// the revision of every process that imports with it — with no change to the
/// process compiler and no new entry in the dependency closure.
fn stamp_ingest_pins(metadata: &mut Metadata) {
    use crate::ingest::{INGEST_CAPABILITY, schema_pin};
    use crate::types::{ProcessForEachState, ProcessStateOperation, ProcessValue};

    let pins: std::collections::BTreeMap<String, String> = metadata
        .ingest_schemas
        .iter()
        .map(|schema| (schema.name.clone(), schema_pin(schema)))
        .collect();
    fn pin_for(
        pins: &std::collections::BTreeMap<String, String>,
        connector: &str,
        input: &std::collections::BTreeMap<String, ProcessValue>,
    ) -> Option<String> {
        if connector != INGEST_CAPABILITY {
            return None;
        }
        let ProcessValue::Literal {
            literal: serde_json::Value::String(name),
        } = input.get("schema")?
        else {
            return None;
        };
        pins.get(name).cloned()
    }

    for process in &mut metadata.processes {
        for state in &mut process.states {
            match &mut state.operation {
                ProcessStateOperation::Request { request } => {
                    if let Some(pin) = pin_for(&pins, &request.connector, &request.input) {
                        request.template_pin = Some(pin);
                    }
                }
                ProcessStateOperation::ForEach { for_each } => {
                    if let ProcessForEachState::Request { request, .. } = for_each.as_mut()
                        && let Some(pin) = pin_for(&pins, &request.connector, &request.input)
                    {
                        request.template_pin = Some(pin);
                    }
                }
                _ => {}
            }
        }
    }
}

fn load_section<T: serde::de::DeserializeOwned + Default>(
    dir: &Path,
    file: &str,
) -> Result<T, LoadError> {
    let path = dir.join(file);
    if !path.exists() {
        return Ok(T::default());
    }
    let value = load_yaml_resolved(dir, &path)?;
    if value.is_null() {
        return Ok(T::default());
    }
    serde_yaml::from_value(value).map_err(|source| LoadError::Yaml { path, source })
}

fn parse_file<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let text = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_yaml::from_str(&text).map_err(|source| LoadError::Yaml {
        path: path.to_path_buf(),
        source,
    })
}

/// Parse a YAML file and recursively splice every `!include`.
///
/// `root` is the metadata directory being loaded: an include that resolves
/// outside it is refused, whatever `..` or absolute path spelled it. A
/// directory somebody else wrote must not be able to read the host's files
/// into a description, and a directory that includes only its own files is
/// the only kind a bundle can carry anyway.
fn load_yaml_resolved(root: &Path, path: &Path) -> Result<Value, LoadError> {
    load_yaml_tracked(root, path, &mut HashSet::new())
}

/// `seen` holds the include chain currently being resolved (canonicalized
/// paths) so a file that transitively includes itself errors instead of
/// recursing until the stack overflows.
fn load_yaml_tracked(
    root: &Path,
    path: &Path,
    seen: &mut HashSet<PathBuf>,
) -> Result<Value, LoadError> {
    let key = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if !seen.insert(key.clone()) {
        return Err(LoadError::IncludeCycle {
            path: path.to_path_buf(),
        });
    }
    let value: Value = parse_file(path)?;
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    let resolved = resolve_includes(root, value, base, path, seen);
    seen.remove(&key);
    resolved
}

/// The file an `!include` names, once it is known to lie inside `root`.
///
/// Both sides are canonicalized, so a symbolic link out of the directory is
/// caught where it points, not where it sits. A target that does not exist
/// is handed on unchecked: the read that follows reports it.
fn include_inside(root: &Path, base: &Path, rel: &str, file: &Path) -> Result<PathBuf, LoadError> {
    let target = base.join(rel);
    let (Ok(root_canonical), Ok(target_canonical)) = (root.canonicalize(), target.canonicalize())
    else {
        return Ok(target);
    };
    if target_canonical.starts_with(&root_canonical) {
        Ok(target)
    } else {
        Err(LoadError::IncludeOutsideDirectory {
            path: file.to_path_buf(),
            include: rel.to_owned(),
            root: root.to_path_buf(),
        })
    }
}

fn resolve_includes(
    root: &Path,
    value: Value,
    base: &Path,
    file: &Path,
    seen: &mut HashSet<PathBuf>,
) -> Result<Value, LoadError> {
    match value {
        // donat-cli writes includes as plain quoted strings: "!include foo.yaml"
        Value::String(s) if s.starts_with("!include ") => {
            let rel = s["!include ".len()..].trim();
            load_yaml_tracked(root, &include_inside(root, base, rel, file)?, seen)
        }
        // ...but accept the genuine YAML-tag form too: !include foo.yaml
        Value::Tagged(tagged) if is_include_tag(&tagged.tag) => {
            let rel = tagged.value.as_str().ok_or_else(|| LoadError::BadInclude {
                path: file.to_path_buf(),
            })?;
            load_yaml_tracked(root, &include_inside(root, base, rel, file)?, seen)
        }
        Value::Mapping(map) => {
            let mut out = serde_yaml::Mapping::with_capacity(map.len());
            for (k, v) in map {
                out.insert(k, resolve_includes(root, v, base, file, seen)?);
            }
            Ok(Value::Mapping(out))
        }
        Value::Sequence(seq) => seq
            .into_iter()
            .map(|v| resolve_includes(root, v, base, file, seen))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Sequence),
        other => Ok(other),
    }
}

fn is_include_tag(tag: &serde_yaml::value::Tag) -> bool {
    tag.to_string().trim_start_matches('!') == "include"
}

/// The (table, column) pairs one command step writes.
///
/// Only the write steps are listed: reads, decisions and projections cannot put
/// a value in a column.
fn written_columns(
    step: &crate::types::CommandStep,
) -> Vec<(&crate::types::QualifiedTable, &String)> {
    use crate::types::CommandStepOperation as Op;

    match &step.operation {
        Op::Insert { insert } => insert
            .object
            .keys()
            .map(|column| (&insert.table, column))
            .collect(),
        Op::InsertMany { insert_many } => insert_many
            .object
            .keys()
            .map(|column| (&insert_many.table, column))
            .collect(),
        Op::InsertWhen { insert_when } => insert_when
            .object
            .keys()
            .map(|column| (&insert_when.table, column))
            .collect(),
        Op::Update { update } => update
            .set
            .keys()
            .map(|column| (&update.table, column))
            .collect(),
        Op::UpdateWhen { update_when } => update_when
            .set
            .keys()
            .map(|column| (&update_when.table, column))
            .collect(),
        Op::UpdateMany { update_many } => update_many
            .set
            .keys()
            .map(|column| (&update_many.table, column))
            .collect(),
        _ => vec![],
    }
}

/// Merge an overlay directory onto a base one.
///
/// Sources merge by name and their table and function lists concatenate.
/// Everything else is keyed by its own identity and must not collide. A
/// collision is an error, never a silent override — the overlay adds, it never
/// edits, which is what lets the base be audited on its own.
fn merge_metadata(base: Metadata, overlay: Metadata) -> Result<Metadata, String> {
    let Metadata {
        version: _,
        limits,
        permissions,
        sources,
        inherited_roles,
        query_collections,
        allowlist,
        remote_schemas,
        actions,
        custom_types,
        cron_triggers,
        rest_endpoints,
        commands,
        rules,
        connectors,
        processes,
        mcp,
        storage,
        templates,
        media,
        ingest_schemas,
        recurrence,
        tenancy,
        iam,
        quotas,
        scim,
        notifications,
        cubes,
        knowledge,
    } = base;

    let mut merged = overlay;

    merged.sources = merge_sources(sources, std::mem::take(&mut merged.sources))?;
    merge_keyed(
        &mut merged.commands,
        commands,
        |command| format!("{}.{}", command.source, command.name),
        "command",
    )?;
    merge_keyed(
        &mut merged.processes,
        processes,
        |process| format!("{}.{}", process.source, process.name),
        "process",
    )?;
    merge_keyed(
        &mut merged.rules.rules,
        rules.rules,
        |rule| rule.name.clone(),
        "rule",
    )?;
    merge_keyed(
        &mut merged.rules.types,
        rules.types,
        |declared| declared.name.clone(),
        "rule type",
    )?;
    merge_keyed(
        &mut merged.rules.decision_tables,
        rules.decision_tables,
        |table| table.name.clone(),
        "decision table",
    )?;
    merge_keyed(
        &mut merged.connectors,
        connectors,
        |connector| connector.name.clone(),
        "connector instance",
    )?;
    merge_keyed(
        &mut merged.actions,
        actions,
        |action| action.name.clone(),
        "action",
    )?;
    merge_keyed(
        &mut merged.remote_schemas,
        remote_schemas,
        |schema| schema.name.clone(),
        "remote schema",
    )?;
    merge_keyed(
        &mut merged.cron_triggers,
        cron_triggers,
        |trigger| trigger.name.clone(),
        "cron trigger",
    )?;
    merge_keyed(
        &mut merged.rest_endpoints,
        rest_endpoints,
        |endpoint| endpoint.name.clone(),
        "rest endpoint",
    )?;
    merge_keyed(
        &mut merged.query_collections,
        query_collections,
        |collection| collection.name.clone(),
        "query collection",
    )?;
    merge_keyed(
        &mut merged.inherited_roles,
        inherited_roles,
        |role| role.role_name.clone(),
        "inherited role",
    )?;
    merge_keyed(
        &mut merged.templates,
        templates,
        |template| template.name.clone(),
        "document template",
    )?;
    merge_keyed(
        &mut merged.ingest_schemas,
        ingest_schemas,
        |schema| schema.name.clone(),
        "ingest schema",
    )?;
    merged.allowlist.extend(allowlist);

    // Sections a deployment has exactly one of. Two answers is the one thing
    // configuration must never have to choose between, so the overlay is
    // allowed to supply one only when the base supplied none.
    merge_single(
        &mut merged.storage,
        storage,
        StorageMetadata::is_empty,
        "storage",
    )?;
    // The exception to "one answer only": the stricter of the two wins rather
    // than the pair being refused. An overlay adds, it never edits — and a
    // base that requires unbounded permissions to declare themselves must not
    // be quietly relaxed by composing something on top of it.
    // A base that set a ceiling keeps it; an overlay may add one where the
    // base had none, and two answers for the same role is a collision like any
    // other rather than a silent choice.
    if merged.limits.is_empty() {
        merged.limits = limits;
    } else if !limits.is_empty() && merged.limits != limits {
        return Err("both directories declare limits".to_string());
    }
    if permissions.unbounded_permissions == crate::bounds::UnboundedPolicy::Declared {
        merged.permissions.unbounded_permissions = crate::bounds::UnboundedPolicy::Declared;
    }
    merge_single(
        &mut merged.media,
        media,
        crate::media::MediaMetadata::is_empty,
        "media",
    )?;
    merge_single(
        &mut merged.recurrence,
        recurrence,
        crate::recurrence::RecurrenceMetadata::is_empty,
        "recurrence",
    )?;
    merge_single(
        &mut merged.custom_types,
        custom_types,
        CustomTypes::is_empty,
        "custom types",
    )?;
    merge_mcp(&mut merged.mcp, mcp)?;
    match (&merged.quotas, quotas) {
        (Some(_), Some(_)) => return Err("both directories declare quotas".to_string()),
        (None, base_quotas) => merged.quotas = base_quotas,
        (Some(_), None) => {}
    }
    match (&merged.iam, iam) {
        (Some(_), Some(_)) => return Err("both directories declare iam".to_string()),
        (None, base_iam) => merged.iam = base_iam,
        (Some(_), None) => {}
    }
    match (&merged.scim, scim) {
        (Some(_), Some(_)) => return Err("both directories declare scim".to_string()),
        (None, base_scim) => merged.scim = base_scim,
        (Some(_), None) => {}
    }
    match (&merged.notifications, notifications) {
        (Some(_), Some(_)) => return Err("both directories declare notifications".to_string()),
        (None, base_notifications) => merged.notifications = base_notifications,
        (Some(_), None) => {}
    }
    match (&merged.tenancy, tenancy) {
        (Some(_), Some(_)) => return Err("both directories declare tenancy".to_string()),
        (None, base_tenancy) => merged.tenancy = base_tenancy,
        (Some(_), None) => {}
    }
    merged.knowledge.merge_base(knowledge);
    // The overlay's cubes are added to the base's, base first. The same name
    // twice is refused where every other rule about a cube is, over the union.
    let overlay_cubes = std::mem::replace(&mut merged.cubes, cubes);
    merged.cubes.extend(overlay_cubes);

    Ok(merged)
}

fn merge_sources(base: Vec<Source>, overlay: Vec<Source>) -> Result<Vec<Source>, String> {
    let mut merged = base;
    for source in overlay {
        match merged
            .iter_mut()
            .find(|existing| existing.name == source.name)
        {
            Some(existing) => {
                for table in source.tables {
                    if existing.tables.iter().any(|tracked| {
                        tracked.table.schema() == table.table.schema()
                            && tracked.table.name() == table.table.name()
                    }) {
                        return Err(format!(
                            "table `{}` is tracked in both directories",
                            table.table
                        ));
                    }
                    existing.tables.push(table);
                }
                for function in source.functions {
                    if existing.functions.iter().any(|tracked| {
                        tracked.function.schema() == function.function.schema()
                            && tracked.function.name() == function.function.name()
                    }) {
                        return Err(format!(
                            "function `{}` is tracked in both directories",
                            function.function
                        ));
                    }
                    existing.functions.push(function);
                }
            }
            None => merged.push(source),
        }
    }
    Ok(merged)
}

/// Append the base's entries under the overlay's, refusing any shared key.
fn merge_keyed<T>(
    overlay: &mut Vec<T>,
    base: Vec<T>,
    key: impl Fn(&T) -> String,
    what: &str,
) -> Result<(), String> {
    for entry in base {
        let name = key(&entry);
        if overlay.iter().any(|existing| key(existing) == name) {
            return Err(format!("{what} `{name}` is declared in both directories"));
        }
        overlay.push(entry);
    }
    Ok(())
}

/// `mcp.yaml` across a composition. A package may publish its own tools: the
/// tools, table tools and upstreams of both directories are served, the base's
/// first, and a name published twice is a collision. The sections the engine
/// keeps one of — `context`, `metrics`, `preview`, `approvals`, `journal` —
/// may come from either directory, never from both.
fn merge_mcp(overlay: &mut McpMetadata, base: McpMetadata) -> Result<(), String> {
    if !base.is_configured() {
        return Ok(());
    }
    if !overlay.is_configured() {
        *overlay = base;
        return Ok(());
    }
    // An empty `mcp.yaml` says "publish nothing"; on top of a base that
    // publishes, that cannot be honoured by adding, and is not quietly
    // ignored either.
    if overlay.is_empty() && !base.is_empty() {
        return Err(
            "the overlay's mcp.yaml is empty (publish nothing) and its base publishes tools; \
             composition only adds, so remove the overlay's mcp.yaml or the base's tools"
                .to_string(),
        );
    }
    let mut published: std::collections::BTreeSet<String> = base
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .chain(
            base.table_tools
                .iter()
                .flat_map(|table| &table.operations)
                .map(|operation| operation.name.clone()),
        )
        .collect();
    for name in overlay.tools.iter().map(|tool| &tool.name).chain(
        overlay
            .table_tools
            .iter()
            .flat_map(|table| &table.operations)
            .map(|operation| &operation.name),
    ) {
        if !published.insert(name.clone()) {
            return Err(format!(
                "both directories publish an MCP tool named `{name}`"
            ));
        }
    }
    for upstream in &overlay.upstreams {
        if base
            .upstreams
            .iter()
            .any(|theirs| theirs.name == upstream.name)
        {
            return Err(format!(
                "both directories declare an MCP upstream named `{}`",
                upstream.name
            ));
        }
    }
    fn single<T>(overlay: &mut Option<T>, base: Option<T>, what: &str) -> Result<(), String> {
        match (overlay.is_some(), base) {
            (true, Some(_)) => Err(format!("both directories declare mcp.yaml `{what}:`")),
            (false, base) => {
                *overlay = base;
                Ok(())
            }
            (true, None) => Ok(()),
        }
    }
    single(&mut overlay.context, base.context, "context")?;
    single(&mut overlay.metrics, base.metrics, "metrics")?;
    single(&mut overlay.preview, base.preview, "preview")?;
    single(&mut overlay.approvals, base.approvals, "approvals")?;
    single(&mut overlay.journal, base.journal, "journal")?;
    let tools = std::mem::replace(&mut overlay.tools, base.tools);
    overlay.tools.extend(tools);
    let table_tools = std::mem::replace(&mut overlay.table_tools, base.table_tools);
    overlay.table_tools.extend(table_tools);
    let upstreams = std::mem::replace(&mut overlay.upstreams, base.upstreams);
    overlay.upstreams.extend(upstreams);
    overlay.resources.schema.enabled |= base.resources.schema.enabled;
    // A role either directory serves through MCP only is served so by the
    // composition: an overlay cannot open GraphQL to the base's agent role.
    for role in base.mcp_only_roles {
        if !overlay.mcp_only_roles.contains(&role) {
            overlay.mcp_only_roles.push(role);
        }
    }
    Ok(())
}

fn merge_single<T>(
    overlay: &mut T,
    base: T,
    is_absent: impl Fn(&T) -> bool,
    what: &str,
) -> Result<(), String> {
    if is_absent(overlay) {
        *overlay = base;
        return Ok(());
    }
    if !is_absent(&base) {
        return Err(format!("both directories declare {what}"));
    }
    Ok(())
}

/// Why a deployment may not track a table of `donat_config`, when one of its
/// sources does: the draft and the releases are read and written only through
/// the configuration tools, by the roles the current release names as editors
/// (ADR platform/010). A tracked one would be a way around them — a select
/// permission would show any role the configuration, an insert or update one
/// would write it without the editors' gate.
fn tracked_configuration_table(metadata: &Metadata) -> Option<String> {
    metadata.sources.iter().find_map(|source| {
        source
            .tables
            .iter()
            .find(|entry| entry.table.schema() == "donat_config")
            .map(|entry| {
                format!(
                    "table `donat_config.{}` is tracked in source `{}`; it holds the deployment's configuration, which only its editors change, through the configuration tools: remove it from the source's tables",
                    entry.table.name(),
                    source.name
                )
            })
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;
    // The same scratch directory and sample files the knowledge module's own
    // tests use. Kept here as well: a test helper is private to its module.
    static COUNTER: AtomicU32 = AtomicU32::new(0);

    /// A fresh, empty directory standing in for a metadata directory.
    fn tempdir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "donat_metadata_loader_{tag}_{}_{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        if dir.exists() {
            std::fs::remove_dir_all(&dir).unwrap();
        }
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    const OWN_DATABASE: &str = "- name: default\n  kind: postgres\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables: \"!include default/tables/tables.yaml\"\n";

    #[test]
    fn a_table_of_the_configuration_store_may_not_be_tracked() {
        for name in ["draft_document", "release_document", "current"] {
            let root = tempdir("config_store");
            write(&root, "version.yaml", "version: 3\n");
            write(&root, "databases/databases.yaml", OWN_DATABASE);
            write(
                &root,
                "databases/default/tables/tables.yaml",
                &format!("- table: {{ schema: donat_config, name: {name} }}\n"),
            );
            match load_metadata_dir(&root).expect_err("the deployment must be refused") {
                LoadError::Mcp { path, message } => {
                    assert_eq!(path, root.join("databases"));
                    assert_eq!(
                        message,
                        format!(
                            "table `donat_config.{name}` is tracked in source `default`; it holds the deployment's configuration, which only its editors change, through the configuration tools: remove it from the source's tables"
                        )
                    );
                }
                other => panic!("{other:?}"),
            }
        }
    }

    /// An `!include` reads the metadata directory's own files and nothing
    /// else: not a sibling directory through `..`, not an absolute path, and
    /// not a file a symbolic link inside the directory points out to.
    #[test]
    fn an_include_outside_the_metadata_directory_is_refused() {
        let outside = tempdir("include_outside");
        write(
            &outside,
            "secret.yaml",
            "- table: { schema: public, name: leaked }\n",
        );
        let dir = outside.join("metadata");
        write(&dir, "version.yaml", "version: 3\n");
        write(&dir, "databases/databases.yaml", OWN_DATABASE);

        for include in [
            "../../../../secret.yaml",
            outside.join("secret.yaml").to_str().unwrap(),
        ] {
            write(
                &dir,
                "databases/default/tables/tables.yaml",
                &format!("- \"!include {include}\"\n"),
            );
            let error = load_metadata_dir(&dir).expect_err("an include that leaves the directory");
            match &error {
                LoadError::IncludeOutsideDirectory {
                    include: named,
                    root,
                    ..
                } => {
                    assert_eq!(named, include);
                    assert_eq!(root, &dir);
                }
                other => panic!("expected IncludeOutsideDirectory, got {other}"),
            }
            assert!(
                error
                    .to_string()
                    .contains("resolves outside the metadata directory"),
                "{error}"
            );
        }

        // Inside the directory, the same spelling with `..` is fine.
        write(
            &dir,
            "databases/default/tables/public_pet.yaml",
            "table: { schema: public, name: pet }\n",
        );
        write(
            &dir,
            "databases/default/tables/tables.yaml",
            "- \"!include ../tables/public_pet.yaml\"\n",
        );
        load_metadata_dir(&dir).expect("an include that stays inside the directory");

        // A symbolic link inside that points outside is caught where it points.
        #[cfg(unix)]
        {
            // A directory linked out of the metadata directory is refused before
            // anything in it is read: every reader joins names onto the root.
            let linked_dir = tempdir("link_dir_outside");
            write(&linked_dir, "version.yaml", "version: 3\n");
            std::os::unix::fs::symlink(&outside, linked_dir.join("templates")).unwrap();
            let error = load_metadata_dir(&linked_dir).expect_err("a linked directory leading out");
            assert!(
                matches!(error, LoadError::LinkOutsideDirectory { .. }),
                "{error}"
            );
            assert!(
                error.to_string().contains("outside the metadata directory"),
                "{error}"
            );

            let link = dir.join("databases/default/tables/linked.yaml");
            std::os::unix::fs::symlink(outside.join("secret.yaml"), &link).unwrap();
            write(
                &dir,
                "databases/default/tables/tables.yaml",
                "- \"!include linked.yaml\"\n",
            );
            let error = load_metadata_dir(&dir).expect_err("a link out of the directory");
            // The walk meets the link before the include is resolved.
            assert!(
                matches!(error, LoadError::LinkOutsideDirectory { .. }),
                "{error}"
            );
        }
    }

    const RULE: &str = "\
---
description: A pet can be bought only while its status is \"available\".
roles: [customer, staff]
applies_to:
  tools: [catalogue_search]
  tables: [pet]
  columns: [pet.status]
---
A pet's `status` is one of three values.

Answer from the status and nothing else.
";

    const EXAMPLE: &str = "\
---
question: Which pets are for sale right now?
tool: catalogue_search
arguments:
  limit: 10
roles: [customer]
tags: [catalogue]
source: analyst, interview with the shop manager
---
\"For sale\" means status available.
";

    /// The smallest metadata directory that loads, plus `extra` files.
    fn metadata_dir(root: &Path, extra: &[(&str, &str)]) {
        write(root, "version.yaml", "version: 3\n");
        write(root, "databases/databases.yaml", "[]\n");
        for (rel, content) in extra {
            write(root, rel, content);
        }
    }

    /// One source with one table, `pet`, that `customer` and `staff` may read.
    const DATABASES: &str = "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: pet }
      select_permissions:
        - role: customer
          permission: { columns: [id, name, status], filter: {} }
        - role: staff
          permission: { columns: '*', filter: {} }
      insert_permissions:
        - role: staff
          permission: { columns: '*', check: {} }
";

    /// The tool the shared `RULE` and `EXAMPLE` name, published to both roles.
    const PUBLISHED: &str = "\
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: query
        name: catalogue_search
        description: Search the catalogue.
        permissions: [customer, staff]
";

    /// `mcp.yaml`: the published tool and a `context:` section.
    fn mcp(context: &str) -> String {
        format!("{PUBLISHED}{context}")
    }

    const CONTEXT: &str = "context:\n  permissions: [customer, staff]\n";

    /// A metadata directory that declares the roles, the table and the tool
    /// the shared `RULE` and `EXAMPLE` name, with `context` as the `context:`
    /// section of its `mcp.yaml`, plus `extra` files.
    fn app_dir(root: &Path, context: &str, extra: &[(&str, &str)]) {
        metadata_dir(
            root,
            &[
                ("databases/databases.yaml", DATABASES),
                ("mcp.yaml", &mcp(context)),
            ],
        );
        for (rel, content) in extra {
            write(root, rel, content);
        }
    }

    /// What loading `root` is refused with, as the analyst reads it.
    fn refusal(root: &Path) -> String {
        load_metadata_dir(root)
            .expect_err("the directory must be refused")
            .to_string()
    }

    fn knowledge_refusal(root: &Path, rel: &str, message: &str) -> String {
        format!(
            "invalid knowledge file {}: {message}",
            root.join(rel).display()
        )
    }

    fn mcp_refusal(root: &Path, message: &str) -> String {
        format!(
            "invalid MCP metadata in {}: {message}",
            root.join("mcp.yaml").display()
        )
    }

    #[test]
    fn knowledge_with_context_loads() {
        let root = tempdir("with_context");
        app_dir(
            &root,
            "context:\n  permissions: [customer, staff]\n  instructions: >-\n    Pet shop. Prices are US dollars\n    with two decimals.\n",
            &[
                ("knowledge/rules/buyable-pets.md", RULE),
                ("knowledge/examples/for-sale.md", EXAMPLE),
                ("knowledge/knowledge_test.yaml", "[]\n"),
            ],
        );

        let metadata = load_metadata_dir(&root).expect("the directory loads");

        let context = metadata.mcp.context.as_ref().expect("context is declared");
        assert_eq!(context.permissions, ["customer", "staff"]);
        assert_eq!(
            context.instructions.as_deref(),
            Some("Pet shop. Prices are US dollars with two decimals.")
        );
        assert!(!metadata.mcp.is_empty());
        assert_eq!(metadata.knowledge.rules.len(), 1);
        assert_eq!(metadata.knowledge.rules[0].id, "rule:buyable-pets");
        assert_eq!(metadata.knowledge.examples.len(), 1);
        assert_eq!(metadata.knowledge.examples[0].id, "example:for-sale");
    }

    #[test]
    fn knowledge_without_context_is_refused() {
        let message = "knowledge/ is declared but mcp.yaml has no context section, so nothing would ever serve it";

        // No mcp.yaml at all.
        let root = tempdir("no_mcp");
        metadata_dir(&root, &[("knowledge/rules/buyable-pets.md", RULE)]);
        let error = load_metadata_dir(&root).expect_err("nothing would serve the rule");
        assert_eq!(
            error.to_string(),
            format!(
                "invalid knowledge file {}: {message}",
                root.join("knowledge").display()
            )
        );
        assert!(matches!(error, LoadError::Knowledge { .. }));

        // An mcp.yaml that publishes tools but has no `context:`.
        let root = tempdir("no_context");
        metadata_dir(
            &root,
            &[
                ("mcp.yaml", "tools: []\n"),
                ("knowledge/examples/for-sale.md", EXAMPLE),
            ],
        );
        let error = load_metadata_dir(&root).expect_err("nothing would serve the example");
        assert!(error.to_string().ends_with(message), "{error}");

        // A directory that holds no file yet is still a declaration.
        let root = tempdir("empty_knowledge");
        metadata_dir(&root, &[("knowledge/rules/.gitkeep", "")]);
        let error = load_metadata_dir(&root).expect_err("the directory is declared");
        assert!(error.to_string().ends_with(message), "{error}");

        // No knowledge and no context is the engine as it was.
        let root = tempdir("neither");
        metadata_dir(&root, &[("mcp.yaml", "tools: []\n")]);
        let metadata = load_metadata_dir(&root).expect("loads");
        assert!(!metadata.knowledge.is_declared());
        assert!(metadata.mcp.context.is_none());
    }

    #[test]
    fn a_malformed_knowledge_file_stops_the_load() {
        let root = tempdir("malformed");
        app_dir(
            &root,
            CONTEXT,
            &[(
                "knowledge/rules/nobody.md",
                "---\ndescription: A rule.\nroles: []\n---\nBody.\n",
            )],
        );
        let error = load_metadata_dir(&root).expect_err("the rule serves nobody");
        assert_eq!(
            error.to_string(),
            format!(
                "invalid knowledge file {}: roles must name at least one role",
                root.join("knowledge/rules/nobody.md").display()
            )
        );
    }

    /// A package carries its own MCP tools: the base's and the overlay's are
    /// both served, a tool published twice is a collision, and a section the
    /// engine keeps one of comes from one directory only.
    #[test]
    fn extends_unions_mcp_tools() {
        let root = tempdir("extends_mcp");
        let base = root.join("base");
        let overlay = root.join("overlay");
        app_dir(&base, CONTEXT, &[]);
        let own_tool = "\
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: insert
        name: inventory_add
        description: Add a pet.
        permissions: [staff]
";
        metadata_dir(
            &overlay,
            &[
                ("extends.yaml", "extends:\n  - path: ../base\n"),
                ("mcp.yaml", own_tool),
            ],
        );
        let metadata = load_metadata_dir(&overlay).expect("the composition loads");
        let names: Vec<&str> = metadata
            .mcp
            .table_tools
            .iter()
            .flat_map(|table| &table.operations)
            .map(|operation| operation.name.as_str())
            .collect();
        assert_eq!(names, ["catalogue_search", "inventory_add"]);
        assert!(metadata.mcp.context.is_some(), "the base's context is kept");

        // A role the base serves through MCP only stays so on top.
        write(
            &base,
            "mcp.yaml",
            &format!("{}mcp_only_roles: [staff]\n", mcp(CONTEXT)),
        );
        let metadata = load_metadata_dir(&overlay).expect("the composition loads");
        assert_eq!(metadata.mcp.mcp_only_roles, ["staff"]);
        write(&base, "mcp.yaml", &mcp(CONTEXT));

        // The same name from both directories.
        write(&overlay, "mcp.yaml", PUBLISHED);
        let error = load_metadata_dir(&overlay).expect_err("published twice");
        assert!(
            error
                .to_string()
                .contains("both directories publish an MCP tool named `catalogue_search`"),
            "{error}"
        );
        // An empty overlay mcp.yaml cannot take the base's tools away.
        write(&overlay, "mcp.yaml", "{}\n");
        let error =
            load_metadata_dir(&overlay).expect_err("an empty overlay over a publishing base");
        assert!(
            error
                .to_string()
                .contains("the overlay's mcp.yaml is empty (publish nothing)"),
            "{error}"
        );
        // Two contexts.
        write(&overlay, "mcp.yaml", &format!("{own_tool}{CONTEXT}"));
        let error = load_metadata_dir(&overlay).expect_err("two contexts");
        assert!(
            error
                .to_string()
                .contains("both directories declare mcp.yaml `context:`"),
            "{error}"
        );
    }

    /// An overlay with no tables of its own needs no `databases.yaml`: every
    /// source comes from its base. A directory that extends nothing still
    /// does, and is told so in words.
    #[test]
    fn an_overlay_without_tables_needs_no_databases_file() {
        let root = tempdir("extends_no_databases");
        let base = root.join("base");
        let overlay = root.join("overlay");
        app_dir(&base, CONTEXT, &[]);
        metadata_dir(
            &overlay,
            &[
                ("extends.yaml", "extends:\n  - path: ../base\n"),
                ("knowledge/rules/a-first-rule.md", RULE),
            ],
        );
        std::fs::remove_file(overlay.join("databases/databases.yaml")).unwrap();
        let metadata = load_metadata_dir(&overlay).expect("the composition loads");
        assert_eq!(metadata.sources.len(), 1);
        assert_eq!(metadata.sources[0].name, "default");

        // Table files of its own and no databases.yaml: forgotten, refused.
        write(
            &overlay,
            "databases/default/tables/invoice.yaml",
            "table: { schema: public, name: invoice }\n",
        );
        let error = load_metadata_dir(&overlay).expect_err("tables without databases.yaml");
        assert!(
            error.to_string().contains("databases.yaml is missing"),
            "{error}"
        );
        std::fs::remove_dir_all(overlay.join("databases/default")).unwrap();

        let alone = root.join("alone");
        metadata_dir(&alone, &[]);
        std::fs::remove_file(alone.join("databases/databases.yaml")).unwrap();
        let error = load_metadata_dir(&alone).expect_err("nothing declares a source");
        assert_eq!(
            error.to_string(),
            format!(
                "{} is missing: a metadata directory declares its sources there, unless it extends a base that does (extends.yaml)",
                alone.join("databases/databases.yaml").display()
            )
        );
    }

    /// A role served through MCP only has no REST endpoint, including one
    /// that verifies its own caller and runs as the role.
    #[test]
    fn an_mcp_only_role_is_no_endpoints_run_as() {
        let root = tempdir("mcp_only_run_as");
        let endpoint = "\
- name: callback
  url: callback
  methods: [POST]
  definition:
    query:
      collection_name: hooks
      query_name: Search
  authenticate:
    signature:
      header: X-Signature
      algorithm: hmac_sha256
      encoding: hex
      signed_payload: \"{body}\"
      secret:
        value_from_env: HOOK_SECRET
    run_as: staff
";
        let collections = "\
- name: hooks
  definition:
    queries:
      - name: Search
        query: \"query { pet { id } }\"
";
        app_dir(
            &root,
            &format!("{CONTEXT}mcp_only_roles: [staff]\n"),
            &[
                ("rest_endpoints.yaml", endpoint),
                ("query_collections.yaml", collections),
            ],
        );
        let error = load_metadata_dir(&root).expect_err("an MCP-only role runs an endpoint");
        assert!(
            error.to_string().contains(
                "mcp_only_roles names `staff`, which rest endpoint `callback` runs as (authenticate.run_as)"
            ),
            "{error}"
        );
    }

    #[test]
    fn extends_unions_knowledge_and_refuses_duplicate_ids() {
        // The base declares the context and one rule; the overlay adds a rule
        // and an example and is served by the base's context.
        let root = tempdir("extends");
        let base = root.join("base");
        let overlay = root.join("overlay");
        app_dir(&base, CONTEXT, &[("knowledge/rules/buyable-pets.md", RULE)]);
        metadata_dir(
            &overlay,
            &[
                ("extends.yaml", "extends:\n  - path: ../base\n"),
                ("knowledge/rules/a-first-rule.md", RULE),
                ("knowledge/examples/for-sale.md", EXAMPLE),
            ],
        );

        let metadata = load_metadata_dir(&overlay).expect("the composition loads");
        let ids: Vec<&str> = metadata
            .knowledge
            .rules
            .iter()
            .map(|rule| rule.id.as_str())
            .collect();
        assert_eq!(ids, ["rule:a-first-rule", "rule:buyable-pets"]);
        assert_eq!(metadata.knowledge.examples.len(), 1);
        // A base is named the way the overlay reached it.
        let base_knowledge = overlay.join("../base").join("knowledge");
        assert_eq!(
            metadata.knowledge.directories,
            vec![base_knowledge.clone(), overlay.join("knowledge")]
        );
        assert_eq!(
            metadata.knowledge.bytes,
            (RULE.len() * 2 + EXAMPLE.len()) as u64
        );

        // An overlay adds; it never replaces a base file.
        write(&overlay, "knowledge/rules/buyable-pets.md", RULE);
        let error = load_metadata_dir(&overlay).expect_err("the id is declared twice");
        assert_eq!(
            error.to_string(),
            format!(
                "invalid knowledge file {overlay_file}: id `rule:buyable-pets` is declared twice: {base_file} and {overlay_file}",
                base_file = base_knowledge.join("rules/buyable-pets.md").display(),
                overlay_file = overlay.join("knowledge/rules/buyable-pets.md").display(),
            )
        );

        // The same stem in the two kinds is two ids, not one.
        std::fs::remove_file(overlay.join("knowledge/rules/buyable-pets.md")).unwrap();
        write(&overlay, "knowledge/examples/buyable-pets.md", EXAMPLE);
        assert!(load_metadata_dir(&overlay).is_ok());

        // Knowledge only in the overlay and context only in the base is one
        // deployment, and it is the composition that is checked.
        let root = tempdir("extends_context_in_base");
        let base = root.join("base");
        let overlay = root.join("overlay");
        app_dir(&base, CONTEXT, &[]);
        metadata_dir(
            &overlay,
            &[
                ("extends.yaml", "extends:\n  - path: ../base\n"),
                ("knowledge/rules/buyable-pets.md", RULE),
            ],
        );
        assert!(load_metadata_dir(&overlay).is_ok());
    }

    #[test]
    fn context_without_roles_is_refused() {
        for mcp in ["context:\n  permissions: []\n", "context: {}\n"] {
            let root = tempdir("context_roles");
            metadata_dir(&root, &[("mcp.yaml", mcp)]);
            let error = load_metadata_dir(&root).expect_err("context serves nobody");
            assert_eq!(
                error.to_string(),
                format!(
                    "invalid MCP metadata in {}: context must declare at least one role",
                    root.join("mcp.yaml").display()
                )
            );
        }
    }

    #[test]
    fn context_refuses_unknown_keys() {
        let root = tempdir("context_keys");
        metadata_dir(
            &root,
            &[(
                "mcp.yaml",
                "context:\n  permissions: [staff]\n  instruction: Typo.\n",
            )],
        );
        let error = load_metadata_dir(&root).expect_err("the key is unknown");
        assert!(
            error.to_string().contains("unknown field `instruction`"),
            "{error}"
        );
    }

    #[test]
    fn context_instructions_are_bounded() {
        let load = |instructions: &str| {
            let root = tempdir("context_instructions");
            app_dir(
                &root,
                &format!("context:\n  permissions: [staff]\n  instructions: {instructions}\n"),
                &[],
            );
            load_metadata_dir(&root).map_err(|error| match error {
                LoadError::Mcp { message, .. } => message,
                other => panic!("unexpected error: {other}"),
            })
        };

        assert!(load(&"a".repeat(1_500)).is_ok());
        assert_eq!(
            load(&"a".repeat(1_501)).unwrap_err(),
            "context.instructions is 1501 bytes; at most 1500 are allowed"
        );
        // Beside `metrics:` the engine's workflow is a step longer, and the
        // deployment's text is held to less so the whole stays within 2,000.
        let beside_metrics = |instructions: &str| {
            let root = tempdir("context_instructions_metrics");
            app_dir(
                &root,
                &format!(
                    "context:\n  permissions: [staff]\n  instructions: {instructions}\nmetrics:\n  permissions: [staff]\n"
                ),
                &[],
            );
            match load_metadata_dir(&root) {
                Err(LoadError::Mcp { message, .. }) => Err(message),
                Err(other) => Ok(other.to_string()),
                Ok(_) => Ok(String::new()),
            }
        };
        assert_eq!(
            beside_metrics(&"a".repeat(1_401)),
            Err(
                "context.instructions beside metrics: is 1401 bytes; at most 1400 are allowed"
                    .to_string()
            )
        );
        // At the bound `mcp.yaml` loads; what refuses the directory is a
        // later check — a metrics section with no cube — not the text.
        assert!(beside_metrics(&"a".repeat(1_400)).is_ok());
        // `context.store_query` gives a role a tool and adds no text to
        // `initialize`, so the bound beside `metrics:` is the same with it.
        let storing_beside_metrics = |instructions: &str| {
            let root = tempdir("context_instructions_store_metrics");
            app_dir(
                &root,
                &format!(
                    "context:\n  permissions: [staff]\n  instructions: {instructions}\n  store_query:\n    permissions: [staff]\nmetrics:\n  permissions: [staff]\n"
                ),
                &[],
            );
            match load_metadata_dir(&root) {
                Err(LoadError::Mcp { message, .. }) => Err(message),
                Err(other) => Ok(other.to_string()),
                Ok(_) => Ok(String::new()),
            }
        };
        assert_eq!(
            storing_beside_metrics(&"a".repeat(1_401)),
            Err(
                "context.instructions beside metrics: is 1401 bytes; at most 1400 are allowed"
                    .to_string()
            )
        );
        assert!(storing_beside_metrics(&"a".repeat(1_400)).is_ok());
        // Several lines are fine; a tab, another control character or a
        // direction override is not.
        assert!(load("\"Pet shop.\\nPrices are US dollars.\"").is_ok());
        for hidden in ["\"a\\tb\"", "\"a\\u0007b\"", "\"a\\u202Eb\""] {
            assert_eq!(
                load(hidden).unwrap_err(),
                "context.instructions contains a control or bidirectional formatting character",
                "{hidden}"
            );
        }
    }

    /// A rule file naming `roles`, with optional `applies_to` lines.
    fn rule_for(roles: &str, applies_to: &str) -> String {
        format!("---\ndescription: A rule.\nroles: {roles}\n{applies_to}---\nBody.\n")
    }

    /// An example file calling `tool` with `arguments`, readable by `roles`.
    fn example_for(roles: &str, tool: &str, arguments: &str) -> String {
        format!(
            "---\nquestion: Which pets are for sale?\ntool: {tool}\narguments: {arguments}\nroles: {roles}\n---\n"
        )
    }

    #[test]
    fn knowledge_role_must_be_declared() {
        let message = "role `auditor` holds no permission anywhere in this deployment";
        for rel in ["knowledge/rules/audit.md", "knowledge/examples/audit.md"] {
            let root = tempdir("undeclared_role");
            let file = if rel.contains("rules") {
                rule_for("[customer, auditor]", "")
            } else {
                example_for("[customer, auditor]", "catalogue_search", "{}")
            };
            app_dir(&root, CONTEXT, &[(rel, &file)]);
            assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
        }

        // `context.permissions` is held to the same rule, and is read first:
        // a file can only name a role the context admits.
        let root = tempdir("undeclared_context_role");
        app_dir(&root, "context:\n  permissions: [customer, auditor]\n", &[]);
        assert_eq!(
            refusal(&root),
            mcp_refusal(
                &root,
                "context role `auditor` holds no permission anywhere in this deployment"
            )
        );

        // A name `inherited_roles` declares is a role.
        let root = tempdir("inherited_role");
        app_dir(
            &root,
            "context:\n  permissions: [customer, manager]\n",
            &[
                (
                    "inherited_roles.yaml",
                    "- role_name: manager\n  role_set: [customer, staff]\n",
                ),
                ("knowledge/rules/managers.md", &rule_for("[manager]", "")),
            ],
        );
        let metadata = load_metadata_dir(&root).expect("an inherited role is declared");
        assert_eq!(metadata.knowledge.rules[0].roles, ["manager"]);
    }

    #[test]
    fn knowledge_role_must_be_in_context() {
        let message = "role `staff` is not in mcp.yaml context.permissions, so this file would never be served to it";
        let context = "context:\n  permissions: [customer]\n";
        let root = tempdir("role_outside_context");
        app_dir(
            &root,
            context,
            &[(
                "knowledge/rules/staff-only.md",
                &rule_for("[customer, staff]", ""),
            )],
        );
        assert_eq!(
            refusal(&root),
            knowledge_refusal(&root, "knowledge/rules/staff-only.md", message)
        );

        let root = tempdir("example_role_outside_context");
        app_dir(
            &root,
            context,
            &[(
                "knowledge/examples/staff-only.md",
                &example_for("[staff]", "catalogue_search", "{}"),
            )],
        );
        assert_eq!(
            refusal(&root),
            knowledge_refusal(&root, "knowledge/examples/staff-only.md", message)
        );

        // The matching is a published tool's: an inherited role is admitted
        // when the list names a role it is composed of.
        let root = tempdir("inherited_role_in_context");
        app_dir(
            &root,
            context,
            &[
                (
                    "inherited_roles.yaml",
                    "- role_name: member\n  role_set: [customer]\n",
                ),
                (
                    "knowledge/examples/members.md",
                    &example_for("[member]", "catalogue_search", "{}"),
                ),
            ],
        );
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn reserved_tool_name_is_refused() {
        let saved = |name: &str| {
            format!(
                "tools:\n  - name: {name}\n    description: A saved query.\n    source:\n      saved_query: {{ collection: agent, query: Pets }}\n    permissions: [staff]\n"
            )
        };
        let table = |name: &str| {
            format!(
                "table_tools:\n  - table: {{ schema: public, name: pet }}\n    operations:\n      - {{ operation: query, name: {name}, description: Search pets., permissions: [staff] }}\n"
            )
        };
        for name in crate::knowledge::CONTEXT_TOOL_NAMES {
            for mcp in [saved(name), table(name)] {
                // The names are the engine's whether or not this deployment
                // publishes the context tools yet.
                for context in ["", "context:\n  permissions: [staff]\n"] {
                    let root = tempdir("reserved_tool_name");
                    metadata_dir(
                        &root,
                        &[
                            ("databases/databases.yaml", DATABASES),
                            ("mcp.yaml", &format!("{mcp}{context}")),
                        ],
                    );
                    assert_eq!(
                        refusal(&root),
                        mcp_refusal(
                            &root,
                            &format!(
                                "tool name `{name}` is reserved for the engine's context tools"
                            )
                        )
                    );
                }
            }
        }
        // The configuration tools, likewise, whether or not this
        // deployment serves from a release.
        for name in crate::CONFIGURATION_TOOL_NAMES {
            for mcp in [saved(name), table(name)] {
                let root = tempdir("reserved_tool_name");
                metadata_dir(
                    &root,
                    &[("databases/databases.yaml", DATABASES), ("mcp.yaml", &mcp)],
                );
                assert_eq!(
                    refusal(&root),
                    mcp_refusal(
                        &root,
                        &format!(
                            "tool name `{name}` is reserved for the engine's configuration tools"
                        )
                    )
                );
            }
        }
        // The gateway's own tool, likewise.
        for mcp in [saved("describe_upstreams"), table("describe_upstreams")] {
            let root = tempdir("reserved_tool_name");
            metadata_dir(
                &root,
                &[("databases/databases.yaml", DATABASES), ("mcp.yaml", &mcp)],
            );
            assert_eq!(
                refusal(&root),
                mcp_refusal(
                    &root,
                    "tool name `describe_upstreams` is reserved for the engine's gateway tools"
                )
            );
        }
        assert_eq!(
            crate::knowledge::CONTEXT_TOOL_NAMES,
            [
                "get_instructions",
                "recall_queries",
                "list_stored_queries",
                "describe_schema",
                "get_context"
            ]
        );
    }

    /// What `mcp.yaml` is refused with when its `context:` section is `context`.
    fn context_refusal(context: &str, extra: &[(&str, &str)]) -> String {
        let root = tempdir("store_query");
        app_dir(&root, context, extra);
        match load_metadata_dir(&root).expect_err("the section must be refused") {
            LoadError::Mcp { path, message } => {
                assert_eq!(path, root.join("mcp.yaml"));
                message
            }
            other => panic!("unexpected error: {other}"),
        }
    }

    #[test]
    fn store_query_section_loads_with_defaults() {
        let root = tempdir("store_query_defaults");
        app_dir(
            &root,
            "context:\n  permissions: [customer, staff]\n  store_query:\n    permissions: [staff]\n",
            &[],
        );
        let metadata = load_metadata_dir(&root).expect("the section loads");
        let context = metadata.mcp.context.as_ref().expect("context is declared");
        let store = context
            .store_query
            .as_ref()
            .expect("store_query is declared");
        assert_eq!(store.permissions, ["staff"]);
        assert_eq!(store.subject, "X-Donat-User-Id");
        assert_eq!(store.source, None);
        assert_eq!(store.retention_days, 90);
        // Without a tenancy declaration the pairs are kept in `default`.
        assert_eq!(
            crate::knowledge::stored_query_source(&metadata),
            Some("default")
        );

        // Every key spelled out.
        let root = tempdir("store_query_explicit");
        app_dir(
            &root,
            "context:\n  permissions: [customer, staff]\n  store_query:\n    permissions: [staff]\n    subject: X-Donat-Employee-Id\n    source: default\n",
            &[],
        );
        let metadata = load_metadata_dir(&root).expect("the section loads");
        let store = metadata
            .mcp
            .context
            .as_ref()
            .and_then(|context| context.store_query.as_ref())
            .expect("store_query is declared");
        assert_eq!(store.subject, "X-Donat-Employee-Id");
        assert_eq!(store.source.as_deref(), Some("default"));

        // A context without the block publishes no write tool, and serializes
        // as it did before the block existed.
        let root = tempdir("store_query_absent");
        app_dir(&root, CONTEXT, &[]);
        let metadata = load_metadata_dir(&root).expect("the section loads");
        let context = metadata.mcp.context.as_ref().expect("context is declared");
        assert!(context.store_query.is_none());
        assert_eq!(crate::knowledge::stored_query_source(&metadata), None);
        assert_eq!(
            serde_json::to_value(context).expect("context serializes"),
            serde_json::json!({ "permissions": ["customer", "staff"] })
        );
    }

    #[test]
    fn memory_retention_is_declared_in_days_within_ten_years() {
        let with = |days: &str| {
            format!(
                "context:\n  permissions: [customer, staff]\n  store_query:\n    permissions: [staff]\n    retention_days: {days}\n"
            )
        };
        for days in ["0", "3651"] {
            assert_eq!(
                context_refusal(&with(days), &[]),
                "context.store_query.retention_days must be from 1 to 3650",
                "{days}"
            );
        }
        let root = tempdir("store_query_retention");
        app_dir(&root, &with("3650"), &[]);
        let metadata = load_metadata_dir(&root).expect("ten years loads");
        let store = metadata
            .mcp
            .context
            .as_ref()
            .and_then(|context| context.store_query.as_ref())
            .expect("store_query is declared");
        assert_eq!(store.retention_days, 3650);
        assert_eq!(
            serde_json::to_value(store).expect("serializes")["retention_days"],
            serde_json::json!(3650)
        );
    }

    #[test]
    fn store_query_without_roles_is_refused() {
        for block in ["store_query: {}", "store_query:\n    permissions: []"] {
            assert_eq!(
                context_refusal(
                    &format!("context:\n  permissions: [customer, staff]\n  {block}\n"),
                    &[]
                ),
                "context.store_query must declare at least one role",
                "{block}"
            );
        }
    }

    #[test]
    fn store_query_refuses_unknown_keys() {
        let root = tempdir("store_query_keys");
        app_dir(
            &root,
            "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n    tenant: X-Donat-Tenant-Id\n",
            &[],
        );
        let error = load_metadata_dir(&root).expect_err("the key is unknown");
        assert!(
            error.to_string().contains("unknown field `tenant`"),
            "{error}"
        );
    }

    #[test]
    fn store_query_role_must_be_declared() {
        // Read before whether the context admits it: a role nothing grants
        // anything to is a misspelling, and that is the more useful thing to
        // be told.
        assert_eq!(
            context_refusal(
                "context:\n  permissions: [customer, staff]\n  store_query:\n    permissions: [staff, staf]\n",
                &[]
            ),
            "context.store_query role `staf` holds no permission anywhere in this deployment"
        );
    }

    #[test]
    fn store_query_role_must_be_in_context() {
        assert_eq!(
            context_refusal(
                "context:\n  permissions: [customer]\n  store_query:\n    permissions: [staff]\n",
                &[]
            ),
            "context.store_query role `staff` is not in context.permissions, so it could store queries it could never recall"
        );

        // The matching is a published tool's: an inherited role is admitted
        // when the context names a role it is composed of.
        let root = tempdir("store_query_inherited");
        app_dir(
            &root,
            "context:\n  permissions: [customer]\n  store_query:\n    permissions: [member]\n",
            &[(
                "inherited_roles.yaml",
                "- role_name: member\n  role_set: [customer]\n",
            )],
        );
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn store_query_subject_must_be_a_session_variable() {
        let refused = |subject: &str| {
            context_refusal(
                &format!(
                    "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n    subject: {subject}\n"
                ),
                &[],
            )
        };
        for subject in ["user_id", "Authorization", "X-User-Id", "X-Donat-", "\"\""] {
            let named = subject.trim_matches('"');
            assert_eq!(
                refused(subject),
                format!(
                    "context.store_query.subject `{named}` must be a session variable (X-Donat-…)"
                ),
                "{subject}"
            );
        }
        // Either prefix, in any case, as a session stores it.
        for subject in ["x-donat-user-id", "X-Hasura-User-Id", "X-DONAT-EMPLOYEE"] {
            let root = tempdir("store_query_subject");
            app_dir(
                &root,
                &format!(
                    "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n    subject: {subject}\n"
                ),
                &[],
            );
            assert!(load_metadata_dir(&root).is_ok(), "{subject}");
        }
    }

    #[test]
    fn store_query_subject_may_not_be_a_role_or_the_tenant() {
        let block = |subject: &str| {
            format!(
                "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n    subject: {subject}\n"
            )
        };
        // A role is a desk, not a person: keyed by it, everyone at the desk
        // would read what anyone at the desk stored.
        for subject in [
            "X-Donat-Role",
            "x-hasura-role",
            "X-Donat-Default-Role",
            "X-Hasura-Default-Role",
            "X-Donat-Allowed-Roles",
            "x-hasura-allowed-roles",
        ] {
            assert_eq!(
                context_refusal(&block(subject), &[]),
                format!(
                    "context.store_query.subject `{subject}` names a role, not a person: everyone acting in the role would share one memory"
                ),
                "{subject}"
            );
        }

        // Nor the tenant: the variable `tenancy.yaml` declares, under either
        // prefix and in any case.
        let tenancy = "\
source: default
variable: X-Donat-Tenant-Id
key: tenant_id
registry:
  table: { schema: public, name: store }
  key: id
  status:
    column: status
    serving: [active]
";
        for subject in [
            "X-Donat-Tenant-Id",
            "x-donat-tenant-id",
            "X-Hasura-Tenant-Id",
        ] {
            assert_eq!(
                context_refusal(&block(subject), &[("tenancy.yaml", tenancy)]),
                format!(
                    "context.store_query.subject `{subject}` is the tenant of tenancy.yaml, not a person: everyone in the tenant would share one memory"
                ),
                "{subject}"
            );
        }
        // Without a tenancy declaration that name is a variable like any
        // other, and the deployment's to mean a person by.
        let root = tempdir("store_query_subject_untenanted");
        app_dir(&root, &block("X-Donat-Tenant-Id"), &[]);
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn the_table_stored_queries_are_kept_in_may_not_be_tracked() {
        let tracked = |permissions: &str| {
            format!(
                "{DATABASES}    - table: {{ schema: donat, name: stored_query }}\n{permissions}"
            )
        };
        let refused = |databases: &str, context: &str| {
            let root = tempdir("tracked_store");
            app_dir(&root, context, &[("databases/databases.yaml", databases)]);
            let said = refusal(&root);
            (root, said)
        };
        let expected = |root: &Path| {
            format!(
                "invalid MCP metadata in {}: table `donat.stored_query` is tracked in source `default`; it holds what agents stored through store_query, and only the engine reads or writes it: remove it from the source's tables",
                root.join("databases").display()
            )
        };
        // With a permission that would be a second way in, with one that
        // would read what the tools prove before they serve, and with none:
        // whether or not this deployment lets anyone store.
        for permissions in [
            "      insert_permissions:\n        - role: staff\n          permission: { columns: '*', check: {} }\n",
            "      select_permissions:\n        - role: staff\n          permission: { columns: '*', filter: {} }\n",
            "",
        ] {
            for context in [
                CONTEXT,
                "context:\n  permissions: [customer, staff]\n  store_query:\n    permissions: [staff]\n",
            ] {
                let (root, said) = refused(&tracked(permissions), context);
                assert_eq!(said, expected(&root), "{permissions}{context}");
            }
        }
        // Another table of the engine's schema is not this rule's business.
        let root = tempdir("tracked_other_engine_table");
        app_dir(
            &root,
            CONTEXT,
            &[(
                "databases/databases.yaml",
                &format!("{DATABASES}    - table: {{ schema: donat, name: file_uploads }}\n"),
            )],
        );
        assert!(load_metadata_dir(&root).is_ok());
    }

    /// `DATABASES` and a second source of another kind, `archive`.
    fn with_archive(kind: &str) -> String {
        format!("{DATABASES}- name: archive\n  kind: {kind}\n  configuration: {{}}\n  tables: []\n")
    }

    #[test]
    fn store_query_source_must_be_a_postgres_source_of_the_deployment() {
        let block = |source: &str| {
            format!(
                "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n    source: {source}\n"
            )
        };
        assert_eq!(
            context_refusal(&block("warehouse"), &[]),
            "context.store_query.source `warehouse` is not a source of this deployment"
        );
        assert_eq!(
            context_refusal(
                &block("archive"),
                &[("databases/databases.yaml", &with_archive("sqlite"))]
            ),
            "context.store_query.source `archive` is not a Postgres source; stored queries are kept in Postgres"
        );

        // The default is held to the same two rules: a deployment with no
        // source named `default` has to say where the pairs are kept.
        let renamed = DATABASES.replace("- name: default", "- name: shop");
        assert_eq!(
            context_refusal(
                "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n",
                &[("databases/databases.yaml", &renamed)]
            ),
            "context.store_query.source `default` is not a source of this deployment"
        );
        let root = tempdir("store_query_named_source");
        app_dir(
            &root,
            &block("shop"),
            &[("databases/databases.yaml", &renamed)],
        );
        let metadata = load_metadata_dir(&root).expect("the named source exists");
        assert_eq!(
            crate::knowledge::stored_query_source(&metadata),
            Some("shop")
        );
    }

    #[test]
    fn store_query_source_must_be_the_tenanted_source() {
        // Two Postgres sources, of which `archive` is the tenanted one.
        let tenancy = "\
source: archive
variable: X-Donat-Tenant-Id
key: tenant_id
registry:
  table: { schema: public, name: store }
  key: id
  status:
    column: status
    serving: [active]
";
        assert_eq!(
            context_refusal(
                "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n    source: default\n",
                &[
                    ("databases/databases.yaml", &with_archive("postgres")),
                    ("tenancy.yaml", tenancy),
                ]
            ),
            "context.store_query.source must be the tenanted source `archive`, so that erasing a tenant erases what it stored"
        );

        // Left out, the source is the tenanted one. (The directory still does
        // not load: this tenancy declaration names a registry nothing tracks,
        // and that is tenancy's to refuse, after `mcp.yaml` passed.)
        let root = tempdir("store_query_tenanted_default");
        app_dir(
            &root,
            "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n",
            &[
                ("databases/databases.yaml", &with_archive("postgres")),
                ("tenancy.yaml", tenancy),
            ],
        );
        let error = load_metadata_dir(&root).expect_err("the registry is not tracked");
        assert!(matches!(error, LoadError::Tenancy { .. }), "{error}");
    }

    #[test]
    fn store_query_is_a_reserved_tool_name() {
        let name = crate::knowledge::STORE_QUERY_TOOL;
        assert_eq!(name, "store_query");
        let saved = format!(
            "tools:\n  - name: {name}\n    description: A saved query.\n    source:\n      saved_query: {{ collection: agent, query: Pets }}\n    permissions: [staff]\n"
        );
        let table = format!(
            "table_tools:\n  - table: {{ schema: public, name: pet }}\n    operations:\n      - {{ operation: query, name: {name}, description: Search pets., permissions: [staff] }}\n"
        );
        for mcp in [saved, table] {
            // The name is the engine's whether or not this deployment
            // publishes the write tool, or any context tool, yet.
            for context in [
                "",
                "context:\n  permissions: [staff]\n",
                "context:\n  permissions: [staff]\n  store_query:\n    permissions: [staff]\n",
            ] {
                let root = tempdir("reserved_store_query");
                metadata_dir(
                    &root,
                    &[
                        ("databases/databases.yaml", DATABASES),
                        ("mcp.yaml", &format!("{mcp}{context}")),
                    ],
                );
                assert_eq!(
                    refusal(&root),
                    mcp_refusal(
                        &root,
                        "tool name `store_query` is reserved for the engine's context tools"
                    )
                );
            }
        }
        // The five read tools keep their list: its length and order are how
        // they are listed and dispatched.
        assert!(!crate::knowledge::CONTEXT_TOOL_NAMES.contains(&name));

        // Nor may knowledge name it as a business tool.
        let message = "tool `store_query` is one of the engine's context tools; name a published business tool";
        let rel = "knowledge/examples/remember.md";
        let root = tempdir("example_store_query");
        staff_tool_dir(&root, &[(rel, &example_for("[staff]", name, "{}"))]);
        assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
        let rel = "knowledge/rules/remember.md";
        let root = tempdir("rule_store_query");
        staff_tool_dir(
            &root,
            &[(
                rel,
                &rule_for("[staff]", "applies_to:\n  tools: [store_query]\n"),
            )],
        );
        assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
    }

    /// `catalogue_search` for both roles, and `inventory_add` for `staff` only.
    const STAFF_TOOL: &str = "\
table_tools:
  - table: { schema: public, name: pet }
    operations:
      - operation: query
        name: catalogue_search
        description: Search the catalogue.
        permissions: [customer, staff]
      - operation: insert
        name: inventory_add
        description: Add a pet to the inventory.
        permissions: [staff]
context:
  permissions: [customer, staff]
";

    fn staff_tool_dir(root: &Path, extra: &[(&str, &str)]) {
        metadata_dir(
            root,
            &[
                ("databases/databases.yaml", DATABASES),
                ("mcp.yaml", STAFF_TOOL),
            ],
        );
        for (rel, content) in extra {
            write(root, rel, content);
        }
    }

    #[test]
    fn example_tool_must_be_published_to_each_role() {
        let rel = "knowledge/examples/add-a-pet.md";
        let objects = "{ objects: [{ name: Rex }] }";
        let cases = [
            (
                example_for("[staff]", "inventory_lookup", "{}"),
                "tool `inventory_lookup` is not published in mcp.yaml",
            ),
            (
                example_for("[staff]", "get_instructions", "{}"),
                "tool `get_instructions` is one of the engine's context tools; name a published business tool",
            ),
            (
                example_for("[staff, customer]", "inventory_add", objects),
                "tool `inventory_add` is not published to role `customer`",
            ),
        ];
        for (file, message) in cases {
            let root = tempdir("example_tool");
            staff_tool_dir(&root, &[(rel, &file)]);
            assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
        }

        let root = tempdir("example_tool_published");
        staff_tool_dir(
            &root,
            &[(rel, &example_for("[staff]", "inventory_add", objects))],
        );
        assert!(load_metadata_dir(&root).is_ok());

        // A rule's `applies_to.tools` is held to the same three.
        let rel = "knowledge/rules/adding-pets.md";
        let cases = [
            (
                "applies_to:\n  tools: [inventory_lookup]\n",
                "tool `inventory_lookup` is not published in mcp.yaml",
            ),
            (
                "applies_to:\n  tools: [describe_schema]\n",
                "tool `describe_schema` is one of the engine's context tools; name a published business tool",
            ),
            (
                "applies_to:\n  tools: [catalogue_search, inventory_add]\n",
                "tool `inventory_add` is not published to role `customer`",
            ),
        ];
        for (applies_to, message) in cases {
            let root = tempdir("rule_tool");
            staff_tool_dir(&root, &[(rel, &rule_for("[customer, staff]", applies_to))]);
            assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
        }
    }

    #[test]
    fn table_tool_example_argument_keys_are_checked() {
        let rel = "knowledge/examples/search.md";
        let cases = [
            (
                example_for(
                    "[customer]",
                    "catalogue_search",
                    "{ limit: 10, colums: [id] }",
                ),
                "argument `colums` is not accepted by tool `catalogue_search` (accepted: columns, where, order_by, limit, offset)",
            ),
            (
                example_for(
                    "[staff]",
                    "inventory_add",
                    "{ objects: [{ name: Rex }], where: {} }",
                ),
                "argument `where` is not accepted by tool `inventory_add` (accepted: objects, returning)",
            ),
            (
                example_for("[staff]", "inventory_add", "{ returning: [id] }"),
                "tool `inventory_add` requires argument `objects`",
            ),
        ];
        for (file, message) in cases {
            let root = tempdir("example_arguments");
            staff_tool_dir(&root, &[(rel, &file)]);
            assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
        }

        let root = tempdir("example_arguments_accepted");
        staff_tool_dir(
            &root,
            &[(
                rel,
                &example_for(
                    "[customer]",
                    "catalogue_search",
                    "{ columns: [id, name], where: { status: { _eq: available } }, order_by: { id: asc }, limit: 10, offset: 0 }",
                ),
            )],
        );
        assert!(load_metadata_dir(&root).is_ok());
    }

    #[test]
    fn applies_to_must_name_tracked_tables() {
        let rel = "knowledge/rules/orders.md";
        let cases = [
            (
                "applies_to:\n  tables: [pet, order]\n",
                "applies_to.tables names `order`, which is not a tracked table",
            ),
            (
                "applies_to:\n  columns: [pet.status, order.total]\n",
                "applies_to.columns names `order.total`, but `order` is not a tracked table",
            ),
        ];
        for (applies_to, message) in cases {
            let root = tempdir("applies_to_table");
            app_dir(&root, CONTEXT, &[(rel, &rule_for("[staff]", applies_to))]);
            assert_eq!(refusal(&root), knowledge_refusal(&root, rel, message));
        }

        // A table is named the way an agent sees it: by its `custom_name`
        // where it has one, and by `<schema>_<name>` outside `public`.
        let root = tempdir("applies_to_custom_name");
        metadata_dir(
            &root,
            &[
                (
                    "databases/databases.yaml",
                    "\
- name: default
  kind: postgres
  configuration:
    connection_info:
      database_url:
        from_env: DONAT_DATABASE_URL
  tables:
    - table: { schema: public, name: pet }
      configuration:
        custom_name: animal
      select_permissions:
        - role: staff
          permission: { columns: '*', filter: {} }
    - table: { schema: sales, name: order }
      select_permissions:
        - role: staff
          permission: { columns: '*', filter: {} }
",
                ),
                ("mcp.yaml", "context:\n  permissions: [staff]\n"),
                (
                    rel,
                    &rule_for(
                        "[staff]",
                        "applies_to:\n  tables: [animal, sales_order]\n  columns: [animal.status]\n",
                    ),
                ),
            ],
        );
        assert!(load_metadata_dir(&root).is_ok());
        write(
            &root,
            rel,
            &rule_for("[staff]", "applies_to:\n  tables: [pet]\n"),
        );
        assert_eq!(
            refusal(&root),
            knowledge_refusal(
                &root,
                rel,
                "applies_to.tables names `pet`, which is not a tracked table"
            )
        );
    }

    #[test]
    fn cross_references_are_checked_over_the_composition() {
        // The base declares the roles, the table, the tool and the context;
        // the overlay's knowledge names them.
        let root = tempdir("extends_references");
        let base = root.join("base");
        let overlay = root.join("overlay");
        app_dir(&base, CONTEXT, &[]);
        metadata_dir(
            &overlay,
            &[
                ("extends.yaml", "extends:\n  - path: ../base\n"),
                ("knowledge/rules/buyable-pets.md", RULE),
                ("knowledge/examples/for-sale.md", EXAMPLE),
            ],
        );
        assert!(load_metadata_dir(&overlay).is_ok());

        write(
            &overlay,
            "knowledge/rules/audit.md",
            &rule_for("[auditor]", ""),
        );
        assert_eq!(
            refusal(&overlay),
            knowledge_refusal(
                &overlay,
                "knowledge/rules/audit.md",
                "role `auditor` holds no permission anywhere in this deployment"
            )
        );
    }
}

#[cfg(test)]
mod mask_load_tests {
    fn load(permission: &str, kind: &str) -> String {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let root = std::env::temp_dir().join(format!(
            "donat_masks_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("databases")).unwrap();
        std::fs::write(root.join("version.yaml"), "version: 3\n").unwrap();
        std::fs::write(
            root.join("databases/databases.yaml"),
            format!("- name: default\n  kind: {kind}\n  configuration:\n    connection_info:\n      database_url:\n        from_env: DONAT_DATABASE_URL\n  tables:\n    - table: {{ schema: public, name: card }}\n      select_permissions:\n        - role: clerk\n          permission: {permission}\n"),
        )
        .unwrap();
        match crate::load_metadata_dir(&root) {
            Ok(_) => "loaded".to_string(),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn a_mask_names_a_granted_column_of_a_postgres_source() {
        assert_eq!(
            load(
                "{ columns: [id, number], filter: {}, masks: { number: last4 } }",
                "postgres"
            ),
            "loaded"
        );
        let said = load(
            "{ columns: [id], filter: {}, masks: { number: last4 } }",
            "postgres",
        );
        assert!(
            said.contains("masks `number`, which the permission's columns do not grant"),
            "{said}"
        );
        let said = load(
            "{ columns: '*', filter: {}, masks: { number: last4 } }",
            "sqlite",
        );
        assert!(said.contains("masks are computed by Postgres"), "{said}");
        let said = load(
            "{ columns: '*', filter: {}, masks: { number: first2 } }",
            "postgres",
        );
        assert!(said.contains("unknown variant"), "{said}");
    }
}
