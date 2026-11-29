// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.

//! Declared metrics, against a database.
//!
//! `crates/metadata` decides everything about a cube that metadata alone can:
//! its shape, its names, that its table is tracked, that every role it lists
//! may aggregate that table, and that `rows` says what the role's filter does.
//! What it cannot decide is anything a catalog has to answer — that a column
//! exists, what type it has, where a relationship past the first leads, and
//! whether a role may select what a member reads.
//!
//! That last one is the rule this file exists for. A role is never allowed to
//! aggregate a column it cannot select: `count` grouped by a hidden column
//! enumerates its values, `sum` over one grouped down to a single row returns
//! it, and a filter on one counts the rows above a threshold. There is no
//! aggregate-only form of a hidden column that does not leak it, so a cube
//! that would need one does not deploy.
//!
//! Both entry points run [`validate_metric_catalog`]: `donat validate`
//! collects every problem for an operator, and the boot compile refuses to
//! publish a snapshot with one.
//!
//! The second half is a request. A [`MetricRequest`] names a cube, measures,
//! dimensions, a time dimension at a grain, filters and an order;
//! [`Planner::validate_metric_request`] holds it to the cube, and
//! [`Planner::plan_metric`] turns it into one [`RootField::Metric`]. Every row
//! bound in that plan comes from `permission_predicate` — the role's filter,
//! the tenant, the grants — for the cube's table and for each table a
//! relationship reaches, and from nowhere else: nothing in a cube or in a
//! request can widen it.

use std::collections::HashMap;

use donat_catalog_types::{Catalog, ColumnInfo, TableInfo};
use donat_ir::{
    BoolExp, CompareOp, MetricFunction, MetricGroup, MetricHop, MetricMeasure, MetricOrder,
    MetricQuery, MetricValue, NullsOrder, OrderDirection, RootField, Scalar, Table, TimeGrain,
    WallClock,
};
use donat_metadata::{
    Aggregate, Cube, Measure, MemberKind, Metadata, QualifiedTable, TableEntry, TimeDimension,
};
use serde_json::Value as Json;

use crate::naming::table_base_name;
use crate::plan::TableCtx;
use crate::{PlanError, Planner, Session};

/// The path every problem with a cube is reported under.
const CUBES_PATH: &str = "cubes";

/// Types `sum` and `avg` accept.
fn is_numeric(pg_type: &str) -> bool {
    matches!(
        pg_type,
        "int2" | "int4" | "int8" | "numeric" | "float4" | "float8"
    )
}

/// Types `min` and `max` accept.
fn is_orderable(pg_type: &str) -> bool {
    is_numeric(pg_type)
        || matches!(
            pg_type,
            "text"
                | "varchar"
                | "bpchar"
                | "citext"
                | "date"
                | "time"
                | "timestamp"
                | "timestamptz"
        )
}

/// Types with no equality to group by, and arrays. Everything else — enums,
/// `uuid`, `bool`, domains — can be grouped.
fn cannot_be_grouped(pg_type: &str) -> bool {
    pg_type.starts_with('_')
        || matches!(
            pg_type,
            "json" | "xml" | "geometry" | "geography" | "point" | "bytea"
        )
}

/// Types a time dimension buckets.
fn is_time(pg_type: &str) -> bool {
    matches!(pg_type, "date" | "timestamp" | "timestamptz")
}

/// One relationship a column path crosses.
pub(crate) struct MetricPathHop<'a> {
    /// The table the relationship leads to.
    pub(crate) entry: &'a TableEntry,
    pub(crate) info: &'a TableInfo,
    /// (column on the table left, column on the table reached).
    pub(crate) join: Vec<(String, String)>,
}

/// A member's column path, resolved against the catalog.
pub(crate) struct MetricPath<'a> {
    /// Outermost first; empty for a column of the cube's own table.
    pub(crate) hops: Vec<MetricPathHop<'a>>,
    /// The table the column is on: the last hop's, or the cube's own.
    pub(crate) entry: &'a TableEntry,
    pub(crate) info: &'a TableInfo,
    pub(crate) column: &'a ColumnInfo,
}

fn table_name(info: &TableInfo) -> String {
    format!("{}.{}", info.schema, info.name)
}

impl<'a> Planner<'a> {
    /// A context for reading a table's metadata with no role applied.
    fn metric_table(&self, table: &QualifiedTable) -> Option<TableCtx<'a>> {
        let entry = self.entry_for(table)?;
        let info = self.catalog_table(table)?;
        Some(TableCtx {
            entry,
            info,
            perms: vec![],
            type_name: table_base_name(entry),
        })
    }

    /// Follow a column path from a cube's table: every relationship must be an
    /// object relationship that leads to a tracked table, and the last segment
    /// a column of the table reached.
    ///
    /// The error is the message without its subject.
    pub(crate) fn metric_path(
        &self,
        table: &QualifiedTable,
        path: &str,
    ) -> Result<MetricPath<'a>, String> {
        let Some((relationships, column)) = donat_metadata::split_column_path(path) else {
            return Err(format!(
                "column '{path}' must be a column, or relationships and a column joined by '.'"
            ));
        };
        let Some(mut ctx) = self.metric_table(table) else {
            return Err(format!(
                "{}.{} is not tracked",
                table.schema(),
                table.name()
            ));
        };
        let mut hops = Vec::new();
        for name in relationships {
            let Some(relationship) = ctx
                .entry
                .object_relationships
                .iter()
                .find(|relationship| relationship.name == name)
            else {
                return Err(format!(
                    "'{name}' is not an object relationship of {}",
                    table_name(ctx.info)
                ));
            };
            let (remote, join) = self
                .object_rel_target(&ctx, relationship, CUBES_PATH)
                .map_err(|error| error.message)?;
            let Some(reached) = self.metric_table(&remote) else {
                return Err(format!(
                    "'{name}' leads to {}.{}, which is not tracked",
                    remote.schema(),
                    remote.name()
                ));
            };
            hops.push(MetricPathHop {
                entry: reached.entry,
                info: reached.info,
                join,
            });
            ctx = reached;
        }
        let Some(column) = ctx.info.column(column) else {
            return Err(format!("{} has no column '{column}'", table_name(ctx.info)));
        };
        Ok(MetricPath {
            hops,
            entry: ctx.entry,
            info: ctx.info,
            column,
        })
    }

    /// Every problem with one cube that needs this source's catalog.
    fn cube_problems(&self, cube: &Cube) -> Vec<String> {
        let mut problems = Vec::new();
        for measure in &cube.measures {
            let subject = member_subject(cube, MemberKind::Measure, &measure.name);
            if let Some(path) = &measure.column {
                match self.metric_path(&cube.table, path) {
                    Err(message) => problems.push(format!("{subject}: {message}")),
                    Ok(resolved) => {
                        let found =
                            measure_type_problem(measure.aggregate, path, &resolved.column.pg_type);
                        problems.extend(found.map(|message| format!("{subject}: {message}")));
                        self.role_problems(cube, &subject, &resolved, &mut problems);
                    }
                }
            }
            if let Some(filter) = &measure.filter {
                self.filter_problems(cube, &subject, filter, &mut problems);
            }
        }
        for dimension in &cube.dimensions {
            let subject = member_subject(cube, MemberKind::Dimension, &dimension.name);
            let path = &dimension.column;
            match self.metric_path(&cube.table, path) {
                Err(message) => problems.push(format!("{subject}: {message}")),
                Ok(resolved) => {
                    let pg_type = resolved.column.pg_type.as_str();
                    if cannot_be_grouped(pg_type) {
                        problems.push(format!(
                            "{subject}: '{path}' is {pg_type}, which cannot be grouped"
                        ));
                    } else if pg_type == "timestamptz" {
                        // A plain dimension has no zone, so there is nothing to
                        // read a filter value on it in, and what it would group
                        // by is an instant nobody asked for.
                        problems.push(format!(
                            "{subject}: '{path}' is timestamptz; declare it as a time dimension, with the time_zone its values are read in"
                        ));
                    }
                    self.role_problems(cube, &subject, &resolved, &mut problems);
                }
            }
        }
        for dimension in &cube.time_dimensions {
            let subject = member_subject(cube, MemberKind::TimeDimension, &dimension.name);
            let path = &dimension.column;
            match self.metric_path(&cube.table, path) {
                Err(message) => problems.push(format!("{subject}: {message}")),
                Ok(resolved) => {
                    let pg_type = resolved.column.pg_type.as_str();
                    if !is_time(pg_type) {
                        problems.push(format!(
                            "{subject}: '{path}' is {pg_type}; a time dimension is a date, timestamp or timestamptz column"
                        ));
                    } else if pg_type == "timestamptz" && dimension.time_zone.is_none() {
                        problems.push(format!(
                            "{subject}: a timestamptz column needs time_zone, the zone its days and months are counted in"
                        ));
                    } else if pg_type != "timestamptz" && dimension.time_zone.is_some() {
                        problems.push(format!(
                            "{subject}: time_zone applies only to a timestamptz column; '{path}' is {pg_type}"
                        ));
                    }
                    self.role_problems(cube, &subject, &resolved, &mut problems);
                }
            }
        }
        problems
    }

    /// Every role the cube lists may select every table the path crosses and
    /// the column it ends in.
    fn role_problems(
        &self,
        cube: &Cube,
        subject: &str,
        resolved: &MetricPath<'a>,
        problems: &mut Vec<String>,
    ) {
        'roles: for permission in &cube.permissions {
            let role = permission.role.as_str();
            for hop in &resolved.hops {
                if self.table_ctx_by_name(&hop.entry.table, role).is_none() {
                    problems.push(format!(
                        "{subject}: role '{role}' has no select permission on {}",
                        table_name(hop.info)
                    ));
                    continue 'roles;
                }
            }
            // The cube's own table: the load already proved the permission.
            let Some(ctx) = self.table_ctx_by_name(&resolved.entry.table, role) else {
                continue;
            };
            if !ctx.column_raw_allowed(&resolved.column.name) {
                problems.push(format!(
                    "{subject}: role '{role}' cannot select {}.{}",
                    table_name(resolved.info),
                    resolved.column.name
                ));
            }
        }
    }

    /// A measure's filter names columns that exist, that every listed role may
    /// select, and compiles.
    fn filter_problems(
        &self,
        cube: &Cube,
        subject: &str,
        filter: &Json,
        problems: &mut Vec<String>,
    ) {
        let Some(ctx) = self.metric_table(&cube.table) else {
            return;
        };
        let mut names = Vec::new();
        filter_columns(filter, &mut names);
        let mut missing = false;
        for name in names {
            let Some(column) = ctx.column_db_name_for_filter(&name, true) else {
                missing = true;
                problems.push(format!(
                    "{subject}: {} has no column '{name}'",
                    table_name(ctx.info)
                ));
                continue;
            };
            for permission in &cube.permissions {
                let role = permission.role.as_str();
                let Some(role_ctx) = self.table_ctx_by_name(&cube.table, role) else {
                    continue;
                };
                if !role_ctx.column_raw_allowed(&column) {
                    problems.push(format!(
                        "{subject}: role '{role}' cannot select {}.{column}",
                        table_name(ctx.info)
                    ));
                }
            }
        }
        if missing {
            return;
        }
        // The filter is planned on every request; an operator or an operand
        // that cannot be planned is refused here instead of there.
        if let Err(error) = self.parse_bool_exp(filter, &ctx, &no_session(), true, CUBES_PATH) {
            problems.push(format!("{subject}: filter is not valid: {}", error.message));
        }
    }
}

/// `cube '<c>' <kind> '<m>'`, the subject of a message about one member.
fn member_subject(cube: &Cube, kind: MemberKind, member: &str) -> String {
    format!("cube '{}' {} '{member}'", cube.name, kind.as_str())
}

/// A session that carries nothing, for compiling a declaration no caller is
/// part of. A measure's filter reads no session variable; the load refused one
/// that would.
fn no_session() -> Session {
    Session {
        role: String::new(),
        vars: HashMap::new(),
        backend_request: false,
    }
}

/// Whether the function can be taken over a column of this type.
fn measure_type_problem(aggregate: Option<Aggregate>, path: &str, pg_type: &str) -> Option<String> {
    match aggregate? {
        aggregate @ (Aggregate::Sum | Aggregate::Avg) if !is_numeric(pg_type) => Some(format!(
            "{} needs a numeric column; '{path}' is {pg_type}",
            aggregate.as_str()
        )),
        Aggregate::Min | Aggregate::Max if !is_orderable(pg_type) => Some(format!(
            "min and max need an orderable column; '{path}' is {pg_type}"
        )),
        Aggregate::CountDistinct if cannot_be_grouped(pg_type) => {
            Some(format!("'{path}' is {pg_type}, which cannot be grouped"))
        }
        _ => None,
    }
}

/// The column names a measure filter compares, in the order written. The load
/// already refused relationships and `_exists`, so every key that is not a
/// logical operator is a column.
fn filter_columns(filter: &Json, out: &mut Vec<String>) {
    let Json::Object(fields) = filter else {
        return;
    };
    for (key, value) in fields {
        match key.as_str() {
            "_and" | "$and" | "_or" | "$or" => match value {
                Json::Array(items) => items.iter().for_each(|item| filter_columns(item, out)),
                other => filter_columns(other, out),
            },
            "_not" | "$not" => filter_columns(value, out),
            _ => {
                if !out.contains(key) {
                    out.push(key.clone());
                }
            }
        }
    }
}

/// Every rule about cubes that needs an introspected catalog, for one
/// deployment.
///
/// A cube whose source has no catalog here is skipped, and so is one whose
/// table the catalog does not have: a tracked table that does not exist is
/// reported by the check that owns it, and repeating it per member would bury
/// the cube problems in noise.
pub fn validate_metric_catalog(
    metadata: &Metadata,
    catalogs: &HashMap<String, Catalog>,
) -> Vec<PlanError> {
    let mut errors = Vec::new();
    // One planner per source, however many cubes it has.
    for source in &metadata.sources {
        let cubes: Vec<&Cube> = metadata
            .cubes
            .iter()
            .filter(|cube| {
                donat_metadata::cube_table(metadata, cube)
                    .is_some_and(|(tracking, _)| std::ptr::eq(tracking, source))
            })
            .collect();
        let Some(catalog) = catalogs.get(&source.name) else {
            continue;
        };
        if cubes.is_empty() {
            continue;
        }
        let planner = Planner::for_source(metadata, source, catalog);
        for cube in cubes {
            if planner.catalog_table(&cube.table).is_none() {
                continue;
            }
            errors.extend(
                planner
                    .cube_problems(cube)
                    .into_iter()
                    .map(|message| PlanError::validation(CUBES_PATH, message)),
            );
        }
    }
    // In declaration order, whichever source a cube is in.
    let position = |error: &PlanError| {
        metadata
            .cubes
            .iter()
            .position(|cube| error.message.starts_with(&format!("cube '{}' ", cube.name)))
    };
    errors.sort_by_key(position);
    errors
}

