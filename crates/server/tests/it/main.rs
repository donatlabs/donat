//! The engine's integration tests, as one test binary.
//!
//! A file directly under `tests/` is a crate of its own: Cargo compiles it and
//! links it against the whole engine separately — ten to sixteen seconds of
//! processor time and about 100 MB each. Here each of those files is a module,
//! so the engine is linked once for all of them.
//!
//! To run what used to be `--test process_start`:
//!
//! ```text
//! cargo test -p donat-server --test it process_start::
//! ```
//!
//! Sixteen files stay directly under `tests/`, for two reasons.
//!
//! Eleven call `std::env::set_var`. The environment belongs to the process, so
//! a test that writes to it is not safe beside tests it has never heard of;
//! each of those files keeps a process of its own. A test that needs the
//! environment changed goes there, not here.
//!
//! Five — `mysql_e2e`, `mysql_runtime`, `mysql_mutations`,
//! `multi_source_runtime`, `clickhouse_runtime` — are named by a CI job with
//! `--test <name>`, the job that has the live database. A binary that does not
//! exist fails that step; a name filter that matches nothing would pass it,
//! and those tests skip quietly wherever the database is absent.
//!
//! A new test file goes in this directory **and** gets a `mod` line below.
//! `scripts/check_test_modules.py` refuses a file that is here but not
//! declared, because such a file compiles into nothing and its tests would
//! pass by never running.

#[path = "../support/mod.rs"]
mod support;

mod app_test_cli;
mod auth_guards;
mod cli;
mod commands;
mod connector_catalog_registry;
mod migrate;
mod petshop_candidate;
mod pool_bounds;
mod postgres_tls;
mod process_diagnostics;
mod process_migration;
mod process_reconcile;
mod process_serve_readonly;
mod process_signal;
mod process_start;
mod process_timer;
mod process_transition;
mod source_selection;
mod sqlite_e2e;
mod sqlite_mutations;
mod sqlite_runtime;
mod state;
mod tandt_clickhouse_contract;
mod tenancy_generator;
mod upstream_bounds;
mod validate_secrets;
