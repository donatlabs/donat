//! Intermediate representation (milestone M3).
//!
//! The hard boundary of the engine: a validated GraphQL operation with
//! permissions already woven in (row filters merged into predicates, column
//! sets restricted, session variables substituted by the planner), expressed
//! without any reference to SQL. Everything above the IR (parser, planner,
//! permissions) is testable without a database; everything below it (sqlgen,
//! executor) is the only code that knows Postgres exists.

mod value_contract;

use std::collections::BTreeMap;

use serde::Serialize;

pub use donat_value_contract::{
    BoundedInlineBytes, CanonicalDecimal, CanonicalNumber, TypeRef, TypedValue,
    VALUE_TYPE_LANGUAGE_VERSION, ValueContractCatalog, ValueContractError, ValueContractField,
    ValueObjectContract, ValueScalar, ValueType, canonical_size,
};
pub use value_contract::{ProcessStartPolicy, compile_value_contract_catalog};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Table {
    pub schema: String,
    pub name: String,
}

/// One root field of a query operation, in selection-set order.
#[derive(Debug, Clone, Serialize)]
pub enum RootField {
    Select {
        alias: String,
        query: SelectQuery,
    },
    /// Relay `<table>_connection` root.
    Connection {
        alias: String,
        conn: Connection,
    },
    /// `__typename` on the root (e.g. `query_root`).
    Typename {
        alias: String,
        value: String,
    },
    /// A declared metric: grouped aggregates over one table.
    Metric {
        alias: String,
        query: MetricQuery,
    },
}