// ---------------------------------------------------------------------
// The request
// ---------------------------------------------------------------------

/// The rows a request gets when it names no limit.
pub const DEFAULT_ROW_LIMIT: u64 = 1_000;
/// The most rows any request gets.
pub const MAX_ROW_LIMIT: u64 = 10_000;
/// The response key of the root a metric is planned into.
pub const METRIC_ROOT: &str = "metric";

/// Every grain a time dimension may be asked for at, in the order a refusal
/// lists them.
pub const TIME_GRAINS: [TimeGrain; 7] = [
    TimeGrain::Year,
    TimeGrain::Quarter,
    TimeGrain::Month,
    TimeGrain::Week,
    TimeGrain::Day,
    TimeGrain::Hour,
    TimeGrain::Minute,
];

/// The grain a request spells `text`, if it is one.
pub fn parse_time_grain(text: &str) -> Option<TimeGrain> {
    TIME_GRAINS.into_iter().find(|grain| grain.as_str() == text)
}

/// A structured metric request: what to compute over one cube.
///
/// It is built by a parser from a tool's arguments, never deserialized from a
/// client. Every field but the cube and one measure may be left empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricRequest {
    pub cube: String,
    pub measures: Vec<String>,
    /// Dimensions to group by. A time dimension's name is allowed here, and is
    /// then its raw wall-clock value rather than a bucket.
    pub dimensions: Vec<String>,
    pub time_dimension: Option<MetricTimeDimension>,
    pub filters: Vec<MetricFilter>,
    pub order_by: Vec<MetricOrderBy>,
    /// `None` is [`DEFAULT_ROW_LIMIT`]; anything is capped at
    /// [`MAX_ROW_LIMIT`].
    pub limit: Option<u64>,
    pub offset: Option<u64>,
}

/// A time dimension at a grain, optionally within a range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricTimeDimension {
    pub dimension: String,
    pub granularity: TimeGrain,
    /// Start inclusive, end exclusive, both read in the dimension's zone.
    pub date_range: Option<(String, String)>,
}

/// One filter on a dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricFilter {
    pub dimension: String,
    pub operator: FilterOperator,
    pub value: Option<FilterValue>,
}

/// What a filter compares with: one value, or the list `in` and `not_in` take.
/// A value arrives as text and is typed against the dimension before it is
/// planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOperator {
    Eq,
    Neq,
    In,
    NotIn,
    Gt,
    Gte,
    Lt,
    Lte,
    Contains,
    StartsWith,
    IsNull,
    IsNotNull,
}

impl FilterOperator {
    /// Every operator, in the order a refusal lists them.
    pub const ALL: [FilterOperator; 12] = [
        FilterOperator::Eq,
        FilterOperator::Neq,
        FilterOperator::In,
        FilterOperator::NotIn,
        FilterOperator::Gt,
        FilterOperator::Gte,
        FilterOperator::Lt,
        FilterOperator::Lte,
        FilterOperator::Contains,
        FilterOperator::StartsWith,
        FilterOperator::IsNull,
        FilterOperator::IsNotNull,
    ];

    /// The word a request spells the operator with.
    pub fn as_str(self) -> &'static str {
        match self {
            FilterOperator::Eq => "eq",
            FilterOperator::Neq => "neq",
            FilterOperator::In => "in",
            FilterOperator::NotIn => "not_in",
            FilterOperator::Gt => "gt",
            FilterOperator::Gte => "gte",
            FilterOperator::Lt => "lt",
            FilterOperator::Lte => "lte",
            FilterOperator::Contains => "contains",
            FilterOperator::StartsWith => "starts_with",
            FilterOperator::IsNull => "is_null",
            FilterOperator::IsNotNull => "is_not_null",
        }
    }

    /// The operator a request spells `text`, if it is one.
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|operator| operator.as_str() == text)
    }
}

/// One entry of a request's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricOrderBy {
    /// A measure, dimension or time dimension the request selects.
    pub member: String,
    pub direction: SortDirection,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    /// The word a request spells the direction with.
    pub fn as_str(self) -> &'static str {
        match self {
            SortDirection::Asc => "asc",
            SortDirection::Desc => "desc",
        }
    }

    /// The direction a request spells `text`, if it is one. Case matters:
    /// `ASC` is not a direction.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "asc" => Some(SortDirection::Asc),
            "desc" => Some(SortDirection::Desc),
            _ => None,
        }
    }
}

/// The types of a cube's members, computed from the catalog, in declaration
/// order: what an agent is shown, since a cube declares none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CubeTypes {
    /// The type each measure's result has.
    pub measures: Vec<String>,
    /// The type of each dimension's column.
    pub dimensions: Vec<String>,
    /// The type of each time dimension's column.
    pub time_dimensions: Vec<String>,
}

/// The type an aggregate's result has, given its column's.
fn measure_result_type(aggregate: Aggregate, column_type: Option<&str>) -> String {
    let column_type = column_type.unwrap_or("int8");
    match aggregate {
        Aggregate::Count | Aggregate::CountDistinct => "int8",
        Aggregate::Sum => match column_type {
            "int2" | "int4" => "int8",
            "int8" | "numeric" => "numeric",
            other => other,
        },
        Aggregate::Avg => match column_type {
            "float4" | "float8" => "float8",
            _ => "numeric",
        },
        Aggregate::Min | Aggregate::Max => column_type,
    }
    .to_string()
}

fn metric_function(aggregate: Aggregate) -> MetricFunction {
    match aggregate {
        Aggregate::Count => MetricFunction::Count,
        Aggregate::CountDistinct => MetricFunction::CountDistinct,
        Aggregate::Sum => MetricFunction::Sum,
        Aggregate::Avg => MetricFunction::Avg,
        Aggregate::Min => MetricFunction::Min,
        Aggregate::Max => MetricFunction::Max,
    }
}

/// What a filter value on a dimension has to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Integer {
        min: i64,
        max: i64,
    },
    /// A decimal, written out; for a floating-point column also one the
    /// column can hold, since the database would refuse an overflow in words
    /// of its own.
    Number {
        float: Option<FloatWidth>,
    },
    Boolean,
    Uuid,
    Date,
    Timestamp,
    /// The text as written; the database casts it to the column's type.
    Text,
}

/// The width of a floating-point column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FloatWidth {
    Single,
    Double,
}

impl ValueKind {
    /// The kind a value compared with a column of this type must be. A time
    /// dimension is always compared as a wall-clock timestamp.
    fn of(pg_type: &str, wall_clock: bool) -> Self {
        if wall_clock {
            return ValueKind::Timestamp;
        }
        match pg_type {
            "int2" => ValueKind::Integer {
                min: i16::MIN.into(),
                max: i16::MAX.into(),
            },
            "int4" => ValueKind::Integer {
                min: i32::MIN.into(),
                max: i32::MAX.into(),
            },
            "int8" => ValueKind::Integer {
                min: i64::MIN,
                max: i64::MAX,
            },
            "numeric" => ValueKind::Number { float: None },
            "float4" => ValueKind::Number {
                float: Some(FloatWidth::Single),
            },
            "float8" => ValueKind::Number {
                float: Some(FloatWidth::Double),
            },
            "bool" => ValueKind::Boolean,
            "uuid" => ValueKind::Uuid,
            "date" => ValueKind::Date,
            "timestamp" => ValueKind::Timestamp,
            _ => ValueKind::Text,
        }
    }

    /// The word a refusal names the kind with.
    fn as_str(self) -> &'static str {
        match self {
            ValueKind::Integer { .. } => "integer",
            ValueKind::Number { .. } => "number",
            ValueKind::Boolean => "boolean",
            ValueKind::Uuid => "uuid",
            ValueKind::Date => "date",
            ValueKind::Timestamp => "timestamp",
            ValueKind::Text => "text",
        }
    }

    /// The typed literal for `text`, or `None` when it is not one of this
    /// kind. Everything but an integer and a boolean stays text and is cast by
    /// the database, so a decimal is never rounded through a float.
    fn scalar(self, text: &str) -> Option<Scalar> {
        let json = match self {
            ValueKind::Integer { min, max } => {
                let digits = text.strip_prefix('-').unwrap_or(text);
                if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    return None;
                }
                let value: i64 = text.parse().ok()?;
                if value < min || value > max {
                    return None;
                }
                Json::from(value)
            }
            ValueKind::Number { float } => {
                let digits = text.strip_prefix('-').unwrap_or(text);
                let (whole, fraction) = match digits.split_once('.') {
                    Some((whole, fraction)) => (whole, Some(fraction)),
                    None => (digits, None),
                };
                let all_digits =
                    |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
                if !all_digits(whole) || !fraction.is_none_or(all_digits) {
                    return None;
                }
                // A decimal Rust reads as infinite at the column's width is
                // one the database would refuse as out of range.
                let finite = match float {
                    None => true,
                    Some(FloatWidth::Single) => text.parse::<f32>().is_ok_and(f32::is_finite),
                    Some(FloatWidth::Double) => text.parse::<f64>().is_ok_and(f64::is_finite),
                };
                if !finite {
                    return None;
                }
                Json::from(text)
            }
            ValueKind::Boolean => match text {
                "true" => Json::Bool(true),
                "false" => Json::Bool(false),
                _ => return None,
            },
            ValueKind::Uuid => {
                let bytes = text.as_bytes();
                let shaped = bytes.len() == 36
                    && bytes.iter().enumerate().all(|(index, byte)| match index {
                        8 | 13 | 18 | 23 => *byte == b'-',
                        _ => byte.is_ascii_hexdigit(),
                    });
                if !shaped {
                    return None;
                }
                Json::from(text)
            }
            ValueKind::Date => {
                if !is_date(text) {
                    return None;
                }
                Json::from(text)
            }
            ValueKind::Timestamp => {
                if !is_wall_clock(text) {
                    return None;
                }
                Json::from(text)
            }
            ValueKind::Text => Json::from(text),
        };
        Some(Scalar::Json(json))
    }
}

/// The character types: a literal cast to one of them cannot fail.
fn is_text(pg_type: &str) -> bool {
    matches!(pg_type, "text" | "varchar" | "bpchar" | "citext")
}

