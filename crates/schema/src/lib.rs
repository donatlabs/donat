//! The planner (milestones M2–M5): GraphQL operation + metadata + catalog
//! -> IR, with permissions applied.
//!
//! Resolves root fields by Donat v2 naming, walks selection sets
//! (fragments, aliases, @include/@skip, variables), restricts everything by
//! the role's permissions (column masks, row filters merged into
//! predicates, permission limits), substitutes session variables, and
//! cross-checks every column/relationship against the Postgres catalog.
//!
//! There is deliberately NO admin role and no permission bypass: every
//! request runs as an explicit role, and a table without a select
//! permission for that role simply does not exist in that role's schema.

mod commands;
mod iam;
mod introspection;
mod metrics;
mod multi_source;
mod naming;
mod plan;
mod plan_mutation;
mod predicate;
mod process_effects;
mod quotas;
mod rule_catalog;
mod tenancy;
pub mod tenancy_offboard;
pub mod tenancy_plan;
mod v1;
mod validators;

pub use commands::{
    CommandDescriptor, CompiledCommand, CompiledCommandCatalog, CompiledSourceCommandCatalog,
    compile_command_catalog, compile_command_source_catalog, finalize_command_effects,
    validate_command_catalog, validate_command_source_catalog,
};
pub use introspection::execute_introspection;
pub use metrics::{
    CubeTypes, DEFAULT_ROW_LIMIT, FilterOperator, FilterValue, MAX_ROW_LIMIT, METRIC_ROOT,
    MetricFilter, MetricOrderBy, MetricRequest, MetricTimeDimension, SortDirection, TIME_GRAINS,
    parse_time_grain, validate_metric_catalog,
};
pub use multi_source::{
    CompiledMultiSourceSchema, MultiSourcePlan, MultiSourcePlanner, QueryResponseSlot,
    SourceQueryPlan, execute_multi_source_introspection, metadata_roles,
};
pub use naming::{
    CrudRoots, RootNames, column_db_name, column_graphql_name, crud_roots, root_names,
    table_base_name,
};
pub use plan::{Plan, PlanError, Planner, Session};
pub use process_effects::{
    FinalizedCommandCatalog, FinalizedCommandEffect, FinalizedCompiledCommand,
    FinalizedSignalProcessEffect, FinalizedSourceCommandCatalog, FinalizedStartProcessEffect,
    ProcessEffectContract, ProcessEffectContractCatalog, ProcessEffectContractSource,
    ProcessSignalEffectContract,
};
pub use rule_catalog::compile_rule_catalog;
pub use tenancy::validate_tenancy_catalog;
