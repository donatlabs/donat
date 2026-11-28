//! Every conformance suite, as one test binary.
//!
//! A file directly under `tests/` is a crate of its own: Cargo compiles it and
//! links it against the whole dependency graph separately. With one file per
//! suite that was 35 link steps and 35 executables of about 80 MB carrying the
//! same harness. Here each of those files is a module, so the harness is
//! linked once.
//!
//! To run what used to be `--test mcp_tools`:
//!
//! ```text
//! cargo test -p donat-conformance --test it mcp_tools::
//! ```
//!
//! Suites still own their databases (`conf_<name>_<pid>_<n>`), so sharing a
//! process changes nothing about isolation. What it does change is how many
//! engines can be up at once: `--test-threads` now bounds the whole crate, not
//! one suite file at a time. `make conformance` and CI pass `--test-threads=4`
//! for the reason `jwt.rs` gives — the shared Postgres has 100 connections.
//!
//! Four suites stay directly under `tests/` — `backend_matrix`,
//! `clickhouse_multi_database`, `multi_source`, `tandt_clickhouse_contract`.
//! CI jobs with a second database name them with `--test <name>`: a binary
//! that does not exist fails that step, where a name filter that matches
//! nothing would pass it.
//!
//! A new suite goes in this directory **and** gets a `mod` line below.
//! `scripts/check_test_modules.py` refuses a file that is here but not
//! declared, because such a file compiles into nothing and its tests would
//! pass by never running.

mod actions;
mod agg_relay_introspection;
mod auth_env;
mod auth_login;
mod commands;
mod connectors;
mod cron_triggers;
mod enabled_apis;
mod event_triggers;
mod file_attachments;
mod graphql_mutations;
mod graphql_queries;
mod introspection_descriptions;
mod invoke_triggers;
mod jwk;
mod jwt;
mod jwt_claims_map;
mod mcp_oauth;
mod mcp_tools;
mod migrate;
mod pethub;
mod petshop_yaml;
mod process_activity;
mod process_inbound;
mod processes;
mod remote_schemas;
mod rest_endpoints;
mod roles_inheritance;
mod rules;
mod security;
mod sso_login;
mod subscriptions;
mod tenancy;
