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

use std::collections::HashMap;

use donat_catalog_types::{Catalog, ColumnInfo, TableInfo};
use donat_metadata::{Aggregate, Cube, MemberKind, Metadata, QualifiedTable, TableEntry};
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
    /// (column on the table left, column on the table reached). Read by the
    /// planner; the deploy-time proof only needs where a hop leads.
    #[allow(dead_code)]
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
            if !ctx.column_allowed(&resolved.column.name) {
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
                if !role_ctx.column_allowed(&column) {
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
    for cube in &metadata.cubes {
        let Some((source, _)) = donat_metadata::cube_table(metadata, cube) else {
            continue;
        };
        let Some(catalog) = catalogs.get(&source.name) else {
            continue;
        };
        let planner = Planner::for_source(metadata, source, catalog);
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
    errors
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
                ],
                vec![fk("country_id", "country")],
            ),
            table(
                "country",
                vec![col("id", "int4"), col("name", "text")],
                vec![],
            ),
        ] {
            tables.insert(format!("public.{}", info.name), info);
        }
        HashMap::from([(
            "default".to_string(),
            Catalog {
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
        serde_json::from_value(json!({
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
                    }
                ]
            }],
            "inherited_roles": [
                { "role_name": "member", "role_set": ["customer", "analyst"] }
            ],
            "mcp": { "metrics": { "permissions": ["manager", "customer", "analyst", "member"] } },
            "cubes": cubes,
        }))
        .expect("fixture metadata")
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
}
