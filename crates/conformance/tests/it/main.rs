//! The engine-contract suites, as one test binary.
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
//! engines can be up at once: `--test-threads` bounds the whole binary, not
//! one suite file at a time, and each suite holds 13 to 18 connections at its
//! peak. `make conformance` takes the count from `CONFORMANCE_THREADS`; CI
//! passes 4.
//!
//! The application suites — `petshop_yaml`, `pethub`, `file_attachments` — are
//! a binary of their own, `tests/system/`: see its `main.rs` for why.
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
mod agent_facts;
mod agg_relay_introspection;
mod auth_env;
mod auth_keys;
mod auth_login;
mod column_masks;
mod commands;
mod config_connectors;
mod config_data;
mod config_editors;
mod config_publish;
mod config_schema;
mod config_secrets;
mod config_store;
mod connector_person_accounts;
mod connectors;
mod cron_triggers;
mod enabled_apis;
mod event_triggers;
mod files_local;
mod graphql_mutations;
mod graphql_queries;
mod introspect;
mod introspection_descriptions;
mod invoke_triggers;
mod jwk;
mod jwt;
mod jwt_claims_map;
mod mcp_clarify;
mod mcp_context;
mod mcp_gateway;
mod mcp_gateway_approval_person;
mod mcp_gateway_connect;
mod mcp_gateway_oauth;
mod mcp_journal;
mod mcp_metrics;
mod mcp_oauth;
mod mcp_protocol;
mod mcp_skills;
mod mcp_stored_queries;
mod mcp_supervision;
mod mcp_tools;
mod mcp_unanswered;
mod metadata_env;
mod metrics_endpoint;
mod migrate;
mod notifications;
mod otlp_export;
mod process_activity;
mod process_inbound;
mod processes;
mod remote_schemas;
mod rest_endpoints;
mod roles_inheritance;
mod rules;
mod scim;
mod scim_groups;
mod secret_rotation;
mod secret_store;
mod security;
mod sso_login;
mod subscriptions;
mod tenancy;
