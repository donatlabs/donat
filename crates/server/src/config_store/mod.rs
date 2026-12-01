//! A deployment's configuration kept in its own database
//! (knowledgebase/platform/decisions/010, spec 022).
//!
//! Phase 1: a release is a set of documents — the files a metadata directory
//! holds, as text — stored in `donat_config`. The deploy-time `donat config
//! init` writes the first one; `serve`, `validate` and `migrate` read the
//! current one by writing it into a private directory and handing that to the
//! existing loader, so every reader the loader has keeps working unchanged.

pub mod documents;

pub use documents::{Document, PrivateDir, digest, write_dir};
