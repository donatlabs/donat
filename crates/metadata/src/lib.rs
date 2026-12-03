//! Donat v2-compatible metadata: the typed model and the YAML directory
//! loader. This crate is the single source of truth for "what the user
//! configured"; everything downstream (schema generation, permissions,
//! sqlgen) consumes these types and never re-reads YAML.

pub mod bounds;
pub mod cubes;
pub mod documents;
pub mod iam;
pub mod ingest;
pub mod invoke;
pub mod journal;
pub mod knowledge;
pub mod limits;
mod loader;
pub mod local;
pub mod media;
mod phone;
pub mod quotas;
pub mod recurrence;
mod roles;
pub mod notifications;
pub mod scim;
pub mod skills;
pub mod supervision;
pub mod tenancy;
mod types;
pub mod unanswered;
pub mod upstreams;

pub use bounds::{
    BoundsError, PermissionsMetadata, UnboundedPolicy, UnboundedReason, binds_caller,
    validate_permission_bounds,
};
pub use cubes::{
    Aggregate, Cube, CubePermission, CubeRows, Dimension, METRIC_TOOL_NAMES, Measure, MemberKind,
    QUERY_CUBE, QUERY_CUBE_ARGUMENTS, Ratio, TimeDimension, cube_table, cubes_in_view,
    split_column_path,
};
pub use documents::{
    DOCUMENT_CAPABILITY, DocumentTemplate, DocumentTemplateBounds, DocumentTemplateError,
    DocumentTemplateKind, HTML_SCALAR, RESERVED_INPUT_KEYS, validate_document_templates,
};
pub use iam::{
    ActionMapping, ActionTemplates, CommandActionMapping, CommandActionOverride, GrantRelation,
    GrantWriteTarget, IamDeclarationError, IamMetadata, IamOperation, ResourceOverride,
    validate_iam_declaration,
};
pub use ingest::{
    INGEST_CAPABILITY, INGEST_INPUT_KEYS, INGEST_SCALARS, IngestBounds, IngestColumn,
    IngestRowErrorPolicy, IngestSchema, IngestSchemaError, IngestSchemaKind, IngestSheetSelector,
    schema_pin, validate_ingest_schemas,
};
pub use invoke::{
    Bind, Foreach, INVOKED_SESSION_VARIABLE, InvokeSession, InvokeTarget,
    OCCURRENCE_SCHEDULED_TIME, ThenCommand, Unnest, cron_target, event_target,
    invoke_targets_without_a_person, row_tenant_column, validate_invoke_targets,
};
pub use knowledge::{Knowledge, KnowledgeAppliesTo, KnowledgeExample, KnowledgeRule};
pub use limits::{Ceiling, LimitsMetadata};
pub use loader::{LoadError, load_metadata_dir, load_tenancy, load_upstreams};
pub use local::{
    LOCAL_NAMESPACE, LocalCapabilityCatalog, LocalCapabilityError, is_local,
    validate_local_capabilities,
};
pub use media::{
    CODE_CAPABILITY, CodeDelivery, CodeErrorCorrection, CodeFormat, CodePayloadSpec,
    CodePayloadType, CodeTemplate, DECODABLE_MEDIA_TYPES, IMAGE_CAPABILITY, ImageAnimation,
    ImageFit, ImageOutputFormat, ImageTarget, ImageTargetKind, MediaDeclarationError,
    MediaMetadata, SVG_MEDIA_TYPE, Symbology, parse_origin, url_origin,
    validate_media_declarations,
};
pub use phone::{PhoneRegion, PhoneRegionError, PhoneRejection, normalize_phone};
pub use quotas::{
    Entitlement, QuotaConsumer, QuotaCounters, QuotaDeclarationError, QuotaLimitLookup,
    QuotaLimits, QuotaMetadata, validate_quota_declaration,
};
pub use recurrence::{
    MAX_DECLARABLE_OCCURRENCES, MAX_DECLARABLE_WINDOW_SECONDS, RECURRENCE_CAPABILITY,
    RECURRENCE_OPERATIONS, RecurrenceDeclarationError, RecurrenceMetadata, RecurrencePolicy,
    parse_window_seconds, validate_recurrence_declarations,
};
pub use roles::{declared_roles, role_admitted, select_permissions};
pub use notifications::NotificationsMetadata;
pub use scim::ScimMetadata;
pub use tenancy::{
    ColumnBinding, CrossTenantRead, SharedAccess, SubjectBinding, TableScope, TenancyBinding,
    TenancyDeclarationError, TenancyMetadata, TenancyTrust, TenantExemption, TenantKeyOverride,
    TenantRegistry, TenantStatusGate, UnscopedStepPolicy, validate_tenancy_declaration,
    validate_untenanted_commands,
};
pub use types::*;

/// The engine's configuration tools, given to the roles a release names as
/// its editors (ADR platform/010). Reserved: no tool `mcp.yaml` publishes may
/// take one of these names.
pub const CONFIGURATION_TOOL_NAMES: [&str; 23] = [
    "config_list_documents",
    "config_read_document",
    "config_write_document",
    "config_delete_document",
    "config_diff",
    "config_add_table",
    "config_grant_select",
    "config_editors",
    "config_set_editors",
    "config_publish",
    "config_releases",
    "config_republish",
    "config_create_table",
    "config_add_column",
    "config_set_secret",
    "config_secrets",
    "config_delete_secret",
    "config_add_index",
    "config_add_source",
    "config_tables",
    "config_rename_column",
    "config_drop_column",
    "config_drop_table",
];
