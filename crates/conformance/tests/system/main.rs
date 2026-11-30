//! The application suites, as one test binary of their own.
//!
//! `tests/it/` holds the engine's contract: what a query, a mutation, a
//! permission, a token or a tool call does. The suites here exercise something
//! larger — a whole application (`petshop_yaml`, `petshop_mcp_yaml`, `pethub`)
//! or a service outside the engine and its database (`file_attachments`, which
//! needs the object store). They are the slow end of the crate: about four
//! minutes of its ten before the split, three of them `petshop_yaml` alone.
//!
//! So they are a tier, not a favourite: `make conformance` runs the contract
//! and is what a change to the engine is checked against while it is being
//! written; `make conformance-system` runs these, and CI runs both on every
//! pull request.
//!
//! ```text
//! cargo test -p donat-conformance --test system pethub::
//! ```
//!
//! A suite goes here only if it needs an application's whole metadata or a
//! service beyond Postgres. It gets a `mod` line below, like a suite in
//! `tests/it/`; `scripts/check_test_modules.py` refuses a file that is here but
//! not declared.

mod file_attachments;
mod pethub;
mod petshop_mcp_yaml;
mod petshop_yaml;
mod support_notes_yaml;