/// `YYYY-MM-DD`, and a day that month has.
fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 4 | 7) || byte.is_ascii_digit())
    {
        return false;
    }
    let number = |range: std::ops::Range<usize>| text[range].parse::<u32>().unwrap_or(0);
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    // There is no year 0 in the calendar Postgres reads a date in.
    if year == 0 {
        return false;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM:SS`, with no offset: a wall-clock time is
/// read in the zone its dimension declares.
fn is_wall_clock(text: &str) -> bool {
    let Some((date, time)) = text.split_once('T') else {
        return is_date(text);
    };
    let bytes = time.as_bytes();
    if !is_date(date)
        || bytes.len() != 8
        || bytes[2] != b':'
        || bytes[5] != b':'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| matches!(index, 2 | 5) || byte.is_ascii_digit())
    {
        return false;
    }
    let number = |range: std::ops::Range<usize>| time[range].parse::<u32>().unwrap_or(99);
    number(0..2) < 24 && number(3..5) < 60 && number(6..8) < 60
}

/// A value as a literal `LIKE` pattern: `\`, `%` and `_` stand for themselves.
/// Postgres's default `LIKE` escape is `\`, and a string literal keeps its
/// backslashes as written.
fn escape_like(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// What a dimension name in a request reads: a column path, its type, and for
/// a time dimension the wall-clock reading of it.
struct DimensionValue<'c> {
    path: &'c str,
    pg_type: String,
    wall_clock: Option<WallClock>,
}

/// One projected value, by what it is rather than where it is: the same
/// column asked for by a measure and by a dimension is projected once.
#[derive(PartialEq)]
enum ValueKey {
    Column {
        path: String,
        wall_clock: Option<WallClock>,
    },
    /// The filter of the measure of this name.
    Condition(String),
}

/// The plan being assembled for one request.
struct MetricPlan<'p, 'a> {
    planner: &'p Planner<'a>,
    cube: &'p Cube,
    session: &'p Session,
    keys: Vec<ValueKey>,
    values: Vec<MetricValue>,
}

impl<'a> Planner<'a> {
    /// The one answer for a cube that does not exist, that the caller's role
    /// may not query, or that cannot be planned for it: it names what was
    /// asked for and nothing that exists.
    fn cube_not_found(name: &str) -> PlanError {
        PlanError::new("$", "not-found", format!("Cube '{name}' not found."))
    }

    /// The wall-clock reading of a time dimension's column.
    fn wall_clock(dimension: &TimeDimension, pg_type: &str) -> Result<WallClock, String> {
        match (pg_type, &dimension.time_zone) {
            ("date", _) => Ok(WallClock::Date),
            ("timestamp", _) => Ok(WallClock::Timestamp),
            ("timestamptz", Some(zone)) => Ok(WallClock::TimestampTz { zone: zone.clone() }),
            _ => Err(format!(
                "time dimension '{}' cannot be read as a time",
                dimension.name
            )),
        }
    }

    /// What a dimension name reads. A declared dimension wins over a time
    /// dimension of the same name; the load refuses the same name twice, so
    /// there is never a choice to make.
    fn dimension_value<'c>(
        &self,
        cube: &'c Cube,
        name: &str,
    ) -> Result<DimensionValue<'c>, String> {
        if let Some(dimension) = cube.dimension(name) {
            let resolved = self.metric_path(&cube.table, &dimension.column)?;
            return Ok(DimensionValue {
                path: &dimension.column,
                pg_type: resolved.column.pg_type.clone(),
                wall_clock: None,
            });
        }
        let Some(dimension) = cube.time_dimension(name) else {
            return Err(format!(
                "Unknown dimension '{name}' in cube '{}'",
                cube.name
            ));
        };
        let resolved = self.metric_path(&cube.table, &dimension.column)?;
        let pg_type = resolved.column.pg_type.clone();
        let wall_clock = Self::wall_clock(dimension, &pg_type)?;
        Ok(DimensionValue {
            path: &dimension.column,
            pg_type,
            wall_clock: Some(wall_clock),
        })
    }

    /// One request filter as a comparison on the projected value in `slot`.
    ///
    /// The value is typed against the dimension before anything is planned:
    /// what reaches the statement is a literal of the column's type, and a
    /// pattern in which `%`, `_` and `\` are the characters themselves.
    fn filter_comparison(
        &self,
        cube: &Cube,
        filter: &MetricFilter,
        slot: usize,
    ) -> Result<BoolExp, String> {
        let dimension = &filter.dimension;
        let value = self.dimension_value(cube, dimension)?;
        let operator = filter.operator;
        let op = operator.as_str();
        let compare = |pg_type: &str, op: CompareOp| BoolExp::Compare {
            column: MetricQuery::slot(slot),
            pg_type: pg_type.to_string(),
            op,
        };
        let kind = ValueKind::of(&value.pg_type, value.wall_clock.is_some());
        // A wall-clock value is compared as the timestamp it was projected as.
        let literal_type = if value.wall_clock.is_some() {
            "timestamp"
        } else {
            value.pg_type.as_str()
        };
        // An enum's labels are in the catalog, so a value that is none of them
        // is refused here, in this sentence, and not by the database in its.
        let labels = (kind == ValueKind::Text)
            .then(|| self.catalog.enums.get(&value.pg_type))
            .flatten();
        let typed = |text: &str| {
            let invalid = |word: &str| {
                format!("Filter value '{text}' for dimension '{dimension}' is not a valid {word}")
            };
            if labels.is_some_and(|labels| !labels.iter().any(|label| label == text)) {
                return Err(invalid(&value.pg_type));
            }
            kind.scalar(text).ok_or_else(|| invalid(kind.as_str()))
        };
        let one = || match &filter.value {
            None => Err(format!("'{op}' filter requires a value")),
            Some(FilterValue::Many(_)) => {
                Err(format!("'{op}' filter requires a scalar value, not a list"))
            }
            Some(FilterValue::One(text)) => Ok(text.as_str()),
        };
        let many = || -> Result<Vec<Scalar>, String> {
            let items: Vec<&str> = match &filter.value {
                Some(FilterValue::Many(items)) => items.iter().map(String::as_str).collect(),
                Some(FilterValue::One(text)) => vec![text.as_str()],
                None => Vec::new(),
            };
            if items.is_empty() {
                return Err(format!("'{op}' filter requires a value"));
            }
            items.into_iter().map(&typed).collect()
        };
        let pattern = |prefix: &str| -> Result<BoolExp, String> {
            let text = one()?;
            if !is_text(&value.pg_type) || value.wall_clock.is_some() {
                return Err(format!(
                    "'{op}' filter requires a text dimension; '{dimension}' is {}",
                    value.pg_type
                ));
            }
            Ok(compare(
                "text",
                CompareOp::Like(Scalar::Json(Json::from(format!(
                    "{prefix}{}%",
                    escape_like(text)
                )))),
            ))
        };
        Ok(match operator {
            // A value given with `is_null` is ignored.
            FilterOperator::IsNull => compare(literal_type, CompareOp::IsNull(true)),
            FilterOperator::IsNotNull => compare(literal_type, CompareOp::IsNull(false)),
            FilterOperator::Eq => compare(literal_type, CompareOp::Eq(typed(one()?)?)),
            FilterOperator::Neq => compare(literal_type, CompareOp::Neq(typed(one()?)?)),
            FilterOperator::Gt => compare(literal_type, CompareOp::Gt(typed(one()?)?)),
            FilterOperator::Gte => compare(literal_type, CompareOp::Gte(typed(one()?)?)),
            FilterOperator::Lt => compare(literal_type, CompareOp::Lt(typed(one()?)?)),
            FilterOperator::Lte => compare(literal_type, CompareOp::Lte(typed(one()?)?)),
            FilterOperator::In => compare(literal_type, CompareOp::In(many()?)),
            FilterOperator::NotIn => compare(literal_type, CompareOp::Nin(many()?)),
            FilterOperator::Contains => pattern("%")?,
            FilterOperator::StartsWith => pattern("")?,
        })
    }

    /// The sentence a request is refused with when the database refused its
    /// statement as a data exception (SQLSTATE class 22) or a domain's check
    /// (23514), and a filter value of the request is one the database was
    /// left to cast: a value for a column of a type this planner does not
    /// parse — `interval`, `inet`, `time`, `jsonb`, an enum whose labels the
    /// catalog could not name — is a literal of that type in the statement,
    /// and a literal that is not one fails the statement before a row is read.
    ///
    /// Which value failed is the one the database quotes in `message`, as its
    /// input-syntax errors do; failing that, the first such value. `None` when
    /// the request handed the database nothing to cast, and the failure is
    /// not about the request.
    pub fn metric_value_refusal(
        &self,
        cube: &Cube,
        request: &MetricRequest,
        message: &str,
    ) -> Option<String> {
        let mut cast: Vec<(&str, &str, String)> = Vec::new();
        for filter in &request.filters {
            if matches!(
                filter.operator,
                FilterOperator::IsNull
                    | FilterOperator::IsNotNull
                    | FilterOperator::Contains
                    | FilterOperator::StartsWith
            ) {
                continue;
            }
            let Ok(value) = self.dimension_value(cube, &filter.dimension) else {
                continue;
            };
            // A time, a number, a uuid or a boolean was parsed, a character
            // type takes any text, and an enum the catalog names was held to
            // its labels: none of those can fail as a literal.
            if value.wall_clock.is_some()
                || ValueKind::of(&value.pg_type, false) != ValueKind::Text
                || is_text(&value.pg_type)
                || self.catalog.enums.contains_key(&value.pg_type)
            {
                continue;
            }
            let texts: Vec<&str> = match &filter.value {
                Some(FilterValue::One(text)) => vec![text.as_str()],
                Some(FilterValue::Many(items)) => items.iter().map(String::as_str).collect(),
                None => Vec::new(),
            };
            for text in texts {
                cast.push((text, filter.dimension.as_str(), value.pg_type.clone()));
            }
        }
        let (text, dimension, pg_type) = cast
            .iter()
            .find(|(text, ..)| message.contains(&format!("\"{text}\"")))
            .or_else(|| cast.first())?;
        Some(format!(
            "Filter value '{text}' for dimension '{dimension}' is not a valid {pg_type}"
        ))
    }

    /// Hold a request to its cube: every name it uses is a member of the right
    /// kind, its order names what it selects, and every value it compares with
    /// is one the dimension's type can hold.
    ///
    /// The error is the sentence a caller is told. Nothing is planned and
    /// nothing is read from a table.
    pub fn validate_metric_request(
        &self,
        cube: &Cube,
        request: &MetricRequest,
    ) -> Result<(), String> {
        let name = &cube.name;
        for measure in &request.measures {
            if cube.measure(measure).is_none() {
                return Err(format!("Unknown measure '{measure}' in cube '{name}'"));
            }
        }
        for dimension in &request.dimensions {
            if cube.dimension(dimension).is_none() && cube.time_dimension(dimension).is_none() {
                return Err(format!("Unknown dimension '{dimension}' in cube '{name}'"));
            }
        }
        if let Some(time) = &request.time_dimension
            && cube.time_dimension(&time.dimension).is_none()
        {
            return Err(format!(
                "Unknown time dimension '{}' in cube '{name}'",
                time.dimension
            ));
        }
        for filter in &request.filters {
            if cube.dimension(&filter.dimension).is_none()
                && cube.time_dimension(&filter.dimension).is_none()
            {
                return Err(format!(
                    "Unknown filter dimension '{}' in cube '{name}'",
                    filter.dimension
                ));
            }
        }
        let selected: Vec<&str> = request
            .measures
            .iter()
            .chain(&request.dimensions)
            .map(String::as_str)
            .chain(
                request
                    .time_dimension
                    .iter()
                    .map(|time| time.dimension.as_str()),
            )
            .collect();
        let mut ordered: Vec<&str> = Vec::new();
        for item in &request.order_by {
            if !selected.contains(&item.member.as_str()) {
                return Err(format!(
                    "Cannot order by member '{}': member is not selected by the query",
                    item.member
                ));
            }
            if ordered.contains(&item.member.as_str()) {
                return Err(format!(
                    "Cannot order by member '{}' more than once",
                    item.member
                ));
            }
            ordered.push(&item.member);
        }
        // A name twice would be the same key twice in every row.
        for (key, names) in [
            ("measures", &request.measures),
            ("dimensions", &request.dimensions),
        ] {
            let repeated = names
                .iter()
                .enumerate()
                .any(|(index, name)| names[..index].contains(name));
            if repeated {
                return Err(format!("'{key}' must not contain duplicate entries"));
            }
        }
        for filter in &request.filters {
            self.filter_comparison(cube, filter, 0)?;
        }
        if let Some(time) = &request.time_dimension
            && let Some((start, end)) = &time.date_range
        {
            for bound in [start, end] {
                if !is_wall_clock(bound) {
                    return Err(format!(
                        "dateRange bound '{bound}' must be YYYY-MM-DD or YYYY-MM-DDTHH:MM:SS"
                    ));
                }
            }
        }
        Ok(())
    }

    /// The types of a cube's members, from this source's catalog.
    pub fn cube_types(&self, cube: &Cube) -> Result<CubeTypes, PlanError> {
        let column_type = |path: &str| -> Result<String, PlanError> {
            self.metric_path(&cube.table, path)
                .map(|resolved| resolved.column.pg_type.clone())
                .map_err(|message| PlanError::validation(CUBES_PATH, message))
        };
        let measure_type = |measure: &Measure| -> Result<String, PlanError> {
            let Some(aggregate) = measure.aggregate else {
                return Ok("numeric".to_string());
            };
            let column = measure.column.as_deref().map(column_type).transpose()?;
            Ok(measure_result_type(aggregate, column.as_deref()))
        };
        Ok(CubeTypes {
            measures: cube
                .measures
                .iter()
                .map(measure_type)
                .collect::<Result<_, _>>()?,
            dimensions: cube
                .dimensions
                .iter()
                .map(|dimension| column_type(&dimension.column))
                .collect::<Result<_, _>>()?,
            time_dimensions: cube
                .time_dimensions
                .iter()
                .map(|dimension| column_type(&dimension.column))
                .collect::<Result<_, _>>()?,
        })
    }

    /// Plan a metric request into one root, for the session's role.
    ///
    /// The cube must be in the role's view — admitted by `metrics.permissions`
    /// and listed by the cube itself — or the answer is the one an unknown
    /// cube gets. Every row bound in the plan is `permission_predicate`'s: for
    /// the cube's table, and for each table a relationship reaches. The select
    /// permission's `limit` is not applied, for the reason it is not applied
    /// to `<table>_aggregate`: it bounds rows a client sees, not computations
    /// over them.
    pub fn plan_metric(
        &self,
        request: &MetricRequest,
        session: &Session,
    ) -> Result<RootField, PlanError> {
        if !self.is_postgres_source() {
            return Err(PlanError::validation(
                CUBES_PATH,
                "cubes are served from Postgres sources only",
            ));
        }
        let not_found = || Self::cube_not_found(&request.cube);
        let cube = donat_metadata::cubes_in_view(self.metadata(), &session.role)
            .into_iter()
            .find(|cube| cube.name == request.cube)
            .ok_or_else(not_found)?;
        // A cube is in one source. A planner for another that tracks a table
        // of the same name must not answer for it.
        let in_this_source = donat_metadata::cube_table(self.metadata(), cube)
            .zip(self.entry_for(&cube.table))
            .is_some_and(|((_, declared), tracked)| std::ptr::eq(declared, tracked));
        if !in_this_source {
            return Err(not_found());
        }
        // Defence in depth: the deploy-time proof already guarantees the role
        // a context on the cube's table in this source.
        let ctx = self
            .table_ctx_by_name(&cube.table, &session.role)
            .ok_or_else(not_found)?;
        self.validate_metric_request(cube, request)
            .map_err(|message| PlanError::validation("$", message))?;

        let predicate = self.permission_predicate(&ctx, session, "$")?;
        let mut plan = MetricPlan {
            planner: self,
            cube,
            session,
            keys: Vec::new(),
            values: Vec::new(),
        };

        // Outputs, in the reference's order: the time dimension, the
        // dimensions, the measures. A name is found at its first position.
        let mut groups = Vec::new();
        let mut positions: Vec<(&str, usize)> = Vec::new();
        if let Some(time) = &request.time_dimension {
            let value = plan.dimension(&time.dimension)?;
            positions.push((&time.dimension, groups.len()));
            groups.push(MetricGroup {
                alias: format!("{}__{}", time.dimension, time.granularity.as_str()),
                value: value.slot,
                bucket: Some(time.granularity),
                pg_type: "timestamp".to_string(),
            });
        }
        for name in &request.dimensions {
            let value = plan.dimension(name)?;
            positions.push((name, groups.len()));
            groups.push(MetricGroup {
                alias: name.clone(),
                value: value.slot,
                bucket: None,
                pg_type: value.pg_type,
            });
        }
        let mut measures = Vec::new();
        for name in &request.measures {
            let measure = cube.measure(name).ok_or_else(not_found)?;
            positions.push((name, groups.len() + measures.len()));
            measures.push(plan.measure(measure)?);
        }
        let position = |member: &str| {
            positions
                .iter()
                .find(|(name, _)| *name == member)
                .map(|(_, position)| *position)
        };

        // What the request filters by, over projected values.
        let mut conditions = Vec::new();
        if let Some(time) = &request.time_dimension
            && let Some((start, end)) = &time.date_range
        {
            let value = plan.dimension(&time.dimension)?;
            let bound = |text: &str, op: fn(Scalar) -> CompareOp| BoolExp::Compare {
                column: MetricQuery::slot(value.slot),
                pg_type: "timestamp".to_string(),
                op: op(Scalar::Json(Json::from(text))),
            };
            // Half-open: the start is in, the end is out.
            conditions.push(bound(start, CompareOp::Gte));
            conditions.push(bound(end, CompareOp::Lt));
        }
        for filter in &request.filters {
            let value = plan.dimension(&filter.dimension)?;
            conditions.push(
                self.filter_comparison(cube, filter, value.slot)
                    .map_err(|message| PlanError::validation("$", message))?,
            );
        }
        let row_filter = match conditions.len() {
            0 => None,
            1 => conditions.pop(),
            _ => Some(BoolExp::And(conditions)),
        };

        // The order asked for — or, with none, the first time dimension — and
        // then every remaining group, ascending, so that a tie is never left
        // to the database and a page is the same page twice.
        //
        // Nulls sort last in both directions, for every key. A measure is
        // null for a group it has no value for — a filtered sum over no
        // matching row, a ratio over zero — and Postgres's default puts nulls
        // first when descending: a top-N by such a measure would be the empty
        // groups, with the real maximum cut off behind `truncated`. The
        // tie-break still decides among them: the grouped outputs are the
        // statement's `GROUP BY`, so no two rows agree on all of them, null
        // or not, and the order is total.
        let ordered = |output: usize, direction: OrderDirection| MetricOrder {
            output,
            direction,
            nulls: NullsOrder::Last,
        };
        let mut order_by: Vec<MetricOrder> = Vec::new();
        for item in &request.order_by {
            let output = position(&item.member).ok_or_else(not_found)?;
            order_by.push(ordered(
                output,
                match item.direction {
                    SortDirection::Asc => OrderDirection::Asc,
                    SortDirection::Desc => OrderDirection::Desc,
                },
            ));
        }
        for output in 0..groups.len() {
            if !order_by.iter().any(|order| order.output == output) {
                order_by.push(ordered(output, OrderDirection::Asc));
            }
        }

        Ok(RootField::Metric {
            alias: METRIC_ROOT.to_string(),
            query: MetricQuery {
                table: Table {
                    schema: ctx.info.schema.clone(),
                    name: ctx.info.name.clone(),
                },
                predicate,
                values: plan.values,
                row_filter,
                groups,
                measures,
                order_by,
                limit: request
                    .limit
                    .unwrap_or(DEFAULT_ROW_LIMIT)
                    .min(MAX_ROW_LIMIT),
                offset: request.offset.unwrap_or(0),
            },
        })
    }
}

/// A projected value's slot and type.
struct Projected {
    slot: usize,
    pg_type: String,
}

impl MetricPlan<'_, '_> {
    fn not_found(&self) -> PlanError {
        Planner::cube_not_found(&self.cube.name)
    }

    /// The slot of a value, projecting it if nothing has asked for it yet.
    fn slot(
        &mut self,
        key: ValueKey,
        value: impl FnOnce() -> Result<MetricValue, PlanError>,
    ) -> Result<usize, PlanError> {
        if let Some(slot) = self.keys.iter().position(|existing| *existing == key) {
            return Ok(slot);
        }
        let value = value()?;
        self.keys.push(key);
        self.values.push(value);
        Ok(self.values.len() - 1)
    }

    /// The value a dimension name reads: a declared dimension's column, or a
    /// time dimension's wall-clock value.
    fn dimension(&mut self, name: &str) -> Result<Projected, PlanError> {
        let value = self
            .planner
            .dimension_value(self.cube, name)
            .map_err(|_| self.not_found())?;
        let pg_type = if value.wall_clock.is_some() {
            "timestamp".to_string()
        } else {
            value.pg_type
        };
        let slot = self.column(value.path, value.wall_clock)?.slot;
        Ok(Projected { slot, pg_type })
    }

    /// A column path as a projected value, under the session's role: each
    /// table a relationship reaches is read under that table's own
    /// `permission_predicate`, and a column only some of an inherited role's
    /// parents grant is guarded by those parents' filters.
    fn column(
        &mut self,
        path: &str,
        wall_clock: Option<WallClock>,
    ) -> Result<Projected, PlanError> {
        let planner = self.planner;
        let session = self.session;
        let role = session.role.as_str();
        let resolved = planner
            .metric_path(&self.cube.table, path)
            .map_err(|_| self.not_found())?;
        let pg_type = resolved.column.pg_type.clone();
        let key = ValueKey::Column {
            path: path.to_string(),
            wall_clock: wall_clock.clone(),
        };
        let not_found = self.not_found();
        let slot = self.slot(key, || {
            let mut hops = Vec::new();
            for hop in &resolved.hops {
                let ctx = planner
                    .table_ctx_by_name(&hop.entry.table, role)
                    .ok_or_else(|| not_found.clone())?;
                hops.push(MetricHop {
                    table: Table {
                        schema: hop.info.schema.clone(),
                        name: hop.info.name.clone(),
                    },
                    join: hop.join.clone(),
                    predicate: planner.permission_predicate(&ctx, session, "$")?,
                });
            }
            // The table the column is on: the last hop's, or the cube's own.
            let ctx = planner
                .table_ctx_by_name(&resolved.entry.table, role)
                .ok_or_else(|| not_found.clone())?;
            let column = resolved.column.name.clone();
            // The deploy-time proof again, at the last moment it can be made.
            if !ctx.column_raw_allowed(&column) {
                return Err(not_found.clone());
            }
            let guard = planner.inherited_column_guard(&ctx, &column, session, "$")?;
            Ok(if hops.is_empty() {
                MetricValue::Column {
                    column,
                    pg_type: resolved.column.pg_type.clone(),
                    guard,
                    wall_clock,
                }
            } else {
                MetricValue::Related {
                    hops,
                    column,
                    pg_type: resolved.column.pg_type.clone(),
                    guard,
                    wall_clock,
                }
            })
        })?;
        Ok(Projected { slot, pg_type })
    }

    /// A measure's filter as a per-row boolean. Under an inherited role a row
    /// on which a filtered column is not visible does not satisfy the filter.
    fn condition(&mut self, measure: &Measure, filter: &Json) -> Result<usize, PlanError> {
        let planner = self.planner;
        let session = self.session;
        let cube = self.cube;
        let not_found = self.not_found();
        self.slot(ValueKey::Condition(measure.name.clone()), || {
            let unbound = planner
                .metric_table(&cube.table)
                .ok_or_else(|| not_found.clone())?;
            let ctx = planner
                .table_ctx_by_name(&cube.table, &session.role)
                .ok_or_else(|| not_found.clone())?;
            let mut names = Vec::new();
            filter_columns(filter, &mut names);
            let mut conjuncts = Vec::new();
            for name in names {
                let column = unbound
                    .column_db_name_for_filter(&name, true)
                    .filter(|column| ctx.column_raw_allowed(column))
                    .ok_or_else(|| not_found.clone())?;
                conjuncts.extend(planner.inherited_column_guard(&ctx, &column, session, "$")?);
            }
            conjuncts.push(planner.parse_bool_exp(filter, &unbound, session, true, "$")?);
            Ok(MetricValue::Condition(match conjuncts.len() {
                1 => conjuncts.remove(0),
                _ => BoolExp::And(conjuncts),
            }))
        })
    }

    fn measure(&mut self, measure: &Measure) -> Result<MetricMeasure, PlanError> {
        let alias = measure.name.clone();
        if let Some(ratio) = &measure.ratio {
            let cube = self.cube;
            let mut part = |name: &str| -> Result<Box<MetricMeasure>, PlanError> {
                let measure = cube.measure(name).ok_or_else(|| self.not_found())?;
                // The load refused a ratio of a ratio; a cycle cannot be here.
                if measure.ratio.is_some() {
                    return Err(self.not_found());
                }
                self.measure(measure).map(Box::new)
            };
            return Ok(MetricMeasure::Ratio {
                numerator: part(&ratio.numerator)?,
                denominator: part(&ratio.denominator)?,
                alias,
            });
        }
        let aggregate = measure.aggregate.ok_or_else(|| self.not_found())?;
        let input = match &measure.column {
            Some(path) => Some(self.column(path, None)?),
            None => None,
        };
        let filter = match &measure.filter {
            Some(filter) => Some(self.condition(measure, filter)?),
            None => None,
        };
        Ok(MetricMeasure::Aggregate {
            alias,
            function: metric_function(aggregate),
            pg_type: measure_result_type(
                aggregate,
                input.as_ref().map(|input| input.pg_type.as_str()),
            ),
            input: input.map(|input| input.slot),
            filter,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use donat_catalog_types::{ForeignKey, RelationKind};
    use serde_json::json;

    use super::*;

    fn col(name: &str, pg_type: &str) -> ColumnInfo {
        ColumnInfo {
            name: name.to_string(),
            pg_type: pg_type.to_string(),
            pg_typmod: -1,
            native_type: None,
            nullable: true,
            has_default: false,
        }
    }

    fn table(name: &str, columns: Vec<ColumnInfo>, foreign_keys: Vec<ForeignKey>) -> TableInfo {
        TableInfo {
            schema: "public".into(),
            name: name.into(),
            relation_kind: RelationKind::Table,
            columns,
            primary_key: vec!["id".into()],
            unique_keys: vec![],
            foreign_keys,
        }
    }

    fn fk(column: &str, table: &str) -> ForeignKey {
        ForeignKey {
            constraint_name: format!("{column}_fkey"),
            column_mapping: BTreeMap::from([(column.to_string(), "id".to_string())]),
            referenced_schema: "public".into(),
            referenced_table: table.into(),
        }
    }

    /// Sales in a region, a region in a country; a sale also has a document.
    fn catalogs() -> HashMap<String, Catalog> {
        let mut tables = BTreeMap::new();
        for info in [
            table(
                "sale",
                vec![
                    col("id", "int4"),
                    col("customer_id", "text"),
                    col("region_id", "int4"),
                    col("status", "text"),
                    col("amount", "numeric"),
                    col("quantity", "int4"),
                    col("weight", "float4"),
                    col("paid", "bool"),
                    col("sold_at", "timestamptz"),
                    col("booked_at", "timestamp"),
                    col("sold_on", "date"),
                    col("receipt", "json"),
                    col("tags", "_text"),
                    col("payload", "bytea"),
                    col("reference", "uuid"),
                    col("tenant_id", "uuid"),
                    col("mood", "mood"),
                    col("shade", "shade"),
                    col("address", "inet"),
                    col("ratio", "float8"),
                ],
                vec![fk("region_id", "region")],
            ),
            table(
                "region",
                vec![
                    col("id", "int4"),
                    col("name", "text"),
                    col("code", "text"),
                    col("country_id", "int4"),
                    col("tenant_id", "uuid"),
                ],
                vec![fk("country_id", "country")],
            ),
            table(
                "country",
                vec![
                    col("id", "int4"),
                    col("name", "text"),
                    col("tenant_id", "uuid"),
                ],
                vec![],
            ),
            table(
                "tenant",
                vec![col("id", "uuid"), col("status", "text")],
                vec![],
            ),
            table(
                "iam_grant",
                vec![
                    col("id", "int4"),
                    col("tenant_id", "uuid"),
                    col("user_id", "text"),
                    col("action", "text"),
                ],
                vec![],
            ),
        ] {
            tables.insert(format!("public.{}", info.name), info);
        }
        HashMap::from([(
            "default".to_string(),
            Catalog {
                // `shade` is an enum too, of a name two schemas use, so the
                // catalog does not say which labels it has.
                enums: BTreeMap::from([(
                    "mood".to_string(),
                    vec!["sad".to_string(), "ok".to_string(), "happy".to_string()],
                )]),
                tables,
                functions: BTreeMap::new(),
            },
        )])
    }

    fn select(role: &str, columns: Json, filter: Json) -> Json {
        json!({
            "role": role,
            "permission": { "columns": columns, "filter": filter, "allow_aggregations": true }
        })
    }

    /// `manager` reads everything. `customer` reads their own sales and a
    /// region's id and name. `analyst` reads three columns of every sale.
    /// `member` is `customer` and `analyst` together.
    fn metadata(cubes: Json) -> Metadata {
        metadata_with(cubes, json!({}))
    }

    /// The same deployment with more top-level sections: `tenancy`, `iam`.
    fn metadata_with(cubes: Json, sections: Json) -> Metadata {
        let mut metadata = json!({
            "version": 3,
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {},
                "tables": [
                    {
                        "table": { "schema": "public", "name": "sale" },
                        "object_relationships": [
                            { "name": "region", "using": { "foreign_key_constraint_on": "region_id" } }
                        ],
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                            select("customer", json!("*"), json!({ "customer_id": { "_eq": "X-Donat-User-Id" } })),
                            select("analyst", json!(["id", "status", "amount"]), json!({ "status": { "_eq": "delivered" } })),
                        ]
                    },
                    {
                        "table": { "schema": "public", "name": "region" },
                        "object_relationships": [
                            { "name": "country", "using": { "foreign_key_constraint_on": "country_id" } }
                        ],
                        "array_relationships": [
                            { "name": "sales", "using": { "foreign_key_constraint_on": {
                                "table": { "schema": "public", "name": "sale" }, "column": "region_id" } } }
                        ],
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                            select("customer", json!(["id", "name"]), json!({ "code": { "_neq": "hidden" } })),
                        ]
                    },
                    {
                        "table": { "schema": "public", "name": "country" },
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                        ]
                    },
                    {
                        "table": { "schema": "public", "name": "tenant" },
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                        ]
                    },
                    {
                        "table": { "schema": "public", "name": "iam_grant" },
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                        ]
                    }
                ]
            }],
            "inherited_roles": [
                { "role_name": "member", "role_set": ["customer", "analyst"] }
            ],
            "mcp": { "metrics": { "permissions": ["manager", "customer", "analyst", "member"] } },
            "cubes": cubes,
        });
        for (key, value) in sections.as_object().expect("sections are an object") {
            metadata[key] = value.clone();
        }
        serde_json::from_value(metadata).expect("fixture metadata")
    }

    /// A cube over `sale` with these members and roles.
    fn cube(members: Json, roles: &[(&str, &str)]) -> Json {
        let mut cube = json!({
            "name": "sales",
            "table": { "schema": "public", "name": "sale" },
            "measures": [{ "name": "sale_count", "aggregate": "count" }],
            "permissions": roles
                .iter()
                .map(|(role, rows)| json!({ "role": role, "rows": rows }))
                .collect::<Vec<_>>(),
        });
        for (key, value) in members.as_object().expect("members are an object") {
            if key == "measures" {
                cube["measures"]
                    .as_array_mut()
                    .unwrap()
                    .extend(value.as_array().unwrap().iter().cloned());
            } else {
                cube[key] = value.clone();
            }
        }
        json!([cube])
    }

    fn problems(members: Json, roles: &[(&str, &str)]) -> Vec<String> {
        validate_metric_catalog(&metadata(cube(members, roles)), &catalogs())
            .into_iter()
            .map(|error| {
                assert_eq!(error.path, "cubes");
                assert_eq!(error.code, "validation-failed");
                error.message
            })
            .collect()
    }

    const MANAGER: &[(&str, &str)] = &[("manager", "shared")];

    #[test]
    fn a_cube_every_role_can_read_has_no_problem() {
        let members = json!({
            "measures": [
                { "name": "revenue", "aggregate": "sum", "column": "amount" },
                { "name": "customers", "aggregate": "count_distinct", "column": "customer_id" },
                { "name": "regions", "aggregate": "count_distinct", "column": "region.name" },
                { "name": "first_sale", "aggregate": "min", "column": "sold_at" },
                { "name": "big", "aggregate": "count", "filter": { "quantity": { "_gt": 1 } } },
                { "name": "receipts", "aggregate": "count", "column": "receipt" },
            ],
            "dimensions": [
                { "name": "status", "column": "status" },
                { "name": "paid", "column": "paid" },
                { "name": "country", "column": "region.country.name" },
                { "name": "booked", "column": "booked_at" },
            ],
            "time_dimensions": [
                { "name": "sold_at", "column": "sold_at", "time_zone": "UTC" },
                { "name": "booked_at", "column": "booked_at" },
                { "name": "sold_on", "column": "sold_on" },
            ],
        });
        assert_eq!(problems(members, MANAGER), Vec::<String>::new());
    }

    #[test]
    fn a_missing_column_or_relationship_is_named() {
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "state", "column": "state" }] }),
                MANAGER
            ),
            ["cube 'sales' dimension 'state': public.sale has no column 'state'"]
        );
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "area", "column": "region.area" }] }),
                MANAGER
            ),
            ["cube 'sales' dimension 'area': public.region has no column 'area'"]
        );
        // The first relationship was checked at load; a later one is checked
        // here, where the table it starts from is known.
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "zone", "column": "region.zone.name" }] }),
                MANAGER
            ),
            [
                "cube 'sales' dimension 'zone': 'zone' is not an object relationship of public.region"
            ]
        );
        // An array relationship would multiply rows.
        assert_eq!(
            problems(
                json!({ "measures": [{ "name": "m", "aggregate": "count", "column": "region.sales.id" }] }),
                MANAGER
            ),
            ["cube 'sales' measure 'm': 'sales' is not an object relationship of public.region"]
        );
    }

    #[test]
    fn a_relationship_into_an_untracked_table_is_refused() {
        let mut metadata = metadata(cube(
            json!({ "dimensions": [{ "name": "country", "column": "region.country.name" }] }),
            MANAGER,
        ));
        metadata.sources[0]
            .tables
            .retain(|entry| entry.table.name() != "country");
        let messages: Vec<String> = validate_metric_catalog(&metadata, &catalogs())
            .into_iter()
            .map(|error| error.message)
            .collect();
        assert_eq!(
            messages,
            [
                "cube 'sales' dimension 'country': 'country' leads to public.country, which is not tracked"
            ]
        );
    }

    #[test]
    fn an_aggregate_is_held_to_its_column_type() {
        let measure = |aggregate: &str, column: &str| {
            problems(
                json!({ "measures": [{ "name": "m", "aggregate": aggregate, "column": column }] }),
                MANAGER,
            )
        };
        assert_eq!(
            measure("sum", "status"),
            ["cube 'sales' measure 'm': sum needs a numeric column; 'status' is text"]
        );
        assert_eq!(
            measure("avg", "region.name"),
            ["cube 'sales' measure 'm': avg needs a numeric column; 'region.name' is text"]
        );
        assert_eq!(
            measure("min", "paid"),
            ["cube 'sales' measure 'm': min and max need an orderable column; 'paid' is bool"]
        );
        assert_eq!(
            measure("max", "receipt"),
            ["cube 'sales' measure 'm': min and max need an orderable column; 'receipt' is json"]
        );
        assert_eq!(
            measure("count_distinct", "tags"),
            ["cube 'sales' measure 'm': 'tags' is _text, which cannot be grouped"]
        );
        for (aggregate, column) in [
            ("sum", "weight"),
            ("avg", "quantity"),
            ("min", "status"),
            ("max", "sold_on"),
            ("count_distinct", "paid"),
            ("count", "payload"),
        ] {
            assert_eq!(measure(aggregate, column), Vec::<String>::new());
        }
    }

    #[test]
    fn a_dimension_must_be_groupable() {
        for (column, pg_type) in [("receipt", "json"), ("tags", "_text"), ("payload", "bytea")] {
            assert_eq!(
                problems(
                    json!({ "dimensions": [{ "name": "d", "column": column }] }),
                    MANAGER
                ),
                [format!(
                    "cube 'sales' dimension 'd': '{column}' is {pg_type}, which cannot be grouped"
                )]
            );
        }
    }

    #[test]
    fn a_plain_dimension_over_a_timestamptz_is_refused() {
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "sold", "column": "sold_at" }] }),
                MANAGER
            ),
            [
                "cube 'sales' dimension 'sold': 'sold_at' is timestamptz; declare it as a time dimension, with the time_zone its values are read in"
            ]
        );
    }

    #[test]
    fn a_time_dimension_is_a_time_with_a_zone_only_where_one_is_read() {
        let time = |column: &str, zone: Option<&str>| {
            let mut dimension = json!({ "name": "t", "column": column });
            if let Some(zone) = zone {
                dimension["time_zone"] = json!(zone);
            }
            problems(json!({ "time_dimensions": [dimension] }), MANAGER)
        };
        assert_eq!(
            time("status", None),
            [
                "cube 'sales' time dimension 't': 'status' is text; a time dimension is a date, timestamp or timestamptz column"
            ]
        );
        assert_eq!(
            time("sold_at", None),
            [
                "cube 'sales' time dimension 't': a timestamptz column needs time_zone, the zone its days and months are counted in"
            ]
        );
        assert_eq!(
            time("sold_on", Some("UTC")),
            [
                "cube 'sales' time dimension 't': time_zone applies only to a timestamptz column; 'sold_on' is date"
            ]
        );
        assert_eq!(
            time("booked_at", Some("Europe/Berlin")),
            [
                "cube 'sales' time dimension 't': time_zone applies only to a timestamptz column; 'booked_at' is timestamp"
            ]
        );
    }

    #[test]
    fn a_role_must_select_every_column_a_member_reads() {
        // Grouping by a hidden column enumerates it.
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "customer", "column": "customer_id" }] }),
                &[("manager", "shared"), ("analyst", "shared")]
            ),
            [
                "cube 'sales' dimension 'customer': role 'analyst' cannot select public.sale.customer_id"
            ]
        );
        // A measure over one, grouped to one row, returns it.
        assert_eq!(
            problems(
                json!({ "measures": [{ "name": "units", "aggregate": "sum", "column": "quantity" }] }),
                &[("analyst", "shared")]
            ),
            ["cube 'sales' measure 'units': role 'analyst' cannot select public.sale.quantity"]
        );
        assert_eq!(
            problems(
                json!({ "time_dimensions": [{ "name": "sold_on", "column": "sold_on" }] }),
                &[("analyst", "shared")]
            ),
            [
                "cube 'sales' time dimension 'sold_on': role 'analyst' cannot select public.sale.sold_on"
            ]
        );
        // A column of a related table.
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "code", "column": "region.code" }] }),
                &[("manager", "shared"), ("customer", "own")]
            ),
            ["cube 'sales' dimension 'code': role 'customer' cannot select public.region.code"]
        );
    }

    #[test]
    fn a_role_must_select_every_table_a_path_crosses() {
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "region", "column": "region.name" }] }),
                &[("analyst", "shared")]
            ),
            [
                "cube 'sales' dimension 'region': role 'analyst' has no select permission on public.region"
            ]
        );
        // The second hop: `customer` reads regions and no country.
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "country", "column": "region.country.name" }] }),
                &[("customer", "own")]
            ),
            [
                "cube 'sales' dimension 'country': role 'customer' has no select permission on public.country"
            ]
        );
    }

    #[test]
    fn a_measure_filter_is_held_to_the_same_rule() {
        // A filter on a hidden column counts the rows above a threshold.
        assert_eq!(
            problems(
                json!({ "measures": [
                    { "name": "big", "aggregate": "count", "filter": { "quantity": { "_gt": 1 } } }
                ] }),
                &[("manager", "shared"), ("analyst", "shared")]
            ),
            ["cube 'sales' measure 'big': role 'analyst' cannot select public.sale.quantity"]
        );
        assert_eq!(
            problems(
                json!({ "measures": [
                    { "name": "big", "aggregate": "count", "filter": { "_or": [
                        { "status": { "_eq": "placed" } },
                        { "_not": { "amount_paid": { "_gt": 1 } } }
                    ] } }
                ] }),
                MANAGER
            ),
            ["cube 'sales' measure 'big': public.sale has no column 'amount_paid'"]
        );
        // An operator the planner does not know is refused at deploy time,
        // not on the first request.
        let said = problems(
            json!({ "measures": [
                { "name": "big", "aggregate": "count", "filter": { "quantity": { "_bigger": 1 } } }
            ] }),
            MANAGER,
        );
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].starts_with("cube 'sales' measure 'big': filter is not valid: "),
            "{said:?}"
        );
    }

    #[test]
    fn an_inherited_role_selects_what_any_parent_grants() {
        // `member` is `customer` and `analyst`: `customer` grants every column
        // of a sale, so the column is selectable, under a cell guard.
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "customer", "column": "customer_id" }] }),
                &[("member", "shared")]
            ),
            Vec::<String>::new()
        );
        // Neither parent reads a region's code.
        assert_eq!(
            problems(
                json!({ "dimensions": [{ "name": "code", "column": "region.code" }] }),
                &[("member", "shared")]
            ),
            ["cube 'sales' dimension 'code': role 'member' cannot select public.region.code"]
        );
    }

    #[test]
    fn every_problem_is_reported_not_only_the_first() {
        let said = problems(
            json!({
                "measures": [{ "name": "total", "aggregate": "sum", "column": "status" }],
                "dimensions": [{ "name": "state", "column": "state" }],
                "time_dimensions": [{ "name": "sold_at", "column": "sold_at" }],
            }),
            MANAGER,
        );
        assert_eq!(
            said,
            [
                "cube 'sales' measure 'total': sum needs a numeric column; 'status' is text",
                "cube 'sales' dimension 'state': public.sale has no column 'state'",
                "cube 'sales' time dimension 'sold_at': a timestamptz column needs time_zone, the zone its days and months are counted in",
            ]
        );
    }

    #[test]
    fn a_cube_without_a_catalog_or_a_table_is_left_to_the_check_that_owns_it() {
        let metadata = metadata(cube(
            json!({ "dimensions": [{ "name": "state", "column": "state" }] }),
            MANAGER,
        ));
        assert!(validate_metric_catalog(&metadata, &HashMap::new()).is_empty());
        let mut without_sale = catalogs();
        without_sale
            .get_mut("default")
            .unwrap()
            .tables
            .remove("public.sale");
        assert!(validate_metric_catalog(&metadata, &without_sale).is_empty());
    }

    // ------------------------------------------------------------ requests

    /// A cube over `sale` with a member of every kind, for the three roles.
    fn sales() -> Json {
        json!([{
            "name": "sales",
            "table": { "schema": "public", "name": "sale" },
            "measures": [
                { "name": "revenue", "aggregate": "sum", "column": "amount" },
                { "name": "units", "aggregate": "sum", "column": "quantity" },
                { "name": "sale_count", "aggregate": "count" },
                { "name": "customers", "aggregate": "count_distinct", "column": "customer_id" },
                { "name": "big_sales", "aggregate": "count", "filter": { "quantity": { "_gt": 1 } } },
                { "name": "average_sale", "ratio": { "numerator": "revenue", "denominator": "sale_count" } },
                { "name": "mean_units", "aggregate": "avg", "column": "quantity" },
                { "name": "heaviest", "aggregate": "max", "column": "weight" },
                { "name": "total_weight", "aggregate": "sum", "column": "weight" },
                { "name": "first_sale", "aggregate": "min", "column": "sold_on" },
                { "name": "regions", "aggregate": "count_distinct", "column": "region.name" }
            ],
            "dimensions": [
                { "name": "status", "column": "status" },
                { "name": "region", "column": "region.name" },
                { "name": "region_code", "column": "region.code" },
                { "name": "country", "column": "region.country.name" },
                { "name": "paid", "column": "paid" },
                { "name": "quantity", "column": "quantity" },
                { "name": "amount", "column": "amount" },
                { "name": "booked", "column": "booked_at" },
                { "name": "day", "column": "sold_on" },
                { "name": "reference", "column": "reference" }
            ],
            "time_dimensions": [
                { "name": "sold_at", "column": "sold_at", "time_zone": "America/New_York" },
                { "name": "sold_at_utc", "column": "sold_at", "time_zone": "UTC" },
                { "name": "sold_on", "column": "sold_on" },
                { "name": "booked_at", "column": "booked_at" }
            ],
            "permissions": [
                { "role": "manager", "rows": "shared" },
                { "role": "customer", "rows": "own" },
                { "role": "member", "rows": "shared" }
            ]
        }])
    }

    fn session(role: &str, vars: &[(&str, &str)]) -> Session {
        Session {
            role: role.to_string(),
            vars: vars
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            backend_request: false,
        }
    }

    fn manager() -> Session {
        session("manager", &[])
    }

    fn customer() -> Session {
        session("customer", &[("x-donat-user-id", "c1")])
    }

    /// A request for these measures of `sales`.
    fn request(measures: &[&str]) -> MetricRequest {
        MetricRequest {
            cube: "sales".to_string(),
            measures: measures.iter().map(|name| name.to_string()).collect(),
            ..MetricRequest::default()
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn at(dimension: &str, granularity: TimeGrain) -> Option<MetricTimeDimension> {
        Some(MetricTimeDimension {
            dimension: dimension.to_string(),
            granularity,
            date_range: None,
        })
    }

    fn filter(dimension: &str, operator: FilterOperator, value: Option<&str>) -> MetricFilter {
        MetricFilter {
            dimension: dimension.to_string(),
            operator,
            value: value.map(|value| FilterValue::One(value.to_string())),
        }
    }

    fn order(member: &str, direction: SortDirection) -> MetricOrderBy {
        MetricOrderBy {
            member: member.to_string(),
            direction,
        }
    }

    fn plan_in(
        metadata: &Metadata,
        request: &MetricRequest,
        session: &Session,
    ) -> Result<MetricQuery, PlanError> {
        let catalogs = catalogs();
        let planner = Planner::for_source(metadata, &metadata.sources[0], &catalogs["default"]);
        match planner.plan_metric(request, session)? {
            RootField::Metric { alias, query } => {
                assert_eq!(alias, METRIC_ROOT);
                Ok(query)
            }
            other => panic!("expected a metric root, got {other:?}"),
        }
    }

    fn plan(request: &MetricRequest, session: &Session) -> Result<MetricQuery, PlanError> {
        plan_in(&metadata(sales()), request, session)
    }

    /// What `validate_metric_request` says about a request for `sales`.
    fn validate(request: &MetricRequest) -> Result<(), String> {
        let metadata = metadata(sales());
        let catalogs = catalogs();
        let planner = Planner::for_source(&metadata, &metadata.sources[0], &catalogs["default"]);
        planner.validate_metric_request(&metadata.cubes[0], request)
    }

    fn refused(request: &MetricRequest) -> String {
        validate(request).expect_err("the request must be refused")
    }

    /// The comparison a filter on `sales` plans to.
    fn comparison(filter: MetricFilter) -> Result<(String, CompareOp), String> {
        let metadata = metadata(sales());
        let catalogs = catalogs();
        let planner = Planner::for_source(&metadata, &metadata.sources[0], &catalogs["default"]);
        match planner.filter_comparison(&metadata.cubes[0], &filter, 3)? {
            BoolExp::Compare {
                column,
                pg_type,
                op,
            } => {
                assert_eq!(column, "v3");
                Ok((pg_type, op))
            }
            other => panic!("a filter is one comparison, got {other:?}"),
        }
    }

    fn literal(op: &CompareOp) -> Json {
        match op {
            CompareOp::Eq(value)
            | CompareOp::Neq(value)
            | CompareOp::Gt(value)
            | CompareOp::Gte(value)
            | CompareOp::Lt(value)
            | CompareOp::Lte(value)
            | CompareOp::Like(value) => value.as_json().clone(),
            CompareOp::In(values) | CompareOp::Nin(values) => {
                Json::Array(values.iter().map(|value| value.as_json().clone()).collect())
            }
            other => panic!("no literal in {other:?}"),
        }
    }

    fn orders(query: &MetricQuery) -> Vec<(usize, OrderDirection, NullsOrder)> {
        query
            .order_by
            .iter()
            .map(|order| (order.output, order.direction, order.nulls))
            .collect()
    }

    const ASC: (OrderDirection, NullsOrder) = (OrderDirection::Asc, NullsOrder::Last);
    // A group whose measure is null — a filtered sum over no matching row, a
    // ratio over zero — is not the largest: it sorts last in both directions.
    const DESC: (OrderDirection, NullsOrder) = (OrderDirection::Desc, NullsOrder::Last);

    #[test]
    fn the_request_vocabulary_is_spelled_one_way() {
        let spelled: Vec<&str> = FilterOperator::ALL
            .iter()
            .map(|operator| operator.as_str())
            .collect();
        assert_eq!(
            spelled,
            [
                "eq",
                "neq",
                "in",
                "not_in",
                "gt",
                "gte",
                "lt",
                "lte",
                "contains",
                "starts_with",
                "is_null",
                "is_not_null"
            ]
        );
        for operator in FilterOperator::ALL {
            assert_eq!(FilterOperator::parse(operator.as_str()), Some(operator));
        }
        assert_eq!(FilterOperator::parse("like"), None);
        assert_eq!(FilterOperator::parse("EQ"), None);

        let grains: Vec<&str> = TIME_GRAINS.iter().map(|grain| grain.as_str()).collect();
        assert_eq!(
            grains,
            ["year", "quarter", "month", "week", "day", "hour", "minute"]
        );
        assert_eq!(parse_time_grain("quarter"), Some(TimeGrain::Quarter));
        assert_eq!(parse_time_grain("second"), None);

        assert_eq!(SortDirection::parse("asc"), Some(SortDirection::Asc));
        assert_eq!(SortDirection::parse("desc"), Some(SortDirection::Desc));
        // Case matters, as it does in the reference.
        assert_eq!(SortDirection::parse("ASC"), None);
    }

    #[test]
    fn validate_request_follows_the_reference_order() {
        // Each request breaks the rule named and at least one checked after
        // it; the first one checked is the one reported.
        let unknown_measure = MetricRequest {
            dimensions: names(&["ghost"]),
            ..request(&["revenue", "ghost"])
        };
        assert_eq!(
            refused(&unknown_measure),
            "Unknown measure 'ghost' in cube 'sales'"
        );
        // A dimension is not a measure.
        assert_eq!(
            refused(&request(&["status"])),
            "Unknown measure 'status' in cube 'sales'"
        );

        let unknown_dimension = MetricRequest {
            dimensions: names(&["status", "ghost"]),
            time_dimension: at("ghost", TimeGrain::Day),
            ..request(&["revenue"])
        };
        assert_eq!(
            refused(&unknown_dimension),
            "Unknown dimension 'ghost' in cube 'sales'"
        );
        assert_eq!(
            refused(&MetricRequest {
                dimensions: names(&["revenue"]),
                ..request(&["revenue"])
            }),
            "Unknown dimension 'revenue' in cube 'sales'"
        );

        let unknown_time = MetricRequest {
            time_dimension: at("ghost", TimeGrain::Day),
            filters: vec![filter("ghost", FilterOperator::IsNull, None)],
            ..request(&["revenue"])
        };
        assert_eq!(
            refused(&unknown_time),
            "Unknown time dimension 'ghost' in cube 'sales'"
        );
        // A plain dimension cannot be bucketed.
        assert_eq!(
            refused(&MetricRequest {
                time_dimension: at("status", TimeGrain::Day),
                ..request(&["revenue"])
            }),
            "Unknown time dimension 'status' in cube 'sales'"
        );

        let unknown_filter = MetricRequest {
            filters: vec![filter("ghost", FilterOperator::IsNull, None)],
            order_by: vec![order("status", SortDirection::Asc)],
            ..request(&["revenue"])
        };
        assert_eq!(
            refused(&unknown_filter),
            "Unknown filter dimension 'ghost' in cube 'sales'"
        );
        // A request can only filter by a declared dimension: not by a measure,
        // and so not by a column the cube does not name.
        assert_eq!(
            refused(&MetricRequest {
                filters: vec![filter("revenue", FilterOperator::Gt, Some("1"))],
                ..request(&["revenue"])
            }),
            "Unknown filter dimension 'revenue' in cube 'sales'"
        );

        let unselected = MetricRequest {
            order_by: vec![
                order("revenue", SortDirection::Desc),
                order("status", SortDirection::Asc),
                order("revenue", SortDirection::Asc),
            ],
            ..request(&["revenue"])
        };
        assert_eq!(
            refused(&unselected),
            "Cannot order by member 'status': member is not selected by the query"
        );

        let twice = MetricRequest {
            dimensions: names(&["status"]),
            order_by: vec![
                order("revenue", SortDirection::Desc),
                order("status", SortDirection::Asc),
                order("revenue", SortDirection::Asc),
            ],
            filters: vec![filter("status", FilterOperator::Eq, None)],
            ..request(&["revenue"])
        };
        assert_eq!(
            refused(&twice),
            "Cannot order by member 'revenue' more than once"
        );

        // The same name twice would be the same key twice in a row.
        assert_eq!(
            refused(&MetricRequest {
                filters: vec![filter("status", FilterOperator::Eq, None)],
                ..request(&["revenue", "units", "revenue"])
            }),
            "'measures' must not contain duplicate entries"
        );
        assert_eq!(
            refused(&MetricRequest {
                dimensions: names(&["status", "status"]),
                ..request(&["revenue"])
            }),
            "'dimensions' must not contain duplicate entries"
        );

        // Values come last.
        assert_eq!(
            refused(&MetricRequest {
                filters: vec![filter("status", FilterOperator::Eq, None)],
                ..request(&["revenue"])
            }),
            "'eq' filter requires a value"
        );

        // A time dimension's name among the dimensions is its raw value, a
        // filter may name one, and an order may name whatever is selected —
        // the time dimension included.
        let accepted = MetricRequest {
            dimensions: names(&["status", "sold_on"]),
            time_dimension: at("sold_at", TimeGrain::Month),
            filters: vec![
                filter("region", FilterOperator::Eq, Some("North")),
                filter("sold_at_utc", FilterOperator::Gte, Some("2024-01-01")),
            ],
            order_by: vec![
                order("sold_at", SortDirection::Desc),
                order("revenue", SortDirection::Desc),
                order("sold_on", SortDirection::Asc),
            ],
            ..request(&["revenue", "average_sale"])
        };
        assert_eq!(validate(&accepted), Ok(()));
    }

    #[test]
    fn filter_values_are_typed_by_dimension() {
        let typed = |dimension: &str, operator: FilterOperator, value: &str| {
            comparison(filter(dimension, operator, Some(value)))
                .map(|(pg_type, op)| (pg_type, literal(&op)))
        };
        let invalid = |dimension: &str, value: &str, kind: &str| {
            assert_eq!(
                typed(dimension, FilterOperator::Eq, value),
                Err(format!(
                    "Filter value '{value}' for dimension '{dimension}' is not a valid {kind}"
                )),
            );
        };

        // An integer is a number in the statement, in range for its column.
        assert_eq!(
            typed("quantity", FilterOperator::Gt, "2"),
            Ok(("int4".to_string(), json!(2)))
        );
        assert_eq!(
            typed("quantity", FilterOperator::Eq, "-3"),
            Ok(("int4".to_string(), json!(-3)))
        );
        for value in ["2.5", "two", "", "+2", " 2", "2147483648", "1e3", "2;--"] {
            invalid("quantity", value, "integer");
        }

        // A decimal stays the text it was, so nothing rounds it through a
        // float; the database casts the literal.
        assert_eq!(
            typed("amount", FilterOperator::Gte, "12.50"),
            Ok(("numeric".to_string(), json!("12.50")))
        );
        assert_eq!(
            typed("amount", FilterOperator::Lt, "-100"),
            Ok(("numeric".to_string(), json!("-100")))
        );
        for value in ["abc", "1e3", "1.", ".5", "1.2.3", "NaN", "12,50"] {
            invalid("amount", value, "number");
        }

        assert_eq!(
            typed("paid", FilterOperator::Eq, "true"),
            Ok(("bool".to_string(), json!(true)))
        );
        assert_eq!(
            typed("paid", FilterOperator::Neq, "false"),
            Ok(("bool".to_string(), json!(false)))
        );
        for value in ["yes", "TRUE", "1"] {
            invalid("paid", value, "boolean");
        }

        assert_eq!(
            typed(
                "reference",
                FilterOperator::Eq,
                "7b0a5c8e-0000-4000-8000-000000000001"
            ),
            Ok((
                "uuid".to_string(),
                json!("7b0a5c8e-0000-4000-8000-000000000001")
            ))
        );
        for value in ["7b0a5c8e", "7b0a5c8e-0000-4000-8000-00000000000g"] {
            invalid("reference", value, "uuid");
        }

        assert_eq!(
            typed("day", FilterOperator::Lte, "2024-02-29"),
            Ok(("date".to_string(), json!("2024-02-29")))
        );
        for value in [
            "2024-02-30",
            "2023-02-29",
            "2024-13-01",
            "2024-1-5",
            "yesterday",
        ] {
            invalid("day", value, "date");
        }

        // A `timestamp` column, as a plain dimension.
        assert_eq!(
            typed("booked", FilterOperator::Gte, "2024-01-15T10:00:00"),
            Ok(("timestamp".to_string(), json!("2024-01-15T10:00:00")))
        );
        // A time dimension is compared as the wall-clock timestamp it was
        // projected as, whatever its column is — and takes no offset, because
        // it is read in the zone the dimension declares.
        for dimension in ["sold_at", "sold_on", "booked_at"] {
            assert_eq!(
                typed(dimension, FilterOperator::Lt, "2024-02-01"),
                Ok(("timestamp".to_string(), json!("2024-02-01")))
            );
            for value in [
                "2024-01-15 10:00:00",
                "2024-01-15T10:00:00Z",
                "2024-01-15T10:00:00+02:00",
                "2024-01-15T24:00:00",
                "2024-01-15T10:00",
            ] {
                invalid(dimension, value, "timestamp");
            }
        }

        // Anything else is the text as written, cast by the database.
        assert_eq!(
            typed("status", FilterOperator::Eq, "x' OR '1'='1"),
            Ok(("text".to_string(), json!("x' OR '1'='1")))
        );

        // `in` and `not_in` type every value.
        let list = |dimension: &str, operator: FilterOperator, values: &[&str]| {
            comparison(MetricFilter {
                dimension: dimension.to_string(),
                operator,
                value: Some(FilterValue::Many(names(values))),
            })
        };
        let (pg_type, op) = list("status", FilterOperator::In, &["delivered", "placed"]).unwrap();
        assert!(matches!(op, CompareOp::In(_)), "{op:?}");
        assert_eq!(
            (pg_type.as_str(), literal(&op)),
            ("text", json!(["delivered", "placed"]))
        );
        let (pg_type, op) = list("quantity", FilterOperator::NotIn, &["1", "2"]).unwrap();
        assert!(matches!(op, CompareOp::Nin(_)), "{op:?}");
        assert_eq!((pg_type.as_str(), literal(&op)), ("int4", json!([1, 2])));
        assert_eq!(
            list("quantity", FilterOperator::In, &["1", "many"]).unwrap_err(),
            "Filter value 'many' for dimension 'quantity' is not a valid integer"
        );
        assert_eq!(
            list("status", FilterOperator::In, &[]).unwrap_err(),
            "'in' filter requires a value"
        );
        assert_eq!(
            comparison(filter("status", FilterOperator::NotIn, None)).unwrap_err(),
            "'not_in' filter requires a value"
        );

        // A scalar operator needs exactly one value.
        for operator in [
            FilterOperator::Eq,
            FilterOperator::Neq,
            FilterOperator::Gt,
            FilterOperator::Gte,
            FilterOperator::Lt,
            FilterOperator::Lte,
            FilterOperator::Contains,
            FilterOperator::StartsWith,
        ] {
            assert_eq!(
                comparison(filter("status", operator, None)).unwrap_err(),
                format!("'{}' filter requires a value", operator.as_str())
            );
        }
        assert_eq!(
            list("status", FilterOperator::Eq, &["a", "b"]).unwrap_err(),
            "'eq' filter requires a scalar value, not a list"
        );

        // `is_null` takes none, and ignores one it is given.
        for value in [None, Some("anything")] {
            let (_, op) = comparison(filter("region", FilterOperator::IsNull, value)).unwrap();
            assert!(matches!(op, CompareOp::IsNull(true)), "{op:?}");
            let (_, op) = comparison(filter("region", FilterOperator::IsNotNull, value)).unwrap();
            assert!(matches!(op, CompareOp::IsNull(false)), "{op:?}");
        }
    }

    /// `sales()` with a dimension over each column whose filter values the
    /// database, not this planner, has the last word on.
    fn sales_with_cast_dimensions() -> Metadata {
        let mut cubes = sales();
        let dimensions = cubes[0]["dimensions"]
            .as_array_mut()
            .expect("the cube has dimensions");
        for (name, column) in [
            ("mood", "mood"),
            ("shade", "shade"),
            ("address", "address"),
            ("weight", "weight"),
            ("ratio", "ratio"),
        ] {
            dimensions.push(json!({ "name": name, "column": column }));
        }
        metadata(cubes)
    }

    #[test]
    fn a_value_is_refused_before_the_database_would_refuse_it() {
        let metadata = sales_with_cast_dimensions();
        let catalogs = catalogs();
        let planner = Planner::for_source(&metadata, &metadata.sources[0], &catalogs["default"]);
        let typed = |dimension: &str, value: &str| {
            planner
                .filter_comparison(
                    &metadata.cubes[0],
                    &filter(dimension, FilterOperator::Eq, Some(value)),
                    0,
                )
                .map(|_| ())
        };
        let invalid = |dimension: &str, value: &str, kind: &str| {
            Err(format!(
                "Filter value '{value}' for dimension '{dimension}' is not a valid {kind}"
            ))
        };
        // There is no year 0: Postgres would refuse the literal.
        assert_eq!(
            typed("day", "0000-01-01"),
            invalid("day", "0000-01-01", "date")
        );
        assert_eq!(typed("day", "0001-01-01"), Ok(()));
        for dimension in ["sold_on", "sold_at"] {
            for value in ["0000-12-31", "0000-12-31T23:00:00"] {
                assert_eq!(
                    typed(dimension, value),
                    invalid(dimension, value, "timestamp")
                );
            }
        }
        // An enum's labels are the catalog's to name.
        assert_eq!(typed("mood", "happy"), Ok(()));
        assert_eq!(typed("mood", "Happy"), invalid("mood", "Happy", "mood"));
        let many = planner.filter_comparison(
            &metadata.cubes[0],
            &MetricFilter {
                dimension: "mood".to_string(),
                operator: FilterOperator::In,
                value: Some(FilterValue::Many(names(&["ok", "elated"]))),
            },
            0,
        );
        assert_eq!(many.map(|_| ()), invalid("mood", "elated", "mood"));
        // A float holds what its width holds; `numeric` holds any decimal.
        let huge = format!("1{}", "0".repeat(400));
        assert_eq!(typed("ratio", &huge), invalid("ratio", &huge, "number"));
        assert_eq!(typed("ratio", &"9".repeat(300)), Ok(()));
        let past_f32 = format!("1{}", "0".repeat(39));
        assert_eq!(
            typed("weight", &past_f32),
            invalid("weight", &past_f32, "number")
        );
        assert_eq!(typed("weight", "3.5"), Ok(()));
        assert_eq!(typed("amount", &huge), Ok(()));
        // What this planner does not parse it hands on as text.
        assert_eq!(typed("address", "not an address"), Ok(()));
        assert_eq!(typed("shade", "anything"), Ok(()));
    }

    #[test]
    fn a_value_the_database_refused_is_named_in_the_typed_sentence() {
        let metadata = sales_with_cast_dimensions();
        let catalogs = catalogs();
        let planner = Planner::for_source(&metadata, &metadata.sources[0], &catalogs["default"]);
        let cube = &metadata.cubes[0];
        let asking = |filters: Vec<MetricFilter>| MetricRequest {
            filters,
            ..request(&["revenue"])
        };
        let address = |value: &str| filter("address", FilterOperator::Eq, Some(value));
        // The value the database quotes is the one named.
        let request = asking(vec![
            address("10.0.0.1"),
            filter("shade", FilterOperator::Eq, Some("teal")),
            filter("status", FilterOperator::Eq, Some("placed")),
        ]);
        assert_eq!(
            planner.metric_value_refusal(
                cube,
                &request,
                "invalid input value for enum shade: \"teal\""
            ),
            Some("Filter value 'teal' for dimension 'shade' is not a valid shade".to_string())
        );
        // A message that quotes none of them names the first one cast.
        assert_eq!(
            planner.metric_value_refusal(cube, &request, "value for domain violates check"),
            Some("Filter value '10.0.0.1' for dimension 'address' is not a valid inet".to_string())
        );
        // A list is several values, each of them cast.
        let listed = asking(vec![MetricFilter {
            dimension: "address".to_string(),
            operator: FilterOperator::NotIn,
            value: Some(FilterValue::Many(names(&["10.0.0.1", "nope"]))),
        }]);
        assert_eq!(
            planner.metric_value_refusal(
                cube,
                &listed,
                "invalid input syntax for type inet: \"nope\""
            ),
            Some("Filter value 'nope' for dimension 'address' is not a valid inet".to_string())
        );
        // Nothing handed over to cast: the failure is not the request's.
        for filters in [
            vec![],
            vec![filter("status", FilterOperator::Eq, Some("placed"))],
            vec![filter("mood", FilterOperator::Eq, Some("ok"))],
            vec![filter("sold_on", FilterOperator::Gte, Some("2024-01-01"))],
            vec![filter("address", FilterOperator::IsNull, Some("anything"))],
        ] {
            assert_eq!(
                planner.metric_value_refusal(cube, &asking(filters), "timestamp out of range"),
                None
            );
        }
    }

    #[test]
    fn contains_escapes_like_wildcards() {
        // The value is a literal: `%`, `_` and `\` are the characters, and the
        // only wildcards in the pattern are the ones the operator adds.
        let (pg_type, op) =
            comparison(filter("status", FilterOperator::Contains, Some(r"50%_\"))).unwrap();
        assert!(matches!(op, CompareOp::Like(_)), "{op:?}");
        assert_eq!(
            (pg_type.as_str(), literal(&op)),
            ("text", json!(r"%50\%\_\\%"))
        );

        let (_, op) = comparison(filter("status", FilterOperator::Contains, Some("%"))).unwrap();
        assert_eq!(literal(&op), json!(r"%\%%"));

        let (_, op) =
            comparison(filter("region", FilterOperator::StartsWith, Some("a_b"))).unwrap();
        assert!(matches!(op, CompareOp::Like(_)), "{op:?}");
        assert_eq!(literal(&op), json!(r"a\_b%"));

        // Only text can be matched against a pattern.
        assert_eq!(
            comparison(filter("quantity", FilterOperator::Contains, Some("1"))).unwrap_err(),
            "'contains' filter requires a text dimension; 'quantity' is int4"
        );
        assert_eq!(
            comparison(filter("sold_at", FilterOperator::StartsWith, Some("2024"))).unwrap_err(),
            "'starts_with' filter requires a text dimension; 'sold_at' is timestamptz"
        );
    }

    #[test]
    fn date_range_is_half_open_on_wall_clock() {
        let ranged = |start: &str, end: &str| MetricRequest {
            time_dimension: Some(MetricTimeDimension {
                dimension: "sold_at".to_string(),
                granularity: TimeGrain::Day,
                date_range: Some((start.to_string(), end.to_string())),
            }),
            filters: vec![filter("status", FilterOperator::Eq, Some("delivered"))],
            ..request(&["revenue"])
        };
        let query = plan(&ranged("2024-02-01", "2024-02-10T12:00:00"), &manager()).unwrap();

        // The bucket and the range are over the same projected value: the
        // column read as wall-clock time in the zone the cube declares.
        assert_eq!(query.groups[0].alias, "sold_at__day");
        assert_eq!(query.groups[0].bucket, Some(TimeGrain::Day));
        assert_eq!(query.groups[0].pg_type, "timestamp");
        let slot = query.groups[0].value;
        match &query.values[slot] {
            MetricValue::Column {
                column,
                pg_type,
                wall_clock,
                guard,
            } => {
                assert_eq!(
                    (column.as_str(), pg_type.as_str()),
                    ("sold_at", "timestamptz")
                );
                assert_eq!(
                    wall_clock,
                    &Some(WallClock::TimestampTz {
                        zone: "America/New_York".to_string()
                    })
                );
                assert!(guard.is_none());
            }
            other => panic!("expected a column, got {other:?}"),
        }

        // Start inclusive, end exclusive, then the request's own filters.
        let Some(BoolExp::And(conditions)) = &query.row_filter else {
            panic!("expected three conditions, got {:?}", query.row_filter);
        };
        assert_eq!(conditions.len(), 3);
        let bound = |condition: &BoolExp| match condition {
            BoolExp::Compare {
                column,
                pg_type,
                op,
            } => (column.clone(), pg_type.clone(), op.clone()),
            other => panic!("expected a comparison, got {other:?}"),
        };
        let (column, pg_type, op) = bound(&conditions[0]);
        assert_eq!(
            (column, pg_type.as_str()),
            (MetricQuery::slot(slot), "timestamp")
        );
        assert!(matches!(op, CompareOp::Gte(_)), "{op:?}");
        assert_eq!(literal(&op), json!("2024-02-01"));
        let (column, pg_type, op) = bound(&conditions[1]);
        assert_eq!(
            (column, pg_type.as_str()),
            (MetricQuery::slot(slot), "timestamp")
        );
        assert!(matches!(op, CompareOp::Lt(_)), "{op:?}");
        assert_eq!(literal(&op), json!("2024-02-10T12:00:00"));

        // A bound is a date or a wall-clock time, and nothing else reaches
        // the statement.
        for bad in [
            "yesterday",
            "2024-02-01'; DROP TABLE sale; --",
            "2024-02-01Z",
        ] {
            assert_eq!(
                refused(&ranged(bad, "2024-02-10")),
                format!("dateRange bound '{bad}' must be YYYY-MM-DD or YYYY-MM-DDTHH:MM:SS")
            );
            assert_eq!(
                plan(&ranged("2024-02-01", bad), &manager())
                    .unwrap_err()
                    .message,
                format!("dateRange bound '{bad}' must be YYYY-MM-DD or YYYY-MM-DDTHH:MM:SS")
            );
        }

        // A date column is read as the timestamp of its midnight, with no zone.
        let by_date = MetricRequest {
            time_dimension: at("sold_on", TimeGrain::Month),
            ..request(&["revenue"])
        };
        let query = plan(&by_date, &manager()).unwrap();
        assert!(matches!(
            &query.values[query.groups[0].value],
            MetricValue::Column {
                wall_clock: Some(WallClock::Date),
                ..
            }
        ));
        let by_timestamp = MetricRequest {
            time_dimension: at("booked_at", TimeGrain::Hour),
            ..request(&["revenue"])
        };
        let query = plan(&by_timestamp, &manager()).unwrap();
        assert!(matches!(
            &query.values[query.groups[0].value],
            MetricValue::Column {
                wall_clock: Some(WallClock::Timestamp),
                ..
            }
        ));
    }

    #[test]
    fn default_order_is_first_time_dimension_then_groups() {
        let by_month = MetricRequest {
            dimensions: names(&["status", "region"]),
            time_dimension: at("sold_at", TimeGrain::Month),
            ..request(&["revenue", "sale_count"])
        };
        let query = plan(&by_month, &manager()).unwrap();
        // Select order: the time dimension, the dimensions, the measures.
        assert_eq!(
            query.columns(),
            [
                "sold_at__month",
                "status",
                "region",
                "revenue",
                "sale_count"
            ]
        );
        // The first time dimension, as in the reference, and then every other
        // group, so that no tie is left to the database.
        assert_eq!(
            orders(&query),
            [(0, ASC.0, ASC.1), (1, ASC.0, ASC.1), (2, ASC.0, ASC.1)]
        );

        // Without a time dimension the groups alone decide.
        let by_status = MetricRequest {
            dimensions: names(&["status"]),
            ..request(&["revenue"])
        };
        assert_eq!(
            orders(&plan(&by_status, &manager()).unwrap()),
            [(0, ASC.0, ASC.1)]
        );

        // No group is one row: there is nothing to order.
        let query = plan(&request(&["revenue", "sale_count"]), &manager()).unwrap();
        assert!(query.groups.is_empty());
        assert!(query.order_by.is_empty());
    }

    #[test]
    fn explicit_order_then_remaining_groups() {
        let top = MetricRequest {
            dimensions: names(&["status"]),
            time_dimension: at("sold_at", TimeGrain::Month),
            order_by: vec![order("revenue", SortDirection::Desc)],
            ..request(&["sale_count", "revenue"])
        };
        // `revenue` is the fourth output; then the groups it left out.
        assert_eq!(
            orders(&plan(&top, &manager()).unwrap()),
            [(3, DESC.0, DESC.1), (0, ASC.0, ASC.1), (1, ASC.0, ASC.1)]
        );

        // An explicit order replaces the default; the time dimension is
        // ordered by where it was asked for, not first.
        let by_status_then_time = MetricRequest {
            dimensions: names(&["status", "region"]),
            time_dimension: at("sold_at", TimeGrain::Month),
            order_by: vec![
                order("status", SortDirection::Desc),
                order("sold_at", SortDirection::Asc),
            ],
            ..request(&["revenue"])
        };
        assert_eq!(
            orders(&plan(&by_status_then_time, &manager()).unwrap()),
            [(1, DESC.0, DESC.1), (0, ASC.0, ASC.1), (2, ASC.0, ASC.1)]
        );

        // A time dimension both bucketed and listed raw: its name orders the
        // bucket, the first output of that name.
        let both = MetricRequest {
            dimensions: names(&["sold_at"]),
            time_dimension: at("sold_at", TimeGrain::Month),
            order_by: vec![order("sold_at", SortDirection::Desc)],
            ..request(&["revenue"])
        };
        assert_eq!(
            orders(&plan(&both, &manager()).unwrap()),
            [(0, DESC.0, DESC.1), (1, ASC.0, ASC.1)]
        );
    }

    #[test]
    fn a_time_dimension_among_the_dimensions_is_its_raw_wall_clock_value() {
        let both = MetricRequest {
            dimensions: names(&["sold_at", "sold_at_utc"]),
            time_dimension: at("sold_at", TimeGrain::Month),
            ..request(&["revenue"])
        };
        let query = plan(&both, &manager()).unwrap();
        assert_eq!(
            query.columns(),
            ["sold_at__month", "sold_at", "sold_at_utc", "revenue"]
        );
        let (bucket, raw, utc) = (&query.groups[0], &query.groups[1], &query.groups[2]);
        assert_eq!(bucket.bucket, Some(TimeGrain::Month));
        assert_eq!(raw.bucket, None);
        // Rendered as a wall-clock timestamp, in the dimension's own zone.
        assert_eq!(raw.pg_type, "timestamp");
        // The bucket and the raw value read the same projected value.
        assert_eq!(bucket.value, raw.value);
        // The same column in another zone is another value.
        assert_ne!(utc.value, raw.value);
        assert!(matches!(
            &query.values[utc.value],
            MetricValue::Column { wall_clock: Some(WallClock::TimestampTz { zone }), .. } if zone == "UTC"
        ));
    }

    #[test]
    fn the_same_column_is_projected_once() {
        let query = plan(
            &MetricRequest {
                dimensions: names(&["amount", "quantity"]),
                ..request(&[
                    "revenue",
                    "average_sale",
                    "units",
                    "big_sales",
                    "sale_count",
                ])
            },
            &manager(),
        )
        .unwrap();
        // amount, quantity, and the filter of `big_sales`.
        assert_eq!(query.values.len(), 3);
        let input = |name: &str| {
            query
                .measures
                .iter()
                .find(|measure| measure.alias() == name)
                .map(|measure| match measure {
                    MetricMeasure::Aggregate { input, filter, .. } => (*input, *filter),
                    MetricMeasure::Ratio { .. } => panic!("{name} is a ratio"),
                })
                .unwrap()
        };
        assert_eq!(input("revenue"), (Some(query.groups[0].value), None));
        assert_eq!(input("units"), (Some(query.groups[1].value), None));
        assert_eq!(input("sale_count"), (None, None));
        // A measure's filter is a boolean projected per row; the request never
        // supplies it.
        let (none, condition) = input("big_sales");
        assert_eq!(none, None);
        assert!(matches!(
            &query.values[condition.unwrap()],
            MetricValue::Condition(BoolExp::Compare { column, .. }) if column == "quantity"
        ));
        // A ratio is its two measures, over the same projected values.
        let ratio = query
            .measures
            .iter()
            .find(|measure| measure.alias() == "average_sale")
            .unwrap();
        match ratio {
            MetricMeasure::Ratio {
                numerator,
                denominator,
                ..
            } => {
                assert!(matches!(
                    numerator.as_ref(),
                    MetricMeasure::Aggregate { function: MetricFunction::Sum, input: Some(slot), .. }
                        if *slot == query.groups[0].value
                ));
                assert!(matches!(
                    denominator.as_ref(),
                    MetricMeasure::Aggregate {
                        function: MetricFunction::Count,
                        input: None,
                        ..
                    }
                ));
            }
            other => panic!("expected a ratio, got {other:?}"),
        }
    }

    #[test]
    fn member_types_are_computed_from_the_catalog() {
        let metadata = metadata(sales());
        let catalogs = catalogs();
        let planner = Planner::for_source(&metadata, &metadata.sources[0], &catalogs["default"]);
        let types = planner.cube_types(&metadata.cubes[0]).unwrap();
        assert_eq!(
            types.measures,
            [
                "numeric", // sum of numeric
                "int8",    // sum of int4
                "int8",    // count
                "int8",    // count_distinct
                "int8",    // filtered count
                "numeric", // ratio
                "numeric", // avg of int4
                "float4",  // max of float4
                "float4",  // sum of float4
                "date",    // min of date
                "int8",    // count_distinct through a relationship
            ]
        );
        assert_eq!(
            types.dimensions,
            [
                "text",
                "text",
                "text",
                "text",
                "bool",
                "int4",
                "numeric",
                "timestamp",
                "date",
                "uuid"
            ]
        );
        assert_eq!(
            types.time_dimensions,
            ["timestamptz", "timestamptz", "date", "timestamp"]
        );

        // The plan carries the same types, for the output casts.
        let query = plan(
            &request(&["revenue", "units", "average_sale", "heaviest", "first_sale"]),
            &manager(),
        )
        .unwrap();
        let planned: Vec<&str> = query
            .measures
            .iter()
            .map(|measure| match measure {
                MetricMeasure::Aggregate { pg_type, .. } => pg_type.as_str(),
                MetricMeasure::Ratio { .. } => "numeric",
            })
            .collect();
        assert_eq!(planned, ["numeric", "int8", "numeric", "float4", "date"]);
    }

    #[test]
    fn the_row_limit_defaults_and_is_capped() {
        let with = |limit: Option<u64>, offset: Option<u64>| {
            let query = plan(
                &MetricRequest {
                    limit,
                    offset,
                    ..request(&["revenue"])
                },
                &manager(),
            )
            .unwrap();
            (query.limit, query.offset)
        };
        assert_eq!(with(None, None), (1_000, 0));
        assert_eq!(with(Some(5), Some(7)), (5, 7));
        // Zero is a limit, not "no limit": the statement still probes one row.
        assert_eq!(with(Some(0), None), (0, 0));
        assert_eq!(with(Some(10_000), None), (10_000, 0));
        assert_eq!(with(Some(10_001), None), (10_000, 0));
        assert_eq!(with(Some(u64::MAX), Some(1_000_000)), (10_000, 1_000_000));
    }

    #[test]
    fn the_plan_reads_the_table_under_the_roles_filter() {
        // `manager` reads every row: there is no predicate to carry.
        let query = plan(&request(&["revenue"]), &manager()).unwrap();
        assert_eq!(
            (query.table.schema.as_str(), query.table.name.as_str()),
            ("public", "sale")
        );
        assert!(query.predicate.is_none());

        // `customer` reads their own, by the session's user.
        let query = plan(&request(&["revenue"]), &customer()).unwrap();
        match &query.predicate {
            Some(BoolExp::Compare { column, op, .. }) => {
                assert_eq!(column, "customer_id");
                assert_eq!(literal(op), json!("c1"));
            }
            other => panic!("expected the role's filter, got {other:?}"),
        }
        // Another caller, another bound: nothing about the request decides it.
        let other = session("customer", &[("x-donat-user-id", "c2")]);
        let query = plan(&request(&["revenue"]), &other).unwrap();
        assert!(format!("{:?}", query.predicate).contains("\"c2\""));
    }

    #[test]
    fn related_dimension_carries_the_remote_predicate() {
        let by_region = MetricRequest {
            dimensions: names(&["region"]),
            ..request(&["revenue"])
        };
        // `customer` reads a region only where its own filter on `region`
        // passes; a region it cannot see is a null group, never its name.
        let query = plan(&by_region, &customer()).unwrap();
        match &query.values[query.groups[0].value] {
            MetricValue::Related {
                hops,
                column,
                pg_type,
                guard,
                wall_clock,
            } => {
                assert_eq!((column.as_str(), pg_type.as_str()), ("name", "text"));
                assert!(guard.is_none() && wall_clock.is_none());
                assert_eq!(hops.len(), 1);
                assert_eq!(
                    (hops[0].table.schema.as_str(), hops[0].table.name.as_str()),
                    ("public", "region")
                );
                assert_eq!(hops[0].join, [("region_id".to_string(), "id".to_string())]);
                match &hops[0].predicate {
                    Some(BoolExp::Compare { column, op, .. }) => {
                        assert_eq!(column, "code");
                        assert!(matches!(op, CompareOp::Neq(_)), "{op:?}");
                        assert_eq!(literal(op), json!("hidden"));
                    }
                    other => panic!("expected region's own filter, got {other:?}"),
                }
            }
            other => panic!("expected a related value, got {other:?}"),
        }

        // Two relationships are two hops, each under its own table's filter.
        let by_country = MetricRequest {
            dimensions: names(&["country"]),
            ..request(&["regions"])
        };
        let query = plan(&by_country, &manager()).unwrap();
        match &query.values[query.groups[0].value] {
            MetricValue::Related { hops, column, .. } => {
                assert_eq!(column, "name");
                let tables: Vec<&str> = hops.iter().map(|hop| hop.table.name.as_str()).collect();
                assert_eq!(tables, ["region", "country"]);
                assert_eq!(hops[1].join, [("country_id".to_string(), "id".to_string())]);
                assert!(hops.iter().all(|hop| hop.predicate.is_none()));
            }
            other => panic!("expected a related value, got {other:?}"),
        }
        // A measure may read through a relationship too.
        assert!(matches!(
            &query.measures[0],
            MetricMeasure::Aggregate {
                function: MetricFunction::CountDistinct,
                input: Some(_),
                ..
            }
        ));
    }

    /// One tenant, served; every tracked table carries `tenant_id` but the
    /// registry itself.
    fn tenancy() -> Json {
        json!({ "tenancy": {
            "source": "default",
            "variable": "X-Donat-Tenant-Id",
            "key": "tenant_id",
            "registry": {
                "table": { "schema": "public", "name": "tenant" },
                "key": "id",
                "status": { "column": "status", "serving": ["active"] }
            },
            "keys": [{ "table": { "schema": "public", "name": "tenant" }, "key": "id" }]
        } })
    }

    const TENANT: &str = "11111111-1111-1111-1111-111111111111";

    #[test]
    fn plan_includes_the_tenant_predicate() {
        let metadata = metadata_with(sales(), tenancy());
        let by_region = MetricRequest {
            dimensions: names(&["region"]),
            ..request(&["revenue"])
        };
        // Nothing in the cube or the request mentions a tenant, and `manager`
        // declares no filter at all.
        let tenanted = session("manager", &[("x-donat-tenant-id", TENANT)]);
        let query = plan_in(&metadata, &by_region, &tenanted).unwrap();
        let tenant_bound = |predicate: &Option<BoolExp>| {
            let text = format!("{predicate:?}");
            text.contains("column: \"tenant_id\"") && text.contains(TENANT)
        };
        assert!(tenant_bound(&query.predicate), "{:?}", query.predicate);
        // The related table is bounded by the tenant as well.
        match &query.values[query.groups[0].value] {
            MetricValue::Related { hops, .. } => {
                assert!(tenant_bound(&hops[0].predicate), "{:?}", hops[0].predicate);
            }
            other => panic!("expected a related value, got {other:?}"),
        }

        // A role's own filter is ANDed with it, not replaced by it.
        let own = session(
            "customer",
            &[("x-donat-user-id", "c1"), ("x-donat-tenant-id", TENANT)],
        );
        let query = plan_in(&metadata, &request(&["revenue"]), &own).unwrap();
        let text = format!("{:?}", query.predicate);
        assert!(
            tenant_bound(&query.predicate) && text.contains("\"c1\""),
            "{text}"
        );

        // A session without the tenant claim is refused, not served every
        // tenant's total.
        let unclaimed = plan_in(&metadata, &request(&["revenue"]), &manager());
        assert!(unclaimed.is_err(), "{unclaimed:?}");
    }

    #[test]
    fn plan_includes_the_grant_predicate() {
        let mut sections = tenancy();
        sections["iam"] = json!({
            "source": "default",
            "grants": {
                "table": { "schema": "public", "name": "iam_grant" },
                "subject": { "column": "user_id", "variable": "X-Donat-User-Id" },
                "tenant": { "column": "tenant_id" },
                "action": { "column": "action" }
            },
            "governed_roles": ["manager"]
        });
        let metadata = metadata_with(sales(), sections);
        let granted = session(
            "manager",
            &[
                ("x-donat-tenant-id", TENANT),
                ("x-donat-user-id", "person-a"),
            ],
        );
        let query = plan_in(&metadata, &request(&["revenue"]), &granted).unwrap();
        // A governed role's numbers are over the rows its grants allow: the
        // predicate asks the grant relation for the table's read action.
        let text = format!("{:?}", query.predicate);
        assert!(
            text.contains("iam_grant") && text.contains("sale:read") && text.contains("person-a"),
            "{text}"
        );
    }

    #[test]
    fn inherited_role_values_are_guarded() {
        // `member` is `customer` and `analyst`. It sees the rows either sees;
        // `quantity` is granted by `customer` alone, so on a row only
        // `analyst` admits it is null before it is grouped or summed.
        let member = session("member", &[("x-donat-user-id", "c1")]);
        let query = plan(
            &MetricRequest {
                dimensions: names(&["status", "quantity"]),
                ..request(&["units", "big_sales", "revenue"])
            },
            &member,
        )
        .unwrap();
        assert!(
            matches!(&query.predicate, Some(BoolExp::Or(filters)) if filters.len() == 2),
            "{:?}",
            query.predicate
        );
        let guard_of = |slot: usize| match &query.values[slot] {
            MetricValue::Column { column, guard, .. } => (column.as_str(), guard.clone()),
            other => panic!("expected a column, got {other:?}"),
        };
        // Both parents grant `status` and `amount`: no guard.
        assert_eq!(guard_of(query.groups[0].value).0, "status");
        assert!(guard_of(query.groups[0].value).1.is_none());
        // Only `customer` grants `quantity`: guarded by `customer`'s filter.
        let (column, guard) = guard_of(query.groups[1].value);
        assert_eq!(column, "quantity");
        match guard {
            Some(BoolExp::Compare { column, op, .. }) => {
                assert_eq!(column, "customer_id");
                assert_eq!(literal(&op), json!("c1"));
            }
            other => panic!("expected customer's filter as the guard, got {other:?}"),
        }
        // `units` sums the same guarded value.
        assert!(matches!(
            &query.measures[0],
            MetricMeasure::Aggregate { input: Some(slot), .. } if *slot == query.groups[1].value
        ));
        // The measure filter compares `quantity` too, so a row on which it is
        // not visible does not satisfy it.
        let MetricMeasure::Aggregate {
            filter: Some(condition),
            ..
        } = &query.measures[1]
        else {
            panic!("big_sales is filtered: {:?}", query.measures[1]);
        };
        match &query.values[*condition] {
            MetricValue::Condition(BoolExp::And(parts)) => {
                assert_eq!(parts.len(), 2);
                assert!(
                    matches!(&parts[0], BoolExp::Compare { column, .. } if column == "customer_id"),
                    "{parts:?}"
                );
                assert!(
                    matches!(&parts[1], BoolExp::Compare { column, .. } if column == "quantity"),
                    "{parts:?}"
                );
            }
            other => panic!("expected a guarded condition, got {other:?}"),
        }
    }

    #[test]
    fn an_unknown_and_a_forbidden_cube_are_refused_alike() {
        let refusal = |cube: &str, session: &Session| {
            let error = plan(
                &MetricRequest {
                    cube: cube.to_string(),
                    ..request(&["revenue"])
                },
                session,
            )
            .expect_err("the cube must not be planned");
            (error.code, error.message)
        };
        // Does not exist.
        assert_eq!(
            refusal("ghost", &manager()),
            ("not-found", "Cube 'ghost' not found.".to_string())
        );
        // Exists; `analyst` is admitted to the tools and listed by no cube.
        assert_eq!(
            refusal("sales", &session("analyst", &[])),
            ("not-found", "Cube 'sales' not found.".to_string())
        );
        // Exists; the role is not admitted to the tools at all.
        assert_eq!(
            refusal("sales", &session("nobody", &[])),
            ("not-found", "Cube 'sales' not found.".to_string())
        );
        // The view is decided before the request is read: a forbidden role
        // learns nothing about the cube's members from a bad request.
        let probing = plan(
            &MetricRequest {
                dimensions: names(&["ghost"]),
                ..request(&["ghost"])
            },
            &session("analyst", &[]),
        )
        .unwrap_err();
        assert_eq!(probing.message, "Cube 'sales' not found.");
    }

    #[test]
    fn a_member_the_role_cannot_read_is_never_planned() {
        // The deploy-time proof refuses this cube for `customer`: it reads no
        // country and not a region's code. Should a cube ever reach the
        // planner without that proof, the plan fails closed.
        for dimension in ["country", "region_code"] {
            let error = plan(
                &MetricRequest {
                    dimensions: names(&[dimension]),
                    ..request(&["revenue"])
                },
                &customer(),
            )
            .expect_err("a column the role cannot select must not be planned");
            assert_eq!(error.message, "Cube 'sales' not found.");
        }
        // A filter on one is no better than grouping by it.
        let error = plan(
            &MetricRequest {
                filters: vec![filter("region_code", FilterOperator::Eq, Some("N-7"))],
                ..request(&["revenue"])
            },
            &customer(),
        )
        .unwrap_err();
        assert_eq!(error.message, "Cube 'sales' not found.");
    }

    #[test]
    fn a_refused_request_is_not_planned() {
        let error = plan(
            &MetricRequest {
                filters: vec![filter("quantity", FilterOperator::Gt, Some("many"))],
                ..request(&["revenue"])
            },
            &manager(),
        )
        .unwrap_err();
        assert_eq!(error.code, "validation-failed");
        assert_eq!(
            error.message,
            "Filter value 'many' for dimension 'quantity' is not a valid integer"
        );
    }

    #[test]
    fn a_cube_is_planned_only_by_the_planner_of_its_source() {
        // Two sources track a table of the same name; the cube names one.
        let mut metadata = metadata(sales());
        let mut replica = metadata.sources[0].clone();
        replica.name = "replica".to_string();
        metadata.sources.push(replica);
        metadata.cubes[0].source = Some("replica".to_string());
        let catalogs = catalogs();
        let catalog = &catalogs["default"];
        let planned = |source: usize| {
            Planner::for_source(&metadata, &metadata.sources[source], catalog)
                .plan_metric(&request(&["revenue"]), &manager())
        };
        assert_eq!(
            planned(0).expect_err("another source's planner").message,
            "Cube 'sales' not found."
        );
        assert!(planned(1).is_ok());
    }

    #[test]
    fn cubes_are_planned_for_postgres_only() {
        let mut metadata = metadata(sales());
        metadata.sources[0].kind = donat_metadata::SourceKind::Sqlite;
        let error = plan_in(&metadata, &request(&["revenue"]), &manager()).unwrap_err();
        assert_eq!(error.path, "cubes");
        assert_eq!(error.message, "cubes are served from Postgres sources only");
    }
}