/// A Relay connection over a table: rows of `query` wrapped in
/// edges/pageInfo, with pk-based cursors and global ids.
#[derive(Debug, Clone, Serialize)]
pub struct Connection {
    /// Row source; `fields` are the node's fields.
    pub query: SelectQuery,
    /// Join to the enclosing row for nested relationship connections.
    pub join: Vec<(String, String)>,
    /// Primary key columns: (name, pg_type) — cursor + default order.
    pub pk: Vec<(String, String)>,
    pub schema: String,
    pub table: String,
    /// Connection-level selection, in order.
    pub fields: Vec<ConnectionField>,
    /// Cursor pagination, when first/after/last/before were given.
    pub page: Option<RelayPage>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelayPage {
    /// Page size; rows are fetched size+1 to compute has(Next|Previous)Page.
    pub size: u64,
    /// true = last/before (reverse iteration).
    pub backward: bool,
    /// An after/before cursor was given, so the opposite side has pages.
    pub has_other_side: bool,
}

#[derive(Debug, Clone, Serialize)]
pub enum ConnectionField {
    /// (alias, selected pageInfo field names as (alias, name)).
    PageInfo {
        alias: String,
        fields: Vec<(String, String)>,
    },
    Edges {
        alias: String,
        fields: Vec<EdgeField>,
    },
    Typename {
        alias: String,
        value: String,
    },
}

#[derive(Debug, Clone, Serialize)]
pub enum EdgeField {
    Cursor {
        alias: String,
    },
    /// Node renders the connection query's `fields`.
    Node {
        alias: String,
    },
    Typename {
        alias: String,
        value: String,
    },
}

/// What a select reads FROM.
#[derive(Debug, Clone, Serialize)]
pub enum FromSource {
    Table(Table),
    /// Set-returning function with literal arguments (tracked function
    /// root fields): `FROM "schema"."fn"(arg, ...)`.
    Function {
        schema: String,
        name: String,
        /// Rendered in order; `None` name means positional.
        args: Vec<FunctionArgValue>,
    },
    /// Function applied to the enclosing row (table-valued computed
    /// field): `FROM "schema"."fn"("outer".*)`.
    RowFunction {
        schema: String,
        name: String,
        /// Argument list in declared order.
        args: Vec<RowFunctionArg>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct FunctionArgValue {
    /// Named-notation argument name, when known.
    pub name: Option<String>,
    pub value: Scalar,
    pub pg_type: String,
}

#[derive(Debug, Clone, Serialize)]
pub enum RowFunctionArg {
    /// The enclosing table's row.
    Row,
    /// The session variables as a json object literal.
    SessionJson(String),
    /// A user-provided extra argument (computed fields with arguments).
    Value { value: Scalar, pg_type: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct SelectQuery {
    pub from: FromSource,
    pub fields: Vec<OutputField>,
    pub predicate: Option<BoolExp>,
    pub order_by: Vec<OrderBy>,
    pub limit: Option<u64>,
    /// Permission limit for the `nodes` of an aggregate select: it caps
    /// the rows clients see, but not the aggregate computations.
    pub nodes_limit: Option<u64>,
    pub offset: Option<u64>,
    pub distinct_on: Vec<String>,
    /// `by_pk` roots and object relationships return a single nullable
    /// object instead of a list.
    pub single: bool,
}

pub use donat_metadata::ColumnMask;

#[derive(Debug, Clone, Serialize)]
pub struct OutputField {
    /// Response key (GraphQL alias or field name).
    pub alias: String,
    pub value: FieldValue,
}

#[derive(Debug, Clone, Serialize)]
pub enum FieldValue {
    Column {
        column: String,
        /// Postgres type, used by sqlgen for output casts (e.g. timestamps).
        pg_type: String,
    },
    /// Inherited-role cell-level permission: the column is NULL on rows
    /// where none of the granting parent roles' filters pass.
    ColumnGuarded {
        column: String,
        pg_type: String,
        guard: BoolExp,
    },
    /// A column the role reads masked: the mask is computed in the database,
    /// and the raw value never leaves it.
    ColumnMasked {
        column: String,
        pg_type: String,
        mask: donat_metadata::ColumnMask,
    },
    /// `__typename`; the planner resolves the concrete type name.
    Typename { value: String },
    /// Object relationship: at most one row from the remote table.
    Object {
        query: SelectQuery,
        /// Join condition: (local column, remote column) pairs.
        join: Vec<(String, String)>,
    },
    /// Array relationship: list of rows from the remote table.
    Array {
        query: SelectQuery,
        join: Vec<(String, String)>,
        /// Aggregate selection (`<rel>_aggregate`) renders differently.
        aggregate: bool,
    },
    /// Aggregate sub-selection on the current table (for `<t>_aggregate`).
    Aggregate { fields: Vec<AggregateField> },
    /// The `nodes` field inside an aggregate selection.
    Nodes { fields: Vec<OutputField> },
    /// Relay global object id: base64 of [1, schema, table, pk...].
    RelayGlobalId {
        schema: String,
        table: String,
        pk: Vec<(String, String)>,
    },
    /// A nested `<rel>_connection`.
    NestedConnection { conn: Box<Connection> },
    /// Placeholder for a remote-schema join, filled in post-processing.
    RemoteJoin { spec: RemoteJoinSpec },
    /// A declared file column (spec 008). The column itself holds an upload
    /// id; what the caller sees is an object assembled from
    /// `donat.file_uploads`, including a URL the database signs per row.
    ///
    /// `url_sql` is a complete SQL expression rendered by the planner from
    /// request-time material (the day-scoped key, the credential scope, the
    /// expiry). It contains the placeholder `{row}` wherever the upload row's
    /// alias belongs; sqlgen owns that alias and substitutes it.
    FileRef {
        column: String,
        /// `<schema>.<table>.<column>` — the projection is narrowed to an
        /// upload claimed for exactly this column.
        attachment: String,
        url_sql: String,
        fields: Vec<FileRefOutput>,
        /// Inherited-role cell guard, exactly as an ordinary column carries.
        /// A file column is the one field whose value is a capability — a
        /// signed URL — so a row the granting parent cannot see must yield
        /// NULL here for the same reason it does for a plain column.
        guard: Option<Box<BoolExp>>,
    },
    /// Scalar computed field: `"schema"."fn"("outer".*[, session])`.
    ComputedScalar {
        schema: String,
        name: String,
        args: Vec<RowFunctionArg>,
        /// Inherited-role cell guard.
        guard: Option<Box<BoolExp>>,
    },
}

/// One selected field inside a file column's object.
#[derive(Debug, Clone, Serialize)]
pub struct FileRefOutput {
    pub alias: String,
    pub field: FileRefField,
}

/// The closed set of fields a file column exposes. It is closed on purpose:
/// nothing here lets a caller reach a column of `donat.file_uploads` that the
/// engine did not choose to publish, such as the session that uploaded it.
#[derive(Debug, Clone, Serialize)]
pub enum FileRefField {
    Id,
    FileName,
    MediaType,
    Size,
    Url,
    Typename { value: String },
}

#[derive(Debug, Clone, Serialize)]
pub struct AggregateField {
    pub alias: String,
    pub op: AggregateOp,
}

#[derive(Debug, Clone, Serialize)]
pub enum AggregateOp {
    /// GraphQL meta-field on `<table>_aggregate_fields`.
    Typename { value: String },
    Count {
        distinct: bool,
        columns: Vec<String>,
    },
    /// sum/avg/min/max over a set of columns.
    ColumnOp {
        op: String,
        columns: Vec<AggregateColumn>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct AggregateColumn {
    pub alias: String,
    pub column: String,
    pub pg_type: String,
    /// Inherited-role cell guard: aggregate only cells the role can see.
    pub guard: Option<BoolExp>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OrderBy {
    pub target: OrderByTarget,
    pub direction: OrderDirection,
    pub nulls: NullsOrder,
}

#[derive(Debug, Clone, Serialize)]
pub enum OrderByTarget {
    Column(String),
    /// Order by a column of an object-related table: (join, remote column).
    Relationship {
        table: Table,
        join: Vec<(String, String)>,
        column: String,
        /// The remote table's row filter for the requesting role.
        predicate: Option<Box<BoolExp>>,
    },
    /// Order by an aggregate over an array relationship:
    /// `{ posts_aggregate: { count: desc } }`.
    RelationshipAggregate {
        table: Table,
        join: Vec<(String, String)>,
        /// SQL aggregate function (count, max, sum, ...).
        function: String,
        /// None for count(*).
        column: Option<String>,
        predicate: Option<Box<BoolExp>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OrderDirection {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum NullsOrder {
    First,
    Last,
}

// ---------------------------------------------------------------------
// Metrics
// ---------------------------------------------------------------------

/// A declared metric as one query: measures over the rows of one table the
/// caller may see, grouped by dimensions and time buckets.
///
/// Its value is an object, `{"rows": [...], "truncated": bool}`: at most
/// `limit` rows, each an object keyed by the groups' and then the measures'
/// aliases, and whether more groups existed than were returned.
///
/// The query is three layers, and which layer a thing is in is the whole of
/// its safety. `predicate` bounds the rows before anything else sees them.
/// `values` are projected from those rows, one set per row. Everything after
/// — `row_filter`, `groups`, `measures` — refers to a projected value by its
/// index and to nothing else, so nothing a request asks for can reach a column
/// the planner did not project or a row the predicate did not admit.
#[derive(Debug, Clone, Serialize)]
pub struct MetricQuery {
    pub table: Table,
    /// The role's row filter, AND the tenant predicate, AND in-tenant grants:
    /// what the planner's one choke point returns for this table.
    pub predicate: Option<BoolExp>,
    /// Values projected per visible row, in projection order.
    pub values: Vec<MetricValue>,
    /// What the request asked to filter by, over projected values: a
    /// comparison's `column` is a slot name ([`MetricQuery::slot`]). Applied
    /// before grouping, and only ever narrowing.
    pub row_filter: Option<BoolExp>,
    /// Grouped outputs, in output order.
    pub groups: Vec<MetricGroup>,
    /// Aggregated outputs, in output order, after the groups.
    pub measures: Vec<MetricMeasure>,
    /// The complete order, tie-breaks included. An entry names an output by
    /// position: the groups first, then the measures.
    pub order_by: Vec<MetricOrder>,
    /// The most rows to return. The statement reads one more to know whether
    /// there were more.
    pub limit: u64,
    pub offset: u64,
}

impl MetricQuery {
    /// The name a projected value goes by in `row_filter`: the planner writes
    /// it into a comparison, and the renderer gives the value that name.
    pub fn slot(index: usize) -> String {
        format!("v{index}")
    }

    /// The keys of one result row, in order: the groups, then the measures.
    pub fn columns(&self) -> Vec<String> {
        self.groups
            .iter()
            .map(|group| group.alias.clone())
            .chain(
                self.measures
                    .iter()
                    .map(|measure| measure.alias().to_string()),
            )
            .collect()
    }
}

/// One value projected from each visible row.
#[derive(Debug, Clone, Serialize)]
pub enum MetricValue {
    /// A column of the metric's own table.
    Column {
        column: String,
        pg_type: String,
        /// Inherited-role cell guard: null on rows where no parent that grants
        /// the column passes.
        guard: Option<BoolExp>,
        /// Present for a time dimension: the value is read as wall-clock time.
        wall_clock: Option<WallClock>,
    },
    /// A column reached through object relationships: at most one related row
    /// per hop, each under its own table's predicate. A row the caller cannot
    /// see yields null, never the value.
    Related {
        /// One hop per relationship, outermost first.
        hops: Vec<MetricHop>,
        column: String,
        pg_type: String,
        /// Inherited-role cell guard, evaluated on the row the column is on.
        guard: Option<BoolExp>,
        wall_clock: Option<WallClock>,
    },
    /// A measure's own filter, evaluated per row as a boolean.
    Condition(BoolExp),
}

/// One object relationship a related value crosses.
#[derive(Debug, Clone, Serialize)]
pub struct MetricHop {
    pub table: Table,
    /// (column on the row the hop starts from, column on the row it reaches).
    pub join: Vec<(String, String)>,
    /// The reached table's row filter for the requesting role.
    pub predicate: Option<BoolExp>,
}

/// How a date or time column becomes the wall-clock timestamp a bucket is
/// taken on and a range is compared with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum WallClock {
    /// A `date`: the timestamp of its midnight. The value is projected as the
    /// date itself and compared with `timestamp` bounds through Postgres's
    /// cross-type operators, which neither raise on a date no timestamp can
    /// hold nor stop an index on the column serving the range; it is cast to
    /// its midnight only where it is grouped, after every row bound.
    Date,
    /// A `timestamp`: already wall-clock.
    Timestamp,
    /// A `timestamptz`: the wall-clock time in a declared IANA zone. The
    /// session's zone is never consulted.
    TimestampTz { zone: String },
}

/// One grouped output.
#[derive(Debug, Clone, Serialize)]
pub struct MetricGroup {
    /// The response key.
    pub alias: String,
    /// Index into [`MetricQuery::values`].
    pub value: usize,
    /// Present for a time dimension asked for at a grain: group by the start
    /// of the bucket the wall-clock value falls in.
    pub bucket: Option<TimeGrain>,
    /// The output's type, used for output casts.
    pub pg_type: String,
}

/// The grains a time dimension may be bucketed at. A week starts on Monday and
/// a quarter is a calendar quarter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TimeGrain {
    Year,
    Quarter,
    Month,
    Week,
    Day,
    Hour,
    Minute,
}

impl TimeGrain {
    /// The word a request and an output key spell the grain with.
    pub fn as_str(self) -> &'static str {
        match self {
            TimeGrain::Year => "year",
            TimeGrain::Quarter => "quarter",
            TimeGrain::Month => "month",
            TimeGrain::Week => "week",
            TimeGrain::Day => "day",
            TimeGrain::Hour => "hour",
            TimeGrain::Minute => "minute",
        }
    }
}

/// One aggregated output.
#[derive(Debug, Clone, Serialize)]
pub enum MetricMeasure {
    Aggregate {
        /// The response key.
        alias: String,
        function: MetricFunction,
        /// Index into [`MetricQuery::values`]; `None` is `count` of rows.
        input: Option<usize>,
        /// Index of a [`MetricValue::Condition`]: aggregate only the rows it
        /// holds for.
        filter: Option<usize>,
        /// The result's type, used for output casts.
        pg_type: String,
    },
    /// One aggregate divided by another: null when the denominator is zero or
    /// null, and never an integer division.
    Ratio {
        alias: String,
        numerator: Box<MetricMeasure>,
        denominator: Box<MetricMeasure>,
    },
}

impl MetricMeasure {
    /// The response key.
    pub fn alias(&self) -> &str {
        match self {
            MetricMeasure::Aggregate { alias, .. } | MetricMeasure::Ratio { alias, .. } => alias,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum MetricFunction {
    Count,
    CountDistinct,
    Sum,
    Avg,
    Min,
    Max,
}

/// One entry of a metric's order.
#[derive(Debug, Clone, Serialize)]
pub struct MetricOrder {
    /// Position among the outputs: the groups, then the measures.
    pub output: usize,
    pub direction: OrderDirection,
    pub nulls: NullsOrder,
}

/// A boolean predicate over rows of one table.
#[derive(Debug, Clone, Serialize)]
pub enum BoolExp {
    And(Vec<BoolExp>),
    Or(Vec<BoolExp>),
    Not(Box<BoolExp>),
    Compare {
        column: String,
        pg_type: String,
        op: CompareOp,
    },
    /// Predicate over a related table (`{ author: { name: { _eq: .. } } }`).
    Relationship {
        table: Table,
        join: Vec<(String, String)>,
        predicate: Box<BoolExp>,
    },
    /// Comparison on a scalar computed field: `fn(row) <op> value`.
    ComputedCompare {
        schema: String,
        name: String,
        args: Vec<RowFunctionArg>,
        pg_type: String,
        op: CompareOp,
    },
    /// Predicate over the rows of a table-valued computed field:
    /// `EXISTS (SELECT 1 FROM fn(row) WHERE pred)`.
    RowFunctionExists {
        schema: String,
        name: String,
        args: Vec<RowFunctionArg>,
        predicate: Box<BoolExp>,
    },
    /// `_exists`: an uncorrelated EXISTS over another table.
    Exists {
        table: Table,
        predicate: Box<BoolExp>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub enum CompareOp {
    Eq(Scalar),
    Neq(Scalar),
    Gt(Scalar),
    Lt(Scalar),
    Gte(Scalar),
    Lte(Scalar),
    In(Vec<Scalar>),
    Nin(Vec<Scalar>),
    Like(Scalar),
    Nlike(Scalar),
    Ilike(Scalar),
    Nilike(Scalar),
    Similar(Scalar),
    Nsimilar(Scalar),
    Regex(Scalar),
    Iregex(Scalar),
    Nregex(Scalar),
    Niregex(Scalar),
    IsNull(bool),
    /// Column-to-column comparison (`_ceq`, `_cgt`, ...): `col <op> other`.
    /// `root` selects the bool_exp's root table (`["$", col]`) instead of
    /// the current one.
    CompareColumn {
        sql_op: String,
        column: String,
        root: bool,
    },
    /// Column compared to a column of an object-related row:
    /// `col <op> (SELECT remote.col FROM ... LIMIT 1)`.
    CompareColumnRel {
        sql_op: String,
        table: Table,
        join: Vec<(String, String)>,
        column: String,
    },
    /// Column compared for equality to a column of a single-row command step:
    /// `col = (SELECT column FROM cte LIMIT 1)`. Produced by the tenancy
    /// layer for a command whose tenant comes from a step it ran, and by
    /// nothing a client writes.
    CompareStepColumn {
        cte: String,
        column: String,
    },
    /// jsonb `?`: has top-level key.
    HasKey(Scalar),
    /// jsonb `?|` / `?&`: has any/all of the keys.
    HasKeysAny(Vec<String>),
    HasKeysAll(Vec<String>),
    /// jsonb `@>` / `<@`.
    Contains(Scalar),
    ContainedIn(Scalar),
    /// PostGIS `ST_<fn>(col, geom)` returning bool.
    StOp {
        function: String,
        value: Scalar,
    },
    /// PostGIS `ST_DWithin(col, geom, distance)` (or the 3D variant).
    StDWithin {
        distance: Scalar,
        from: Scalar,
        three_d: bool,
    },
}

// ---------------------------------------------------------------------
// Mutations
// ---------------------------------------------------------------------

/// One root field of a mutation operation. Mutations run sequentially in
/// a single transaction, one SQL statement each.
#[derive(Debug, Clone, Serialize)]
pub enum MutationRoot {
    /// A tracked VOLATILE function exposed as a mutation: executes the
    /// function and returns its rows like a select.
    FunctionCall {
        alias: String,
        query: SelectQuery,
    },
    Insert {
        alias: String,
        insert: InsertMutation,
    },
    Update {
        alias: String,
        update: UpdateMutation,
    },
    Delete {
        alias: String,
        delete: DeleteMutation,
    },
    /// A validated declarative command. It is intentionally SQL-free: Task 5
    /// lowers this immutable command declaration to one Postgres statement.
    Command {
        alias: String,
        command: CommandMutation,
    },
    /// Mint one upload URL (spec 008).
    RequestFileUpload {
        alias: String,
        request: FileUploadRequest,
    },
    Typename {
        alias: String,
        value: String,
    },
}

/// The fully resolved command payload crossing the planner/renderer boundary.
///
/// SQLgen receives no raw command metadata, catalog, Rule catalog, role, or
/// request session. Every SQL-relevant identifier, concrete type, role
/// predicate/check, Rule expression, and idempotency input is resolved by the
/// source-local planner before this value is constructed.
#[derive(Debug, Clone, Serialize)]
pub struct CommandMutation {
    pub identity: CommandIdentity,
    pub name: String,
    /// The in-tenant grant this invocation needs, when the caller's role is
    /// served through grants.
    ///
    /// It gates the whole statement rather than each step: a command is one
    /// domain operation, and a caller who may not perform it should be told
    /// so, not have its first write quietly affect nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Box<BoolExp>>,
    pub steps: Vec<CommandExecutionStep>,
    pub guards: Vec<CommandRule>,
    pub result: Vec<CommandResultField>,
    pub idempotency: Option<CommandIdempotency>,
    pub effects: Vec<ResolvedCommandEffect>,
    pub selection: Vec<CommandResultSelection>,
}

/// Stable execution identity for command journals and durable consumers.
///
/// A metadata name alone is source-local, while one command can authorize
/// multiple classic roles. Keeping all three components distinct prevents a
/// replay or claim elected for one source/role from crossing into another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandIdentity {
    pub source: String,
    pub name: String,
    pub role: String,
}

/// One deploy-time tracked column resolved for a command operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandColumn {
    pub name: String,
    /// The type this column is declared and cast as. For a domain-typed column
    /// this is the schema-qualified domain, so generated SQL keeps the exact
    /// database type.
    pub pg_type: String,
    /// The base type behind `pg_type`, used for every decision about what the
    /// value *means* — which aggregate applies, how it converts to JSON. A
    /// domain is transparent to those decisions; only the cast keeps its name.
    pub logical_type: String,
    pub nullable: bool,
}

impl CommandColumn {
    /// A column whose declared type is already its base type.
    pub fn new(name: String, pg_type: String, nullable: bool) -> Self {
        Self {
            name,
            logical_type: pg_type.clone(),
            pg_type,
            nullable,
        }
    }
}

/// A named command CTE operation with all table and explicit-role facts
/// resolved by the planner.
#[derive(Debug, Clone, Serialize)]
pub enum CommandExecutionStep {
    /// One request argument list decoded to a typed bounded relational CTE.
    /// It is internal to the execution plan and cannot be referenced by
    /// command metadata or exposed as a result step.
    ArgumentRows {
        name: String,
        cte: String,
        items: Scalar,
        columns: Vec<CommandColumn>,
        minimum_items: u32,
        maximum_items: u32,
        error_path: String,
    },
    SelectOne {
        name: String,
        cte: String,
        table: Table,
        by: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        require_found: bool,
        filter: Option<BoolExp>,
        error_path: String,
    },
    SelectMany {
        name: String,
        cte: String,
        table: Table,
        equality: Vec<CommandAssignment>,
        order_by: Vec<CommandColumn>,
        returning: Vec<CommandColumn>,
        require_non_empty: bool,
        filter: Option<BoolExp>,
        error_path: String,
    },
    Aggregate {
        name: String,
        cte: String,
        input_cte: String,
        values: Vec<CommandAggregateIr>,
        error_path: String,
    },
    Project {
        name: String,
        cte: String,
        values: Vec<CommandNamedValue>,
        error_path: String,
    },
    ProjectMany {
        name: String,
        cte: String,
        input_cte: String,
        maximum_rows: u32,
        values: Vec<CommandNamedValue>,
        error_path: String,
    },
    FixedRows {
        name: String,
        cte: String,
        maximum_rows: u32,
        columns: Vec<CommandColumn>,
        rows: Vec<Vec<CommandExecutionValue>>,
        error_path: String,
    },
    Decision {
        name: String,
        cte: String,
        decision: CommandDecision,
        input: Vec<CommandNamedValue>,
        returning: Vec<CommandColumn>,
        error_path: String,
    },
    DecisionMany {
        name: String,
        cte: String,
        input_cte: String,
        decision: CommandDecision,
        input: Vec<CommandNamedValue>,
        returning: Vec<CommandColumn>,
        order_by: Vec<CommandColumn>,
        error_path: String,
    },
    Insert {
        name: String,
        cte: String,
        table: Table,
        object: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        check: Option<BoolExp>,
        error_path: String,
    },
    InsertMany {
        name: String,
        cte: String,
        table: Table,
        items: Scalar,
        item_fields: Vec<CommandColumn>,
        object: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        allow_empty: bool,
        check: Option<BoolExp>,
        error_path: String,
    },
    InsertRows {
        name: String,
        cte: String,
        table: Table,
        input_cte: String,
        where_nonzero: Option<String>,
        item_fields: Vec<CommandColumn>,
        object: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        allow_empty: bool,
        check: Option<BoolExp>,
        error_path: String,
    },
    Update {
        name: String,
        cte: String,
        table: Table,
        predicate: Vec<CommandAssignment>,
        set: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        require_affected: bool,
        filter: Option<BoolExp>,
        check: Option<BoolExp>,
        error_path: String,
    },
    UpdateWhen {
        name: String,
        cte: String,
        condition: CommandCondition,
        table: Table,
        predicate: Vec<CommandAssignment>,
        set: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        require_affected: bool,
        filter: Option<BoolExp>,
        check: Option<BoolExp>,
        error_path: String,
    },
    UpdateMany {
        name: String,
        cte: String,
        table: Table,
        input_cte: String,
        primary_key: Vec<CommandAssignment>,
        guards: Vec<CommandAssignment>,
        assignments: Vec<CommandAssignment>,
        check: Option<CommandRule>,
        returning: Vec<CommandColumn>,
        require_each: bool,
        filter: Option<BoolExp>,
        permission_check: Option<BoolExp>,
        error_path: String,
    },
    Delete {
        name: String,
        cte: String,
        table: Table,
        predicate: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        require_affected: bool,
        filter: Option<BoolExp>,
        error_path: String,
    },
    Assert {
        name: String,
        rule: CommandRule,
    },
    AssertWhen {
        name: String,
        condition: CommandCondition,
        rule: CommandRule,
    },
    InsertWhen {
        name: String,
        cte: String,
        condition: CommandCondition,
        table: Table,
        object: Vec<CommandAssignment>,
        returning: Vec<CommandColumn>,
        check: Option<BoolExp>,
        error_path: String,
    },
    AllocateMany {
        name: String,
        cte: String,
        input_cte: String,
        request_id: CommandExecutionValue,
        group_key: Vec<CommandColumn>,
        requested: CommandColumn,
        available: CommandColumn,
        allocated: CommandColumn,
        backordered: CommandColumn,
        groups: Vec<CommandColumn>,
        lines: Vec<CommandColumn>,
        backorders: Vec<CommandColumn>,
        group_order_by: Vec<CommandColumn>,
        line_order_by: Vec<CommandColumn>,
        maximum_rows: u32,
        error_path: String,
    },
}

/// One named field produced by a pure projection or supplied to a resolved
/// decision. Names and values are both deployment-validated; SQLgen receives
/// no raw command value grammar.
#[derive(Debug, Clone, Serialize)]
pub struct CommandNamedValue {
    pub name: String,
    pub column: CommandColumn,
    pub value: CommandExecutionValue,
}

/// Immutable identity and output contract of one compiled decision table.
/// The definition revision prevents request planning from silently crossing a
/// deployment while Task 4 adds the renderer-owned canonical row program.
#[derive(Debug, Clone, Serialize)]
pub struct CommandDecision {
    pub name: String,
    pub revision: String,
    pub hit_policy: CommandDecisionHitPolicy,
    pub rows: Vec<CommandDecisionRow>,
}

/// Closed decision hit policy copied from the Rules-owned lowered program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CommandDecisionHitPolicy {
    First,
    Unique,
}

/// One already-lowered decision row. SQLgen receives no raw decision
/// metadata, checked expression, or Rule catalog.
#[derive(Debug, Clone, Serialize)]
pub struct CommandDecisionRow {
    pub id: String,
    pub condition_sql: String,
    pub output: Vec<CommandDecisionOutput>,
}

/// One typed business output literal lowered by `donat-rules`.
#[derive(Debug, Clone, Serialize)]
pub struct CommandDecisionOutput {
    pub name: String,
    pub sql: String,
    pub column: CommandColumn,
}

/// A condition is retained as typed data so SQLgen can materialize a gate.
/// The request planner must never branch in Rust on this value.
#[derive(Debug, Clone, Serialize)]
pub enum CommandCondition {
    ArgumentEquals {
        argument: Scalar,
        expected: Scalar,
        pg_type: String,
    },
}

/// One named, catalog-typed aggregation over a prior command row set.
#[derive(Debug, Clone, Serialize)]
pub enum CommandAggregateIr {
    Count {
        output: CommandColumn,
    },
    Sum {
        output: CommandColumn,
        input: CommandColumn,
    },
    Min {
        output: CommandColumn,
        input: CommandColumn,
    },
    Max {
        output: CommandColumn,
        input: CommandColumn,
    },
    CountDistinct {
        output: CommandColumn,
        input: CommandColumn,
    },
}

impl CommandAggregateIr {
    pub fn output(&self) -> &CommandColumn {
        match self {
            Self::Count { output }
            | Self::Sum { output, .. }
            | Self::Min { output, .. }
            | Self::Max { output, .. }
            | Self::CountDistinct { output, .. } => output,
        }
    }
}

/// One concrete target-column assignment in a command operation.
#[derive(Debug, Clone, Serialize)]
pub struct CommandAssignment {
    pub column: CommandColumn,
    pub value: CommandExecutionValue,
}

/// A typed, closed source for a command value. The renderer never interprets
/// an argument name, metadata literal, Rule name, or session-variable name.
#[derive(Debug, Clone, Serialize)]
pub enum CommandExecutionValue {
    Scalar {
        value: Scalar,
        pg_type: String,
    },
    StepColumn {
        cte: String,
        column: CommandColumn,
    },
    StepRows {
        cte: String,
        columns: Vec<CommandColumn>,
    },
    StepFieldRows {
        cte: String,
        field: String,
        columns: Vec<CommandColumn>,
        where_nonzero: Option<String>,
    },
    Item {
        field: String,
        pg_type: String,
    },
    CurrentColumn {
        column: CommandColumn,
    },
    Rule {
        sql: String,
        pg_type: String,
    },
    DatabaseTime {
        function: CommandDatabaseTime,
        pg_type: String,
    },
}

/// Closed database-clock functions available to commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CommandDatabaseTime {
    Now,
}

/// A Rule expression lowered from the immutable Rules catalog with closed SQL
/// bindings. `sql` comes only from `donat-rules`; SQLgen does not parse rule
/// source or resolve a rule name.
#[derive(Debug, Clone, Serialize)]
pub struct CommandRule {
    pub sql: String,
    pub pg_type: String,
    pub error_path: String,
    pub message: String,
}

/// One immutable declared result field, after resolving its producer.
#[derive(Debug, Clone, Serialize)]
pub struct CommandResultField {
    pub name: String,
    pub value: CommandResultValue,
}

/// Closed source for a declared result field.
#[derive(Debug, Clone, Serialize)]
pub enum CommandResultValue {
    StepRow {
        cte: String,
        many: bool,
        /// Fixed declared `returning` columns used for the canonical result.
        columns: Vec<CommandColumn>,
    },
    StepColumn {
        cte: String,
        column: CommandColumn,
    },
    Scalar {
        value: Scalar,
        pg_type: String,
    },
    Rule {
        sql: String,
        pg_type: String,
    },
    ProjectedRows {
        cte: String,
        /// Whether the source CTE carries `_cmd_ordinal`. The public value is
        /// always a bounded list; a scalar source contributes zero or one row.
        many: bool,
        columns: Vec<CommandResultProjection>,
        maximum_items: u32,
    },
    Array {
        value: Scalar,
        maximum_items: u32,
    },
}

/// One declared result-object field projected from a concrete step column.
#[derive(Debug, Clone, Serialize)]
pub struct CommandResultProjection {
    pub name: String,
    pub source: CommandColumn,
}

/// Inputs that are already resolved before SQLgen computes an idempotency
/// fingerprint or journal lookup. Scope order is metadata order.
#[derive(Debug, Clone, Serialize)]
pub struct CommandIdempotency {
    pub key: Scalar,
    pub scope: Vec<CommandExecutionValue>,
    pub input: Scalar,
    pub retention_seconds: Option<u64>,
    pub error_path: String,
}

/// One Process hand-off after the source-local Process revision and every
/// request value have been resolved. SQLgen receives no raw effect metadata.
#[derive(Debug, Clone, Serialize)]
pub enum ResolvedCommandEffect {
    StartProcess(ResolvedStartProcessEffect),
    SignalProcess(ResolvedSignalProcessEffect),
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedStartProcessEffect {
    pub source: String,
    pub process_name: String,
    pub process_revision: String,
    pub start_policy: ProcessStartPolicy,
    pub input: BTreeMap<String, CommandExecutionValue>,
    pub semantic_idempotency_key: CommandExecutionValue,
    /// Present only when the executing command role is one of the Process's
    /// declared caller roles. The map contains the compiler-published closed
    /// subset of session variables, never the ambient request map.
    pub caller_role: Option<String>,
    pub caller_session_variables: BTreeMap<String, CommandExecutionValue>,
    pub command_invocation_id: CommandInvocationIdSource,
    pub effect_position: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedSignalProcessEffect {
    pub source: String,
    pub process_name: String,
    pub process_revision: String,
    pub signal_name: String,
    pub correlation: BTreeMap<String, CommandExecutionValue>,
    pub payload: BTreeMap<String, CommandExecutionValue>,
    pub semantic_idempotency_key: CommandExecutionValue,
    pub command_invocation_id: CommandInvocationIdSource,
    pub effect_position: u32,
}

/// Closed reference to the generation elected by this command statement.
/// Metadata can never choose or supply an arbitrary UUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum CommandInvocationIdSource {
    CurrentExecution,
}

/// Client projection of a declared command result. Commands do not expose
/// arbitrary table fields: every selection is rooted in the command's fixed
/// result mapping and, for row values, the step's fixed `returning` list.
#[derive(Debug, Clone, Serialize)]
pub enum CommandResultSelection {
    Scalar {
        alias: String,
        field: String,
    },
    Object {
        alias: String,
        field: String,
        selections: Vec<CommandResultSelection>,
    },
    List {
        alias: String,
        field: String,
        selections: Vec<CommandResultSelection>,
    },
    Typename {
        alias: String,
        value: String,
    },
}

/// One compiled entry of a write permission's `validate` list.
///
/// `sql` is a Postgres boolean over the written-row CTE, produced either by
/// `donat-rules` lowering or by a null test the planner rendered itself.
/// Neither the rule source nor the column name reaches SQLgen as text: this
/// mirrors [`CommandRule`], which made the same guarantee for commands.
///
/// A validator passes only when the boolean is TRUE. An unknown value is a
/// violation, which is what makes a null-handling mistake fail closed.
#[derive(Debug, Clone, Serialize)]
pub struct RowValidator {
    pub sql: String,
    pub message: String,
    pub error_path: String,
}

/// One plan entitlement a write consumes or releases, moved inside the
/// statement that performs it.
///
/// The counter is updated in the same statement rather than counted before it,
/// which is the only version that survives concurrency: under READ COMMITTED
/// a statement's snapshot is fixed before it executes, so every concurrent
/// writer counting beforehand reads the same pre-lock state and every one of
/// them passes. Updating the tenant's usage row takes a lock, and the second
/// writer waits, re-reads, and is refused.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QuotaConsumption {
    pub counters: Table,
    pub counter_column: String,
    pub tenant_column: String,
    pub tenant: String,
    /// True for a write that consumes a unit, false for one that releases it.
    pub consumes: bool,
    pub limits: Table,
    pub limit_key_column: String,
    pub maximum_column: String,
    /// The registry row naming which plan this tenant is on.
    pub registry: Table,
    pub registry_plan_column: String,
    pub registry_match_column: String,
    pub error_path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct InsertMutation {
    pub table: Table,
    /// Insertion columns: (name, pg_type).
    pub columns: Vec<(String, String)>,
    /// Row values aligned with `columns`; None renders DEFAULT.
    pub rows: Vec<Vec<Option<Scalar>>>,
    /// Object relationships inserted after the parent row, using values
    /// returned from the parent INSERT for the relationship column mapping.
    pub nested_object_inserts: Vec<NestedObjectInsert>,
    pub on_conflict: Option<OnConflict>,
    /// The role's insert check expression, evaluated over inserted rows.
    pub check: Option<BoolExp>,
    /// Error path reported on check violation.
    pub check_path: String,
    /// The plan entitlement these rows consume, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota: Option<Box<QuotaConsumption>>,
    /// Ordered per-role value validators over the inserted rows. The first
    /// violated entry is the one reported.
    pub validators: Vec<RowValidator>,
    /// File uploads this write claims (spec 008), one entry per declared file
    /// column that received a value.
    pub file_claims: Vec<FileClaim>,
    pub output: MutationOutput,
}

#[derive(Debug, Clone, Serialize)]
pub struct NestedObjectInsert {
    pub relationship_name: String,
    pub table: Table,
    /// (parent column, child column) pairs.
    pub column_mapping: Vec<(String, String)>,
    /// Child insertion columns supplied by the user, excluding mapped columns.
    pub columns: Vec<(String, String)>,
    /// Child row values aligned with `columns`.
    pub row: Vec<Option<Scalar>>,
    pub check: Option<BoolExp>,
    pub check_path: String,
    pub validators: Vec<RowValidator>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OnConflict {
    pub constraint: String,
    pub update_columns: Vec<String>,
    /// Condition over the existing row for DO UPDATE.
    pub predicate: Option<BoolExp>,
    /// Update-permission presets applied on conflict.
    pub set_ops: Vec<SetOp>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpdateMutation {
    pub table: Table,
    pub sets: Vec<SetOp>,
    /// User where AND permission filter.
    pub predicate: Option<BoolExp>,
    /// The role's post-update check expression.
    pub check: Option<BoolExp>,
    /// Error path reported on check violation.
    pub check_path: String,
    /// Ordered per-role value validators over the updated rows.
    pub validators: Vec<RowValidator>,
    /// File uploads this write claims (spec 008).
    pub file_claims: Vec<FileClaim>,
    pub output: MutationOutput,
}

#[derive(Debug, Clone, Serialize)]
pub enum SetOp {
    Set {
        column: String,
        pg_type: String,
        value: Scalar,
    },
    Inc {
        column: String,
        pg_type: String,
        value: Scalar,
    },
    JsonbAppend {
        column: String,
        value: Scalar,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct DeleteMutation {
    pub table: Table,
    pub predicate: Option<BoolExp>,
    /// Evaluated over the rows this delete removed.
    ///
    /// A delete has no `check` in the Donat permission format — there is no
    /// row afterwards to check — so nothing a *deployment* writes lands here.
    /// What does is the authorization the engine adds: the in-tenant grant for
    /// the delete action, and whether the tenant is still being served. Both
    /// are row-independent, and putting them here rather than in the predicate
    /// is the difference between a caller being refused and a caller quietly
    /// removing nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<BoolExp>,
    /// Error path reported on check violation.
    pub check_path: String,
    /// The plan entitlement these rows release, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota: Option<Box<QuotaConsumption>>,
    pub output: MutationOutput,
}

/// Moving one upload from 'pending' to 'claimed', inside the same statement as
/// the write that stores its id.
///
/// The gate is intentionally all-or-nothing and reports one message for every
/// cause — unknown id, already claimed, expired, another column, another
/// session — so a caller cannot use the refusal to probe other sessions'
/// uploads.
#[derive(Debug, Clone, Serialize)]
pub struct FileClaim {
    /// `<schema>.<table>.<column>` of the declaring attachment.
    pub attachment: String,
    /// The upload ids submitted for this column, already deduplicated.
    pub upload_ids: Vec<String>,
    /// The requesting role, which must match the row that minted the upload.
    pub role: String,
    /// The requesting session identity, or None for a session without one.
    pub session_key: Option<String>,
    pub error_path: String,
    pub message: String,
}

/// Minting one upload URL: insert a 'pending' row and return the signed URL the
/// database builds for it, in one statement.
#[derive(Debug, Clone, Serialize)]
pub struct FileUploadRequest {
    /// Engine-chosen id. It is supplied by the caller of the planner so the
    /// statement stays deterministic and snapshot-testable.
    pub upload_id: String,
    pub attachment: String,
    pub backend: String,
    pub object_key: String,
    pub file_name: String,
    pub media_type: String,
    pub declared_bytes: i64,
    /// Set at request time for backends that enforce the length themselves
    /// (a presigned PUT signed over content-length); left None when the bytes
    /// must still be measured by the engine.
    pub byte_size: Option<i64>,
    pub role: String,
    pub session_key: Option<String>,
    pub expires_at_epoch: i64,
    /// Unclaimed uploads this session may hold, and how many it may mint per
    /// minute. Both are counted inside the statement, so the refusal costs one
    /// round trip and cannot race with a concurrent request.
    pub max_pending_per_session: u32,
    pub max_per_minute_per_session: u32,
    pub limit_message: String,
    pub error_path: String,
    /// The upload URL expression, with `{row}` for the inserted row's alias.
    pub url_sql: String,
    /// The completion URL expression, or None when the backend needs no
    /// completion call. Same placeholder.
    pub complete_url_sql: Option<String>,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub fields: Vec<FileUploadOutput>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileUploadOutput {
    pub alias: String,
    pub field: FileUploadField,
}

#[derive(Debug, Clone, Serialize)]
pub enum FileUploadField {
    Id,
    Url,
    Method,
    Headers,
    CompleteUrl,
    ExpiresAt,
    Typename { value: String },
}

/// What a mutation returns.
#[derive(Debug, Clone, Serialize)]
pub enum MutationOutput {
    /// `{ affected_rows, returning [...] }` in selection order.
    Response(Vec<MutationResponseField>),
    /// `<t>_by_pk` / `insert_<t>_one`: the (nullable) row itself.
    SingleRow(Vec<OutputField>),
}

#[derive(Debug, Clone, Serialize)]
pub enum MutationResponseField {
    AffectedRows {
        alias: String,
    },
    Returning {
        alias: String,
        fields: Vec<OutputField>,
    },
    Typename {
        alias: String,
        value: String,
    },
}

/// A remote-schema join resolved after local execution: for each row,
/// run `query` against the remote schema with variables taken from the
/// row's hidden columns, then graft the response under the field alias.
#[derive(Debug, Clone, Serialize)]
pub struct RemoteJoinSpec {
    pub schema: String,
    /// Operation with variable definitions, e.g.
    /// `query($v0: Int!) { message(id: $v0) { name } }`.
    pub query: String,
    /// (variable name, hidden row key) pairs.
    pub variables: Vec<(String, String)>,
    /// The remote root field whose value is grafted.
    pub root_field: String,
}

/// A literal that reaches SQL. Session variables are substituted by the
/// planner before the IR is final, so sqlgen only ever sees literals.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub enum Scalar {
    Json(serde_json::Value),
}

impl Scalar {
    pub fn as_json(&self) -> &serde_json::Value {
        match self {
            Scalar::Json(v) => v,
        }
    }
}
