//! Every integration test of this crate, as one test binary.
//!
//! A file directly under `tests/` is a crate of its own: Cargo compiles it and
//! links it against the whole dependency graph separately. With one file per
//! provider that was 68 link steps and 68 executables carrying the same code.
//! Here each of those files is a module, so the crate is linked once.
//!
//! To run what used to be `--test acuity`:
//!
//! ```text
//! cargo test -p donat-connectors --features testing --test it acuity::
//! ```
//!
//! Three files stay directly under `tests/` — `local_document`, `local_image`
//! and `local_ingest`. Each installs its own counting `#[global_allocator]` to
//! measure peak memory, and a process has room for one: a test that owns a
//! process-wide resource is a binary of its own.
//!
//! A new test file goes in this directory **and** gets a `mod` line below.
//! `scripts/check_test_modules.py` refuses a file that is here but not
//! declared, because such a file compiles into nothing and its tests would
//! pass by never running.

mod declarations_support;
mod google_workspace_support;
mod microsoft_graph_support;
mod webhook_support;

mod acuity;
mod airtable;
mod asana;
mod bamboohr;
mod basecamp;
mod bitbucket;
mod box_platform;
mod cal_com;
mod calendly;
mod clickup;
mod clockify;
mod cloudflare;
mod discord;
mod dropbox;
mod dropbox_content;
mod eventbrite;
mod freshdesk;
mod github;
mod gitlab;
mod google_calendar;
mod google_drive;
mod google_gmail;
mod google_sheets;
mod grafana;
mod harvest;
mod hubspot;
mod intercom;
mod jira;
mod jotform;
mod linear;
mod local_code;
mod mailchimp;
mod mattermost;
mod mercado_pago;
mod microsoft_excel;
mod microsoft_onedrive;
mod microsoft_outlook;
mod microsoft_teams;
mod monday;
mod notion;
mod openai;
mod paddle;
mod pagerduty;
mod paypal;
mod pipedrive;
mod postmark;
mod projection;
mod provider_schema;
mod salesforce;
mod sendgrid;
mod sentry;
mod shopify;
mod slack;
mod surveymonkey;
mod telegram;
mod todoist;
mod trello;
mod twilio;
mod typeform;
mod uptimerobot;
mod woocommerce;
mod xero;
mod zendesk;
mod zoho_crm;
mod zoom;
