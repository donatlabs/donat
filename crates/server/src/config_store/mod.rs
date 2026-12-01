//! A deployment's configuration kept in its own database
//! (knowledgebase/platform/decisions/010, spec 022).
//!
//! Phase 1: a release is a set of documents — the files a metadata directory
//! holds, as text — stored in `donat_config`. The deploy-time `donat config
//! init` writes the first one; `serve`, `validate` and `migrate` read the
//! current one by writing it into a private directory and handing that to the
//! existing loader, so every reader the loader has keeps working unchanged.

pub mod db;
pub mod documents;
pub mod init;

pub use db::{Current, Initialized, NO_CURRENT_RELEASE, current_release};
pub use documents::{Document, PrivateDir, digest, is_document_path, write_dir};
pub use init::{editors, first_release, is_role_name};
