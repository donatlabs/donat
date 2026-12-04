//! A deployment's configuration kept in its own database
//! (knowledgebase/platform/decisions/010, spec 022).
//!
//! Phase 1: a release is a set of documents — the files a metadata directory
//! holds, as text — stored in `donat_config`. The deploy-time `donat config
//! init` writes the first one; `serve`, `validate` and `migrate` read the
//! current one by writing it into a private directory and handing that to the
//! existing loader, so every reader the loader has keeps working unchanged.

pub mod data_change;
pub mod db;
pub mod documents;
pub mod init;
pub mod schema;
pub mod secret;

pub use db::{Current, Initialized, Listener, NO_CURRENT_RELEASE, current_release, listen};
pub use documents::{Document, PrivateDir, digest, is_document_path, read_dir, write_dir};
pub use init::{editors, first_release, is_role_name};
pub mod apply;
pub mod draft;
pub mod follow;
pub mod verbs;

/// What a process serving from the current release keeps to let that
/// release's editors write the draft: the database the release was read from,
/// its number, and the roles its `configuration.yaml` names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editing {
    pub database_url: String,
    pub release: i64,
    pub editors: Vec<String>,
}

impl Editing {
    /// Whether `role` edits this release's configuration.
    pub fn admits(&self, role: &str) -> bool {
        self.editors.iter().any(|editor| editor == role)
    }
}

/// Why a release's editors cannot edit it, if they cannot: an editor is a role
/// a verified session grants, and the role a request nobody authenticated runs
/// as (`unauthorized`) would hand the configuration to anyone.
pub fn anonymous_editor(
    release: i64,
    editors: &[String],
    unauthorized: Option<&str>,
) -> Option<String> {
    let anonymous = unauthorized?;
    editors.iter().any(|editor| editor == anonymous).then(|| {
        format!(
            "release {release} names `{anonymous}` as an editor, and DONAT_GRAPHQL_UNAUTHORIZED_ROLE \
             makes every unauthenticated request `{anonymous}`: an editor must be a role a \
             verified session grants"
        )
    })
}
