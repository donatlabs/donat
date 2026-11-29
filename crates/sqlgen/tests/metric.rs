//! A declared metric as one statement.
//!
//! A `RootField::Metric` is grouped aggregates over one table. These tests
//! build the IR by hand and pin the statement it becomes: where the role's row
//! filter and the tenant predicate sit (in the innermost select, before
//! anything is aggregated), how a related value carries its own table's
//! predicate, how a time bucket is taken on a wall-clock value in a declared
//! zone, how the row cap is probed inside the statement, and that every
//! identifier and literal goes through the quoting helpers.
//!
//! The last tests run statements against Postgres, because a snapshot shows
//! what was written and only a database shows that it is a statement and what
//! it returns.

use donat_ir::*;
use donat_sqlgen::{operation_to_sql, operation_to_sql_opts};
use serde_json::{Value as Json, json};

fn table(schema: &str, name: &str) -> Table {
    Table {
        schema: schema.into(),
        name: name.into(),
    }
}

fn column(name: &str, pg_type: &str) -> MetricValue {
    MetricValue::Column {
        column: name.into(),
        pg_type: pg_type.into(),
        guard: None,
        wall_clock: None,
    }
}

fn time(name: &str, pg_type: &str, wall_clock: WallClock) -> MetricValue {
    MetricValue::Column {
        column: name.into(),
        pg_type: pg_type.into(),
        guard: None,
        wall_clock: Some(wall_clock),
    }
}

fn eq(column: &str, pg_type: &str, value: Json) -> BoolExp {
    BoolExp::Compare {
        column: column.into(),
        pg_type: pg_type.into(),
        op: CompareOp::Eq(Scalar::Json(value)),
    }
}

fn group(alias: &str, value: usize, pg_type: &str) -> MetricGroup {
    MetricGroup {
        alias: alias.into(),
        value,
        bucket: None,
        pg_type: pg_type.into(),
    }
}

fn bucket(alias: &str, value: usize, grain: TimeGrain) -> MetricGroup {
    MetricGroup {
        alias: alias.into(),
        value,
        bucket: Some(grain),
        pg_type: "timestamp".into(),
    }
}

fn aggregate(
    alias: &str,
    function: MetricFunction,
    input: Option<usize>,
    pg_type: &str,
) -> MetricMeasure {
    MetricMeasure::Aggregate {
        alias: alias.into(),
        function,
        input,
        filter: None,
        pg_type: pg_type.into(),
    }
}

fn asc(output: usize) -> MetricOrder {
    MetricOrder {
        output,
        direction: OrderDirection::Asc,
        nulls: NullsOrder::Last,
    }
}

/// Descending as the planner writes it: nulls last, so that a group with no
/// value for a measure is never the top of a top-N.
fn desc(output: usize) -> MetricOrder {
    MetricOrder {
        output,
        direction: OrderDirection::Desc,
        nulls: NullsOrder::Last,
    }
}

/// A metric over `public.sale` with nothing in it yet.
fn sale(schema: &str) -> MetricQuery {
    MetricQuery {
        table: table(schema, "sale"),
        predicate: None,
        values: vec![],
        row_filter: None,
        groups: vec![],
        measures: vec![],
        order_by: vec![],
        limit: 1000,
        offset: 0,
    }
}

fn sql(query: MetricQuery) -> String {
    operation_to_sql(&[RootField::Metric {
        alias: "metric".into(),
        query,
    }])
}

/// `revenue` and `sale_count`, with no grouping.
fn revenue_and_count(schema: &str) -> MetricQuery {
    MetricQuery {
        values: vec![column("amount", "numeric")],
        measures: vec![
            aggregate("revenue", MetricFunction::Sum, Some(0), "numeric"),
            aggregate("sale_count", MetricFunction::Count, None, "int8"),
        ],
        ..sale(schema)
    }
}

#[test]
fn metric_measures_only() {
    let sql = sql(revenue_and_count("public"));
    assert!(!sql.contains("GROUP BY"), "no group is no GROUP BY: {sql}");
    assert!(
        sql.contains(r#"row_number() OVER () AS "n""#),
        "nothing to order by: {sql}"
    );
    insta::assert_snapshot!(sql);
}

/// Revenue by month in New York, over a `timestamptz` column.
fn by_month_in_new_york(schema: &str) -> MetricQuery {
    MetricQuery {
        values: vec![
            time(
                "sold_at",
                "timestamptz",
                WallClock::TimestampTz {
                    zone: "America/New_York".into(),
                },
            ),
            column("amount", "numeric"),
        ],
        groups: vec![bucket("sold_at__month", 0, TimeGrain::Month)],
        measures: vec![
            aggregate("revenue", MetricFunction::Sum, Some(1), "numeric"),
            aggregate("sale_count", MetricFunction::Count, None, "int8"),
        ],
        order_by: vec![asc(0)],
        ..sale(schema)
    }
}

#[test]
fn metric_time_bucket_timestamptz_zone() {
    let sql = sql(by_month_in_new_york("public"));
    // The zone is written into the statement, so the bucket does not depend
    // on the session's or the server's.
    assert!(
        sql.contains(r#"("_t0"."sold_at" AT TIME ZONE 'America/New_York') AS "v0""#),
        "{sql}"
    );
    assert!(sql.contains(r#"date_trunc('month', "_t1"."v0")"#), "{sql}");
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_time_bucket_date_cast() {
    let sql = sql(MetricQuery {
        values: vec![
            time("sold_on", "date", WallClock::Date),
            column("amount", "numeric"),
        ],
        groups: vec![bucket("sold_on__month", 0, TimeGrain::Month)],
        measures: vec![aggregate(
            "revenue",
            MetricFunction::Sum,
            Some(1),
            "numeric",
        )],
        order_by: vec![asc(0)],
        ..sale("public")
    });
    // A date is bucketed as the timestamp of its midnight, with no zone. It
    // is projected as itself and cast where it is grouped.
    assert!(sql.contains(r#""_t0"."sold_on" AS "v0""#), "{sql}");
    assert!(
        sql.contains(r#"date_trunc('month', ("_t1"."v0")::timestamp) AS "o0""#),
        "{sql}"
    );
    assert!(!sql.contains("AT TIME ZONE"), "{sql}");
    insta::assert_snapshot!(sql);
}

/// The role's row filter on `region`, as a relationship hop carries it.
fn region_hop(schema: &str, predicate: Option<BoolExp>) -> MetricHop {
    MetricHop {
        table: table(schema, "region"),
        join: vec![("region_id".into(), "id".into())],
        predicate,
    }
}

/// Revenue by the name of the sale's region.
fn by_region(schema: &str, region_predicate: Option<BoolExp>) -> MetricQuery {
    MetricQuery {
        values: vec![
            MetricValue::Related {
                hops: vec![region_hop(schema, region_predicate)],
                column: "name".into(),
                pg_type: "text".into(),
                guard: None,
                wall_clock: None,
            },
            column("amount", "numeric"),
        ],
        groups: vec![group("region", 0, "text")],
        measures: vec![aggregate(
            "revenue",
            MetricFunction::Sum,
            Some(1),
            "numeric",
        )],
        order_by: vec![asc(0)],
        ..sale(schema)
    }
}

#[test]
fn metric_related_dimension_carries_remote_predicate() {
    let sql = sql(MetricQuery {
        predicate: Some(eq("customer_id", "text", json!("c1"))),
        ..by_region("public", Some(eq("code", "text", json!("N-7"))))
    });
    // The related value is one correlated scalar subquery, under the related
    // table's own predicate: a region the role cannot see is a null group.
    assert!(
        sql.contains(
            r#"(SELECT "_t1"."name" FROM "public"."region" AS "_t1" WHERE "_t1"."id" = "_t0"."region_id" AND "_t1"."code" = ('N-7')::"text" LIMIT 1) AS "v0""#
        ),
        "{sql}"
    );
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_two_hop_dimension() {
    let sql = sql(MetricQuery {
        values: vec![MetricValue::Related {
            hops: vec![
                region_hop("public", Some(eq("code", "text", json!("N-7")))),
                MetricHop {
                    table: table("public", "country"),
                    join: vec![("country_id".into(), "id".into())],
                    predicate: Some(eq("visible", "bool", json!(true))),
                },
            ],
            column: "name".into(),
            pg_type: "text".into(),
            guard: None,
            wall_clock: None,
        }],
        groups: vec![group("country", 0, "text")],
        measures: vec![aggregate("sale_count", MetricFunction::Count, None, "int8")],
        order_by: vec![asc(0)],
        ..sale("public")
    });
    // Each hop is nested in the one before it and filtered by its own table's
    // predicate.
    assert!(
        sql.contains(
            r#"(SELECT (SELECT "_t2"."name" FROM "public"."country" AS "_t2" WHERE "_t2"."id" = "_t1"."country_id" AND "_t2"."visible" = TRUE LIMIT 1) FROM "public"."region" AS "_t1" WHERE "_t1"."id" = "_t0"."region_id" AND "_t1"."code" = ('N-7')::"text" LIMIT 1)"#
        ),
        "{sql}"
    );
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_inherited_guard() {
    // An inherited role reads `customer_id` through one parent only: on rows
    // that parent cannot see, the value is null before it is grouped or
    // counted.
    let guard = eq("customer_id", "text", json!("c1"));
    let sql = sql(MetricQuery {
        predicate: Some(BoolExp::Or(vec![
            eq("customer_id", "text", json!("c1")),
            eq("status", "text", json!("delivered")),
        ])),
        values: vec![
            MetricValue::Column {
                column: "customer_id".into(),
                pg_type: "text".into(),
                guard: Some(guard.clone()),
                wall_clock: None,
            },
            MetricValue::Related {
                hops: vec![region_hop("public", None)],
                column: "code".into(),
                pg_type: "text".into(),
                guard: Some(eq("public", "bool", json!(true))),
                wall_clock: None,
            },
        ],
        groups: vec![group("customer", 0, "text")],
        measures: vec![aggregate(
            "codes",
            MetricFunction::CountDistinct,
            Some(1),
            "int8",
        )],
        order_by: vec![asc(0)],
        ..sale("public")
    });
    assert!(
        sql.contains(
            r#"CASE WHEN "_t0"."customer_id" = ('c1')::"text" THEN "_t0"."customer_id" ELSE NULL END AS "v0""#
        ),
        "{sql}"
    );
    // A related column's guard is evaluated on the related row.
    assert!(
        sql.contains(
            r#"SELECT CASE WHEN "_t1"."public" = TRUE THEN "_t1"."code" ELSE NULL END FROM "public"."region" AS "_t1""#
        ),
        "{sql}"
    );
    insta::assert_snapshot!(sql);
}

/// `big_sales` counts the sales of more than one unit; `average_sale` is
/// revenue over the count of sales.
fn filtered_and_ratio(schema: &str) -> MetricQuery {
    let revenue = aggregate("revenue", MetricFunction::Sum, Some(0), "numeric");
    let sale_count = aggregate("sale_count", MetricFunction::Count, None, "int8");
    MetricQuery {
        values: vec![
            column("amount", "numeric"),
            MetricValue::Condition(BoolExp::Compare {
                column: "quantity".into(),
                pg_type: "int4".into(),
                op: CompareOp::Gt(Scalar::Json(json!(1))),
            }),
        ],
        measures: vec![
            MetricMeasure::Aggregate {
                alias: "big_sales".into(),
                function: MetricFunction::Count,
                input: None,
                filter: Some(1),
                pg_type: "int8".into(),
            },
            MetricMeasure::Ratio {
                alias: "average_sale".into(),
                numerator: Box::new(revenue),
                denominator: Box::new(sale_count),
            },
        ],
        ..sale(schema)
    }
}

#[test]
fn metric_filtered_measure_and_ratio() {
    let sql = sql(filtered_and_ratio("public"));
    // The filter is a boolean projected per row and narrows inside the
    // aggregate; it never widens what the predicate admitted.
    assert!(
        sql.contains(r#"("_t0"."quantity" > (1)::"int4") AS "v1""#),
        "{sql}"
    );
    assert!(
        sql.contains(r#"count(*) FILTER (WHERE "_t1"."v1") AS "o0""#),
        "{sql}"
    );
    // Two counts would divide as integers, and a zero denominator would fail
    // the statement.
    assert!(
        sql.contains(r#"(sum("_t1"."v0"))::numeric / NULLIF((count(*))::numeric, 0) AS "o1""#),
        "{sql}"
    );
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_count_distinct() {
    let sql = sql(MetricQuery {
        values: vec![column("customer_id", "text"), column("region_id", "int4")],
        measures: vec![
            aggregate("customers", MetricFunction::CountDistinct, Some(0), "int8"),
            aggregate("with_region", MetricFunction::Count, Some(1), "int8"),
            aggregate("first_customer", MetricFunction::Min, Some(0), "text"),
            aggregate("last_region", MetricFunction::Max, Some(1), "int4"),
            aggregate("mean_region", MetricFunction::Avg, Some(1), "numeric"),
        ],
        ..sale("public")
    });
    assert!(
        sql.contains(r#"count(DISTINCT "_t1"."v0") AS "o0""#),
        "{sql}"
    );
    assert!(sql.contains(r#"count("_t1"."v1") AS "o1""#), "{sql}");
    insta::assert_snapshot!(sql);
}

/// Sales per status, most first, one row asked for.
fn top_status(schema: &str, limit: u64, offset: u64) -> MetricQuery {
    MetricQuery {
        values: vec![column("status", "text")],
        groups: vec![group("status", 0, "text")],
        measures: vec![aggregate("sale_count", MetricFunction::Count, None, "int8")],
        // The order asked for, then the tie-break the planner adds: every
        // remaining group, ascending.
        order_by: vec![desc(1), asc(0)],
        limit,
        offset,
        ..sale(schema)
    }
}

#[test]
fn metric_order_ties_and_probe() {
    let sql = sql(top_status("public", 1, 0));
    // One row more than the cap is asked for; the cap trims what is returned
    // and decides `truncated`, all inside the statement.
    assert!(sql.contains("LIMIT 2 OFFSET 0"), "{sql}");
    assert!(sql.contains(r#"FILTER (WHERE "_t3"."n" <= 1)"#), "{sql}");
    assert!(sql.contains("'truncated', count(*) > 1"), "{sql}");
    // The same order three times: the page, the numbering, the aggregation.
    assert!(
        sql.contains("ORDER BY 2 DESC NULLS LAST, 1 ASC NULLS LAST LIMIT"),
        "{sql}"
    );
    assert!(
        sql.contains(
            r#"row_number() OVER (ORDER BY "_t2"."o1" DESC NULLS LAST, "_t2"."o0" ASC NULLS LAST) AS "n""#
        ),
        "{sql}"
    );
    assert!(
        sql.contains(r#"json_agg("_t3"."j" ORDER BY "_t3"."n")"#),
        "{sql}"
    );
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_offset() {
    let sql = sql(top_status("public", 1, 1));
    assert!(sql.contains("LIMIT 2 OFFSET 1"), "{sql}");
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_zero_limit_probes_one_row() {
    let sql = sql(top_status("public", 0, 0));
    assert!(sql.contains("LIMIT 1 OFFSET 0"), "{sql}");
    assert!(sql.contains(r#"FILTER (WHERE "_t3"."n" <= 0)"#), "{sql}");
    assert!(sql.contains("'truncated', count(*) > 0"), "{sql}");
}

/// A request filter over a projected value: `status` contains a literal `50%`.
fn like_filter(pattern: &str) -> BoolExp {
    BoolExp::Compare {
        column: MetricQuery::slot(0),
        pg_type: "text".into(),
        op: CompareOp::Like(Scalar::Json(json!(pattern))),
    }
}

#[test]
fn metric_like_is_escaped() {
    // The planner escapes `\`, `%` and `_` before it adds the wildcards; the
    // statement carries the pattern as a quoted literal, backslashes as
    // written.
    let sql = sql(MetricQuery {
        values: vec![column("status", "text"), column("amount", "numeric")],
        row_filter: Some(like_filter(r"%50\%%")),
        measures: vec![aggregate(
            "revenue",
            MetricFunction::Sum,
            Some(1),
            "numeric",
        )],
        ..sale("public")
    });
    assert!(
        sql.contains(r#""_t1"."v0" LIKE ('%50\%%')::"text""#),
        "{sql}"
    );
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_request_filters_are_written_outside_the_predicate() {
    // The role's filter and the tenant are the innermost WHERE; what the
    // request asked to filter by is written outside it, over projected
    // values, and can only narrow. This proves where the text is, not where
    // Postgres evaluates it — the selects are flattened, and a filter on the
    // base table runs as the table is scanned. That a filter never runs on a
    // row the predicate hides is proved by executing statements:
    // `a_request_filter_never_runs_on_a_row_the_predicate_hides`.
    let sql = sql(MetricQuery {
        predicate: Some(BoolExp::And(vec![
            eq("customer_id", "text", json!("c1")),
            eq(
                "tenant_id",
                "uuid",
                json!("7b0a5c8e-0000-4000-8000-000000000001"),
            ),
        ])),
        values: vec![
            column("status", "text"),
            time(
                "sold_at",
                "timestamptz",
                WallClock::TimestampTz { zone: "UTC".into() },
            ),
            column("amount", "numeric"),
        ],
        row_filter: Some(BoolExp::And(vec![
            BoolExp::Compare {
                column: MetricQuery::slot(0),
                pg_type: "text".into(),
                op: CompareOp::In(vec![
                    Scalar::Json(json!("delivered")),
                    Scalar::Json(json!("placed")),
                ]),
            },
            // A date range is half-open on the wall-clock value.
            BoolExp::Compare {
                column: MetricQuery::slot(1),
                pg_type: "timestamp".into(),
                op: CompareOp::Gte(Scalar::Json(json!("2024-02-01"))),
            },
            BoolExp::Compare {
                column: MetricQuery::slot(1),
                pg_type: "timestamp".into(),
                op: CompareOp::Lt(Scalar::Json(json!("2024-02-10"))),
            },
        ])),
        groups: vec![bucket("sold_at_utc__day", 1, TimeGrain::Day)],
        measures: vec![aggregate(
            "revenue",
            MetricFunction::Sum,
            Some(2),
            "numeric",
        )],
        order_by: vec![asc(0)],
        ..sale("public")
    });
    let inner = sql
        .find(r#"FROM "public"."sale" AS "_t0" WHERE ("_t0"."customer_id" = ('c1')::"text" AND "_t0"."tenant_id" = ('7b0a5c8e-0000-4000-8000-000000000001')::"uuid") OFFSET 0) AS "_t1""#)
        .unwrap_or_else(|| panic!("the permission predicate is the innermost WHERE: {sql}"));
    // A range on a zoned value converts it, and a conversion can raise: under
    // a predicate the innermost select is fenced, so the filters run on the
    // rows it admitted and on no other.
    let outer = sql
        .find(r#"WHERE ("_t1"."v0" IN (('delivered')::"text", ('placed')::"text") AND "_t1"."v1" >= ('2024-02-01')::"timestamp" AND "_t1"."v1" < ('2024-02-10')::"timestamp") GROUP BY 1"#)
        .unwrap_or_else(|| panic!("the request filters sit outside it: {sql}"));
    assert!(inner < outer, "{sql}");
    insta::assert_snapshot!(sql);
}

#[test]
fn metric_identifiers_are_quoted() {
    let sql = sql(MetricQuery {
        table: table(r#"sch"ema"#, r#"ta"ble"#),
        values: vec![
            column(r#"a"b"#, "text"),
            MetricValue::Related {
                hops: vec![MetricHop {
                    table: table("public", r#"re"gion"#),
                    join: vec![(r#"fk"col"#.into(), r#"pk"col"#.into())],
                    predicate: None,
                }],
                column: r#"na"me"#.into(),
                pg_type: "text".into(),
                guard: None,
                wall_clock: None,
            },
        ],
        // A member name is a JSON key, never an identifier.
        groups: vec![group("it's", 0, "text"), group(r#"na"me"#, 1, "text")],
        measures: vec![aggregate(r#"co"unt"#, MetricFunction::Count, None, "int8")],
        order_by: vec![asc(0), asc(1)],
        ..sale("public")
    });
    for quoted in [
        r#"FROM "sch""ema"."ta""ble" AS "_t0""#,
        r#""_t0"."a""b" AS "v0""#,
        r#"FROM "public"."re""gion" AS "_t1" WHERE "_t1"."pk""col" = "_t0"."fk""col""#,
        r#"SELECT "_t1"."na""me" FROM"#,
        r#"json_build_object('it''s', "_t3"."o0", 'na"me', "_t3"."o1", 'co"unt', "_t3"."o2")"#,
    ] {
        assert!(sql.contains(quoted), "missing {quoted} in: {sql}");
    }
}

#[test]
fn metric_literals_go_through_quote_lit() {
    let attack = "x' OR '1'='1";
    let sql = sql(MetricQuery {
        predicate: Some(eq("customer_id", "text", json!(attack))),
        values: vec![
            time(
                "sold_at",
                "timestamptz",
                WallClock::TimestampTz {
                    // The loader only admits an IANA name; the renderer quotes
                    // whatever it is handed all the same.
                    zone: "UTC' ; DROP TABLE sale --".into(),
                },
            ),
            column("status", "text"),
        ],
        row_filter: Some(BoolExp::And(vec![
            // A date-range bound carrying a quote.
            BoolExp::Compare {
                column: MetricQuery::slot(0),
                pg_type: "timestamp".into(),
                op: CompareOp::Gte(Scalar::Json(json!("2024-01-01'; DROP TABLE sale; --"))),
            },
            BoolExp::Compare {
                column: MetricQuery::slot(1),
                pg_type: "text".into(),
                op: CompareOp::Eq(Scalar::Json(json!(attack))),
            },
        ])),
        measures: vec![aggregate("sale_count", MetricFunction::Count, None, "int8")],
        ..sale("public")
    });
    assert!(
        sql.contains(r#""_t0"."customer_id" = ('x'' OR ''1''=''1')::"text""#),
        "{sql}"
    );
    assert!(
        sql.contains(r#""_t1"."v1" = ('x'' OR ''1''=''1')::"text""#),
        "{sql}"
    );
    assert!(
        sql.contains(r#">= ('2024-01-01''; DROP TABLE sale; --')::"timestamp""#),
        "{sql}"
    );
    assert!(
        sql.contains(r#"AT TIME ZONE 'UTC'' ; DROP TABLE sale --'"#),
        "{sql}"
    );
    // Every single quote in the statement is part of a doubled pair or opens
    // or closes a literal: an odd count would be an unterminated one.
    assert_eq!(sql.matches('\'').count() % 2, 0, "{sql}");
}

#[test]
fn metric_stringifies_wide_numbers_on_request() {
    let query = MetricQuery {
        values: vec![column("id", "int8"), column("amount", "numeric")],
        groups: vec![group("id", 0, "int8")],
        measures: vec![
            aggregate("revenue", MetricFunction::Sum, Some(1), "numeric"),
            aggregate("units", MetricFunction::Max, Some(0), "int4"),
        ],
        order_by: vec![asc(0)],
        ..sale("public")
    };
    let root = [RootField::Metric {
        alias: "metric".into(),
        query,
    }];
    let plain = operation_to_sql(&root);
    assert!(
        plain.contains(r#"'id', "_t2"."o0", 'revenue', "_t2"."o1", 'units', "_t2"."o2""#),
        "{plain}"
    );
    let stringified = operation_to_sql_opts(&root, true);
    assert!(
        stringified.contains(
            r#"'id', ("_t2"."o0")::text, 'revenue', ("_t2"."o1")::text, 'units', "_t2"."o2""#
        ),
        "{stringified}"
    );
}

#[test]
fn a_metric_shares_a_statement_with_other_roots() {
    let sql = operation_to_sql(&[
        RootField::Typename {
            alias: "__typename".into(),
            value: "query_root".into(),
        },
        RootField::Metric {
            alias: "first".into(),
            query: revenue_and_count("public"),
        },
        RootField::Metric {
            alias: "second".into(),
            query: top_status("public", 5, 0),
        },
    ]);
    assert!(
        sql.starts_with("SELECT json_build_object('__typename', "),
        "{sql}"
    );
    assert_eq!(sql.matches(" AS root").count(), 1, "{sql}");
    // Aliases are drawn from one counter, so two metrics never share one.
    assert!(
        sql.contains(r#"AS "_t0""#) && sql.contains(r#"AS "_t4""#),
        "{sql}"
    );
    assert_eq!(sql.matches(r#"AS "_t0""#).count(), 1, "{sql}");
}

// ---------------------------------------------------------------- execution

fn postgres_client() -> postgres::Client {
    let pg_url = std::env::var("PG_URL")
        .unwrap_or_else(|_| "postgresql://postgres:postgres@127.0.0.1:15433/postgres".to_owned());
    postgres::Client::connect(&pg_url, postgres::NoTls)
        .expect("Postgres must be available for metric SQL execution")
}

/// The sales of the conformance deployment, in tables only this transaction
/// sees. Sale 2 is 23:30 on 31 January in New York and 04:30 on 1 February in
/// UTC.
const SALES: &str = "
CREATE TEMP TABLE region (id int PRIMARY KEY, name text NOT NULL, code text NOT NULL) ON COMMIT DROP;
INSERT INTO region VALUES (1, 'North', 'N-7'), (2, 'South', 'S-3');
CREATE TEMP TABLE sale (
  id int PRIMARY KEY, customer_id text NOT NULL, region_id int REFERENCES region,
  status text NOT NULL, amount numeric(10,2) NOT NULL, quantity int NOT NULL,
  sold_at timestamptz NOT NULL, sold_on date NOT NULL) ON COMMIT DROP;
INSERT INTO sale VALUES
  (1, 'c1', 1,    'delivered', 100.00, 1, '2024-01-15T10:00:00Z', '2024-01-15'),
  (2, 'c1', 2,    'delivered',  50.00, 2, '2024-02-01T04:30:00Z', '2024-01-31'),
  (3, 'c2', 1,    'cancelled',  30.00, 1, '2024-02-10T12:00:00Z', '2024-02-10'),
  (4, 'c2', NULL, 'delivered',  20.00, 4, '2024-03-05T09:00:00Z', '2024-03-05'),
  (5, 'c3', 2,    'placed',     70.50, 1, '2024-03-20T18:00:00Z', '2024-03-20');
";

/// The database's own message, which `postgres::Error`'s display hides.
fn db_message(error: &postgres::Error) -> String {
    error
        .as_db_error()
        .map_or_else(|| error.to_string(), |db| db.message().to_string())
}

/// Run metric queries over the sales, under a session zone that is neither of
/// the zones a cube declares, and return each one's result.
fn run(queries: Vec<MetricQuery>) -> Vec<Json> {
    run_over("", queries)
}

/// As [`run`], after `more` has been executed over the sales.
fn run_over(more: &str, queries: Vec<MetricQuery>) -> Vec<Json> {
    let mut client = postgres_client();
    let mut tx = client.transaction().expect("begin");
    tx.batch_execute(SALES).expect("create the sales");
    tx.batch_execute(more).expect("change the sales");
    // If a bucket or a rendered value depended on the session's zone, this
    // would move it.
    tx.batch_execute("SET LOCAL TimeZone = 'Asia/Tokyo'")
        .expect("set a session zone");
    queries
        .into_iter()
        .map(|query| {
            let sql = sql(query);
            let row = tx
                .query_one(&format!("SELECT ({sql})::text"), &[])
                .unwrap_or_else(|error| {
                    panic!("the statement must run: {}\n{sql}", db_message(&error))
                });
            let text: String = row.get(0);
            let root: Json = serde_json::from_str(&text).expect("the root is JSON");
            root["metric"].clone()
        })
        .collect()
}

/// A temporary table lives in the session's own schema.
const TEMP: &str = "pg_temp";

#[test]
fn the_statement_counts_over_the_rows_it_was_given() {
    let results = run(vec![
        revenue_and_count(TEMP),
        filtered_and_ratio(TEMP),
        MetricQuery {
            values: vec![column("customer_id", "text")],
            measures: vec![aggregate(
                "customers",
                MetricFunction::CountDistinct,
                Some(0),
                "int8",
            )],
            ..sale(TEMP)
        },
        // The role's filter is applied before anything is aggregated.
        MetricQuery {
            predicate: Some(eq("customer_id", "text", json!("c1"))),
            ..by_region(TEMP, None)
        },
        // No visible row at all: one row, a zero count and a null sum.
        MetricQuery {
            predicate: Some(eq("customer_id", "text", json!("nobody"))),
            ..revenue_and_count(TEMP)
        },
    ]);
    assert_eq!(
        results,
        [
            json!({ "rows": [{ "revenue": 270.5, "sale_count": 5 }], "truncated": false }),
            json!({ "rows": [{ "big_sales": 2, "average_sale": 54.1 }], "truncated": false }),
            json!({ "rows": [{ "customers": 3 }], "truncated": false }),
            json!({
                "rows": [
                    { "region": "North", "revenue": 100.0 },
                    { "region": "South", "revenue": 50.0 }
                ],
                "truncated": false
            }),
            json!({ "rows": [{ "revenue": null, "sale_count": 0 }], "truncated": false }),
        ]
    );
}

#[test]
fn a_month_is_the_month_of_the_declared_zone() {
    let utc = MetricQuery {
        values: vec![
            time(
                "sold_at",
                "timestamptz",
                WallClock::TimestampTz { zone: "UTC".into() },
            ),
            column("amount", "numeric"),
        ],
        ..by_month_in_new_york(TEMP)
    };
    let by_date = MetricQuery {
        values: vec![
            time("sold_on", "date", WallClock::Date),
            column("amount", "numeric"),
        ],
        ..by_month_in_new_york(TEMP)
    };
    let month = |month: &str, revenue: f64, count: u64| json!({ "sold_at__month": format!("2024-{month}-01T00:00:00"), "revenue": revenue, "sale_count": count });
    let results = run(vec![by_month_in_new_york(TEMP), utc, by_date]);
    assert_eq!(
        results,
        [
            // Sale 2 is still January in New York.
            json!({ "rows": [month("01", 150.0, 2), month("02", 30.0, 1), month("03", 90.5, 2)], "truncated": false }),
            // And already February in UTC.
            json!({ "rows": [month("01", 100.0, 1), month("02", 80.0, 2), month("03", 90.5, 2)], "truncated": false }),
            // A date has no zone: it is in the month it says.
            json!({ "rows": [month("01", 150.0, 2), month("02", 30.0, 1), month("03", 90.5, 2)], "truncated": false }),
        ]
    );
}

#[test]
fn a_hidden_related_row_is_a_null_group_and_nulls_sort_last() {
    let results = run(vec![
        by_region(TEMP, None),
        // The role sees only the northern region: the southern sales fall
        // into the null group with the sale that has no region.
        by_region(TEMP, Some(eq("code", "text", json!("N-7")))),
    ]);
    assert_eq!(
        results,
        [
            json!({
                "rows": [
                    { "region": "North", "revenue": 130.0 },
                    { "region": "South", "revenue": 120.5 },
                    { "region": null, "revenue": 20.0 }
                ],
                "truncated": false
            }),
            json!({
                "rows": [
                    { "region": "North", "revenue": 130.0 },
                    { "region": null, "revenue": 140.5 }
                ],
                "truncated": false
            }),
        ]
    );
}

#[test]
fn the_cap_trims_and_says_so_and_a_page_is_a_page() {
    let results = run(vec![
        top_status(TEMP, 1, 0),
        // `cancelled` and `placed` tie on one sale each; the tie is broken by
        // the status, so the second page is always the same row.
        top_status(TEMP, 1, 1),
        top_status(TEMP, 1, 2),
        top_status(TEMP, 3, 0),
        top_status(TEMP, 0, 0),
        top_status(TEMP, 5, 3),
    ]);
    assert_eq!(
        results,
        [
            json!({ "rows": [{ "status": "delivered", "sale_count": 3 }], "truncated": true }),
            json!({ "rows": [{ "status": "cancelled", "sale_count": 1 }], "truncated": true }),
            json!({ "rows": [{ "status": "placed", "sale_count": 1 }], "truncated": false }),
            json!({
                "rows": [
                    { "status": "delivered", "sale_count": 3 },
                    { "status": "cancelled", "sale_count": 1 },
                    { "status": "placed", "sale_count": 1 }
                ],
                "truncated": false
            }),
            // Nothing is returned, and there was something to return.
            json!({ "rows": [], "truncated": true }),
            // Past the end: no rows, and nothing more.
            json!({ "rows": [], "truncated": false }),
        ]
    );
}

#[test]
fn a_like_pattern_matches_what_it_spells() {
    let with_filter = |pattern: &str| MetricQuery {
        values: vec![column("status", "text"), column("amount", "numeric")],
        row_filter: Some(like_filter(pattern)),
        measures: vec![aggregate(
            "revenue",
            MetricFunction::Sum,
            Some(1),
            "numeric",
        )],
        ..sale(TEMP)
    };
    let results = run(vec![
        // An escaped `%` is a percent sign, and no status has one.
        with_filter(r"%\%%"),
        // An escaped `_` is an underscore, not "any one character".
        with_filter(r"%deli\_ered%"),
        with_filter("%deli_ered%"),
        with_filter("pla%"),
    ]);
    assert_eq!(
        results,
        [
            json!({ "rows": [{ "revenue": null }], "truncated": false }),
            json!({ "rows": [{ "revenue": null }], "truncated": false }),
            json!({ "rows": [{ "revenue": 170.0 }], "truncated": false }),
            json!({ "rows": [{ "revenue": 70.5 }], "truncated": false }),
        ]
    );
}

#[test]
fn a_date_range_is_half_open_in_the_declared_zone() {
    let day = |start: &str, end: &str, zone: &str| MetricQuery {
        values: vec![
            time(
                "sold_at",
                "timestamptz",
                WallClock::TimestampTz { zone: zone.into() },
            ),
            column("id", "int4"),
        ],
        row_filter: Some(BoolExp::And(vec![
            BoolExp::Compare {
                column: MetricQuery::slot(0),
                pg_type: "timestamp".into(),
                op: CompareOp::Gte(Scalar::Json(json!(start))),
            },
            BoolExp::Compare {
                column: MetricQuery::slot(0),
                pg_type: "timestamp".into(),
                op: CompareOp::Lt(Scalar::Json(json!(end))),
            },
        ])),
        groups: vec![bucket("sold_at__day", 0, TimeGrain::Day)],
        measures: vec![aggregate("last_id", MetricFunction::Max, Some(1), "int4")],
        order_by: vec![asc(0)],
        ..sale(TEMP)
    };
    let results = run(vec![
        // Sale 3 is on the excluded end day.
        day("2024-02-01", "2024-02-10", "UTC"),
        // In New York sale 2 happened on 31 January, before the range.
        day("2024-02-01", "2024-02-10", "America/New_York"),
        day("2024-01-31", "2024-02-01", "America/New_York"),
    ]);
    assert_eq!(
        results,
        [
            json!({ "rows": [{ "sold_at__day": "2024-02-01T00:00:00", "last_id": 2 }], "truncated": false }),
            json!({ "rows": [], "truncated": false }),
            json!({ "rows": [{ "sold_at__day": "2024-01-31T00:00:00", "last_id": 2 }], "truncated": false }),
        ]
    );
}

/// A sale the role below may not see, in the southern region, whose date no
/// timestamp can hold and whose instant has no wall-clock time in Tokyo.
const A_HIDDEN_SALE_OUT_OF_RANGE: &str = "
INSERT INTO sale VALUES
  (6, 'c9', 2, 'delivered', 1.00, 1, '294276-12-31T20:00:00Z', '300000-01-01');
";

/// The role's filter as a relationship: sales of the northern region. A
/// relationship filter is a semi-join, and a filter on one table is applied
/// when that table is scanned — before the join — unless something stops it.
fn northern_sales() -> BoolExp {
    BoolExp::Relationship {
        table: table(TEMP, "region"),
        join: vec![("region_id".into(), "id".into())],
        predicate: Box::new(eq("code", "text", json!("N-7"))),
    }
}

fn wall_clock_compare(slot: usize, op: CompareOp) -> BoolExp {
    BoolExp::Compare {
        column: MetricQuery::slot(slot),
        pg_type: "timestamp".into(),
        op,
    }
}

fn first_quarter(slot: usize) -> BoolExp {
    BoolExp::And(vec![
        wall_clock_compare(slot, CompareOp::Gte(Scalar::Json(json!("2024-01-01")))),
        wall_clock_compare(slot, CompareOp::Lt(Scalar::Json(json!("2024-04-01")))),
    ])
}

/// Revenue by month of a time dimension, for the northern sales, under
/// `row_filter`.
fn northern_by_month(time: MetricValue, row_filter: BoolExp) -> MetricQuery {
    MetricQuery {
        predicate: Some(northern_sales()),
        values: vec![time, column("amount", "numeric")],
        row_filter: Some(row_filter),
        groups: vec![bucket("month", 0, TimeGrain::Month)],
        measures: vec![aggregate(
            "revenue",
            MetricFunction::Sum,
            Some(1),
            "numeric",
        )],
        order_by: vec![asc(0)],
        ..sale(TEMP)
    }
}

fn sold_on() -> MetricValue {
    time("sold_on", "date", WallClock::Date)
}

fn sold_at_in_tokyo() -> MetricValue {
    time(
        "sold_at",
        "timestamptz",
        WallClock::TimestampTz {
            zone: "Asia/Tokyo".into(),
        },
    )
}

#[test]
fn a_request_filter_never_runs_on_a_row_the_predicate_hides() {
    // A request's filter is written outside the select that holds the role's
    // predicate, and where it is written is not where it runs: Postgres
    // flattens the selects and applies a filter on `sale` as it scans `sale`,
    // before the join that is the predicate. A cast that fails on a hidden
    // row then fails the caller's statement — an answer about a row the
    // caller may not see. Each statement here runs over such a row.
    let northern_months = json!({
        "rows": [
            { "month": "2024-01-01T00:00:00", "revenue": 100.0 },
            { "month": "2024-02-01T00:00:00", "revenue": 30.0 }
        ],
        "truncated": false
    });
    let january = json!({
        "rows": [{ "month": "2024-01-01T00:00:00", "revenue": 100.0 }],
        "truncated": false
    });
    let on_the_15th = |op: fn(Vec<Scalar>) -> CompareOp| {
        wall_clock_compare(0, op(vec![Scalar::Json(json!("2024-01-15"))]))
    };
    let results = run_over(
        A_HIDDEN_SALE_OUT_OF_RANGE,
        vec![
            // A `date` is compared as a date and never cast for a filter.
            northern_by_month(sold_on(), first_quarter(0)),
            northern_by_month(sold_on(), on_the_15th(CompareOp::In)),
            northern_by_month(
                sold_on(),
                wall_clock_compare(0, CompareOp::Eq(Scalar::Json(json!("2024-01-15")))),
            ),
            northern_by_month(
                sold_on(),
                wall_clock_compare(0, CompareOp::Lt(Scalar::Json(json!("2024-01-15T00:00:01")))),
            ),
            // A `timestamptz` has to be converted to be compared, and the
            // conversion can fail: the predicate is fenced first.
            northern_by_month(sold_at_in_tokyo(), first_quarter(0)),
        ],
    );
    assert_eq!(
        results,
        [
            northern_months.clone(),
            january.clone(),
            january.clone(),
            january,
            northern_months
        ]
    );
}

#[test]
fn a_date_filter_is_not_fenced_and_a_zoned_one_is() {
    // The fence is what a zoned filter costs under a row-bounded role: the
    // request's filters are applied after every visible row is projected, so
    // no index serves them. A `date` needs no fence, and keeps its index.
    // The grouped select pages with `LIMIT .. OFFSET 0`; the fence is an
    // `OFFSET 0` with no `LIMIT` before it, closing the innermost select.
    let fenced = |sql: &str| {
        sql.replace(" LIMIT 1001 OFFSET 0)", "")
            .contains(" OFFSET 0)")
    };
    let by_date = sql(northern_by_month(sold_on(), first_quarter(0)));
    assert!(!fenced(&by_date), "{by_date}");
    // The raw column is what is compared; the cast is in the select list,
    // which is computed only for rows every filter admitted.
    assert!(
        by_date.contains(r#""_t0"."sold_on" AS "v0""#)
            && by_date.contains(r#""_t2"."v0" >= ('2024-01-01')::"timestamp""#)
            && by_date.contains(r#"date_trunc('month', ("_t2"."v0")::timestamp) AS "o0""#),
        "{by_date}"
    );

    let zoned = sql(northern_by_month(sold_at_in_tokyo(), first_quarter(0)));
    assert!(fenced(&zoned), "{zoned}");
    // No predicate, nothing hidden, no fence.
    let unbounded = sql(MetricQuery {
        predicate: None,
        ..northern_by_month(sold_at_in_tokyo(), first_quarter(0))
    });
    assert!(!fenced(&unbounded), "{unbounded}");
    // A filter that converts nothing needs none either, zoned bucket or not.
    let by_status = sql(MetricQuery {
        values: vec![
            sold_at_in_tokyo(),
            column("amount", "numeric"),
            column("status", "text"),
        ],
        ..northern_by_month(sold_at_in_tokyo(), eq("v2", "text", json!("delivered")))
    });
    assert!(!fenced(&by_status), "{by_status}");
}

#[test]
fn every_grain_truncates_to_its_start() {
    let at = |grain: TimeGrain| MetricQuery {
        predicate: Some(eq("id", "int4", json!(5))),
        values: vec![time(
            "sold_at",
            "timestamptz",
            WallClock::TimestampTz { zone: "UTC".into() },
        )],
        groups: vec![bucket("at", 0, grain)],
        measures: vec![aggregate("n", MetricFunction::Count, None, "int8")],
        order_by: vec![asc(0)],
        ..sale(TEMP)
    };
    // Sale 5 was made on Wednesday 20 March 2024 at 18:00 UTC.
    let results = run(vec![
        at(TimeGrain::Year),
        at(TimeGrain::Quarter),
        at(TimeGrain::Month),
        at(TimeGrain::Week),
        at(TimeGrain::Day),
        at(TimeGrain::Hour),
        at(TimeGrain::Minute),
    ]);
    let starts: Vec<&str> = results
        .iter()
        .map(|result| result["rows"][0]["at"].as_str().expect("a bucket start"))
        .collect();
    assert_eq!(
        starts,
        [
            "2024-01-01T00:00:00",
            "2024-01-01T00:00:00",
            "2024-03-01T00:00:00",
            // A week starts on Monday.
            "2024-03-18T00:00:00",
            "2024-03-20T00:00:00",
            "2024-03-20T18:00:00",
            "2024-03-20T18:00:00",
        ]
    );
}

#[test]
#[should_panic(expected = "metrics have only a Postgres renderer")]
fn a_metric_has_only_a_postgres_renderer() {
    // The planner refuses a cube over any other source before it gets here;
    // rendering Postgres syntax for one would be a statement that cannot run.
    donat_sqlgen::operation_to_sql_with(
        &[RootField::Metric {
            alias: "metric".into(),
            query: revenue_and_count("main"),
        }],
        donat_backend::AnyDialect::Sqlite(donat_backend::SqliteDialect),
    );
}

// ------------------------------------------------- a request, end to end

/// The conformance deployment's cube and roles, over the temporary tables:
/// a request is planned for a role, rendered, and run. This is the path a
/// metric tool takes, without the tool.
mod planned {
    use std::collections::{BTreeMap, HashMap};

    use donat_catalog::{Catalog, ColumnInfo, ForeignKey, RelationKind, TableInfo};
    use donat_ir::{RootField, TimeGrain};
    use donat_metadata::Metadata;
    use donat_schema::{
        FilterOperator, FilterValue, MetricFilter, MetricOrderBy, MetricRequest,
        MetricTimeDimension, Planner, Session, SortDirection,
    };
    use serde_json::{Value as Json, json};

    use super::{SALES, TEMP, postgres_client};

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

    fn catalog() -> Catalog {
        let mut tables = BTreeMap::new();
        tables.insert(
            format!("{TEMP}.region"),
            TableInfo {
                schema: TEMP.into(),
                name: "region".into(),
                relation_kind: RelationKind::Table,
                columns: vec![col("id", "int4"), col("name", "text"), col("code", "text")],
                primary_key: vec!["id".into()],
                unique_keys: vec![],
                foreign_keys: vec![],
            },
        );
        tables.insert(
            format!("{TEMP}.sale"),
            TableInfo {
                schema: TEMP.into(),
                name: "sale".into(),
                relation_kind: RelationKind::Table,
                columns: vec![
                    col("id", "int4"),
                    col("customer_id", "text"),
                    col("region_id", "int4"),
                    col("status", "text"),
                    col("amount", "numeric"),
                    col("quantity", "int4"),
                    col("sold_at", "timestamptz"),
                    col("sold_on", "date"),
                ],
                primary_key: vec!["id".into()],
                unique_keys: vec![],
                foreign_keys: vec![ForeignKey {
                    constraint_name: "sale_region_id_fkey".into(),
                    column_mapping: BTreeMap::from([("region_id".into(), "id".into())]),
                    referenced_schema: TEMP.into(),
                    referenced_table: "region".into(),
                }],
            },
        );
        Catalog {
            enums: Default::default(),
            tables,
            functions: BTreeMap::new(),
        }
    }

    /// `manager` reads every sale and region. `customer` reads their own
    /// sales, and a region's id and name where the region is not the southern
    /// one. `member` is `customer` and `clerk`, who reads the status and
    /// amount of delivered sales.
    fn metadata() -> Metadata {
        let select = |role: &str, columns: Json, filter: Json| {
            json!({
                "role": role,
                "permission": { "columns": columns, "filter": filter, "allow_aggregations": true }
            })
        };
        serde_json::from_value(json!({
            "version": 3,
            "sources": [{
                "name": "default",
                "kind": "postgres",
                "configuration": {},
                "tables": [
                    {
                        "table": { "schema": TEMP, "name": "region" },
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                            select("customer", json!(["id", "name"]), json!({ "code": { "_neq": "S-3" } })),
                        ]
                    },
                    {
                        "table": { "schema": TEMP, "name": "sale" },
                        "object_relationships": [
                            { "name": "region", "using": { "foreign_key_constraint_on": "region_id" } }
                        ],
                        "select_permissions": [
                            select("manager", json!("*"), json!({})),
                            select("customer", json!("*"), json!({ "customer_id": { "_eq": "X-Donat-User-Id" } })),
                            select("clerk", json!(["id", "status", "amount"]), json!({ "status": { "_eq": "delivered" } })),
                        ]
                    }
                ]
            }],
            "inherited_roles": [{ "role_name": "member", "role_set": ["customer", "clerk"] }],
            "mcp": { "metrics": { "permissions": ["manager", "customer", "member"] } },
            "cubes": [{
                "name": "sales",
                "table": { "schema": TEMP, "name": "sale" },
                "measures": [
                    { "name": "revenue", "aggregate": "sum", "column": "amount" },
                    { "name": "units", "aggregate": "sum", "column": "quantity" },
                    { "name": "sale_count", "aggregate": "count" },
                    { "name": "customers", "aggregate": "count_distinct", "column": "customer_id" },
                    { "name": "big_sales", "aggregate": "count", "filter": { "quantity": { "_gt": 1 } } },
                    { "name": "refunded", "aggregate": "sum", "column": "amount", "filter": { "status": { "_eq": "cancelled" } } },
                    { "name": "average_sale", "ratio": { "numerator": "revenue", "denominator": "sale_count" } }
                ],
                "dimensions": [
                    { "name": "status", "column": "status" },
                    { "name": "region", "column": "region.name" },
                    { "name": "quantity", "column": "quantity" }
                ],
                "time_dimensions": [
                    { "name": "sold_at", "column": "sold_at", "time_zone": "America/New_York" },
                    { "name": "sold_at_utc", "column": "sold_at", "time_zone": "UTC" },
                    { "name": "sold_on", "column": "sold_on" }
                ],
                "permissions": [
                    { "role": "manager", "rows": "shared" },
                    { "role": "customer", "rows": "own" },
                    { "role": "member", "rows": "shared" }
                ]
            }]
        }))
        .expect("fixture metadata")
    }

    fn session(role: &str, user: Option<&str>) -> Session {
        Session {
            role: role.to_string(),
            vars: user
                .map(|user| HashMap::from([("x-donat-user-id".to_string(), user.to_string())]))
                .unwrap_or_default(),
            backend_request: false,
        }
    }

    fn request(measures: &[&str]) -> MetricRequest {
        MetricRequest {
            cube: "sales".to_string(),
            measures: names(measures),
            ..MetricRequest::default()
        }
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    fn filter(dimension: &str, operator: FilterOperator, value: FilterValue) -> MetricFilter {
        MetricFilter {
            dimension: dimension.to_string(),
            operator,
            value: Some(value),
        }
    }

    fn one(value: &str) -> FilterValue {
        FilterValue::One(value.to_string())
    }

    /// Plan each request for its session, run the statements in one
    /// transaction over the sales, and return `(columns, rows, truncated)`.
    fn run(cases: Vec<(MetricRequest, Session)>) -> Vec<(Vec<String>, Json, bool)> {
        let metadata = metadata();
        let catalog = catalog();
        let planner = Planner::for_source(&metadata, &metadata.sources[0], &catalog);
        let mut client = postgres_client();
        let mut tx = client.transaction().expect("begin");
        tx.batch_execute(SALES).expect("create the sales");
        tx.batch_execute("SET LOCAL TimeZone = 'Asia/Tokyo'")
            .expect("set a session zone");
        cases
            .into_iter()
            .map(|(request, session)| {
                let root = planner
                    .plan_metric(&request, &session)
                    .unwrap_or_else(|error| panic!("the request must plan: {error:?}"));
                let RootField::Metric { query, .. } = &root else {
                    panic!("expected a metric root, got {root:?}");
                };
                let columns = query.columns();
                // One root, one statement.
                let sql = donat_sqlgen::operation_to_sql(std::slice::from_ref(&root));
                assert_eq!(sql.matches(';').count(), 0, "{sql}");
                let row = tx
                    .query_one(&format!("SELECT ({sql})::text"), &[])
                    .unwrap_or_else(|error| {
                        panic!(
                            "the statement must run: {}\n{sql}",
                            super::db_message(&error)
                        )
                    });
                let text: String = row.get(0);
                let value: Json = serde_json::from_str(&text).expect("the root is JSON");
                let metric = &value["metric"];
                (
                    columns,
                    metric["rows"].clone(),
                    metric["truncated"]
                        .as_bool()
                        .expect("truncated is a boolean"),
                )
            })
            .collect()
    }

    fn rows(cases: Vec<(MetricRequest, Session)>) -> Vec<Json> {
        run(cases).into_iter().map(|(_, rows, _)| rows).collect()
    }

    #[test]
    fn a_number_is_over_the_rows_the_caller_may_see() {
        let by_region = MetricRequest {
            dimensions: names(&["region"]),
            ..request(&["revenue"])
        };
        let results = rows(vec![
            (
                request(&["revenue", "sale_count"]),
                session("manager", None),
            ),
            // The same request, the same cube: each customer's own rows.
            (
                request(&["revenue", "sale_count"]),
                session("customer", Some("c1")),
            ),
            (
                request(&["revenue", "sale_count"]),
                session("customer", Some("c2")),
            ),
            (
                request(&["revenue", "sale_count"]),
                session("customer", Some("nobody")),
            ),
            (by_region.clone(), session("manager", None)),
            // `customer` may not see the southern region: c1's sale there
            // falls into the null group; its name is never returned.
            (by_region, session("customer", Some("c1"))),
        ]);
        assert_eq!(
            results,
            [
                json!([{ "revenue": 270.5, "sale_count": 5 }]),
                json!([{ "revenue": 150.0, "sale_count": 2 }]),
                json!([{ "revenue": 50.0, "sale_count": 2 }]),
                json!([{ "revenue": null, "sale_count": 0 }]),
                json!([
                    { "region": "North", "revenue": 130.0 },
                    { "region": "South", "revenue": 120.5 },
                    { "region": null, "revenue": 20.0 }
                ]),
                json!([
                    { "region": "North", "revenue": 100.0 },
                    { "region": null, "revenue": 50.0 }
                ]),
            ]
        );
    }

    #[test]
    fn measures_filters_and_ratios_compute_what_they_declare() {
        let results = rows(vec![
            (
                request(&["big_sales", "average_sale", "customers", "units"]),
                session("manager", None),
            ),
            (
                MetricRequest {
                    filters: vec![filter(
                        "status",
                        FilterOperator::In,
                        FilterValue::Many(names(&["delivered", "placed"])),
                    )],
                    ..request(&["revenue"])
                },
                session("manager", None),
            ),
            // `%` is a percent sign: no status has one.
            (
                MetricRequest {
                    filters: vec![filter("status", FilterOperator::Contains, one("%"))],
                    ..request(&["revenue"])
                },
                session("manager", None),
            ),
            (
                MetricRequest {
                    filters: vec![filter("status", FilterOperator::StartsWith, one("del"))],
                    ..request(&["revenue"])
                },
                session("manager", None),
            ),
            // A typed value: an integer compared as an integer.
            (
                MetricRequest {
                    filters: vec![filter("quantity", FilterOperator::Gte, one("2"))],
                    ..request(&["sale_count"])
                },
                session("manager", None),
            ),
            (
                MetricRequest {
                    filters: vec![MetricFilter {
                        dimension: "region".to_string(),
                        operator: FilterOperator::IsNull,
                        value: None,
                    }],
                    ..request(&["revenue"])
                },
                session("manager", None),
            ),
            // A value that would be an injection is a value.
            (
                MetricRequest {
                    filters: vec![filter("status", FilterOperator::Eq, one("x' OR '1'='1"))],
                    ..request(&["sale_count"])
                },
                session("manager", None),
            ),
        ]);
        assert_eq!(
            results,
            [
                json!([{ "big_sales": 2, "average_sale": 54.1, "customers": 3, "units": 9 }]),
                json!([{ "revenue": 240.5 }]),
                json!([{ "revenue": null }]),
                json!([{ "revenue": 170.0 }]),
                json!([{ "sale_count": 2 }]),
                json!([{ "revenue": 20.0 }]),
                json!([{ "sale_count": 0 }]),
            ]
        );
    }

    #[test]
    fn a_month_a_range_and_a_raw_time_are_read_in_the_declared_zone() {
        let by = |dimension: &str, grain: TimeGrain, range: Option<(&str, &str)>| MetricRequest {
            time_dimension: Some(MetricTimeDimension {
                dimension: dimension.to_string(),
                granularity: grain,
                date_range: range.map(|(start, end)| (start.to_string(), end.to_string())),
            }),
            ..request(&["revenue", "sale_count"])
        };
        let manager = || session("manager", None);
        let results = run(vec![
            (by("sold_at", TimeGrain::Month, None), manager()),
            (by("sold_at_utc", TimeGrain::Month, None), manager()),
            (by("sold_on", TimeGrain::Month, None), manager()),
            // Sale 3 is on the excluded end day.
            (
                by(
                    "sold_at_utc",
                    TimeGrain::Day,
                    Some(("2024-02-01", "2024-02-10")),
                ),
                manager(),
            ),
            // The raw value, as wall-clock time in New York.
            (
                MetricRequest {
                    dimensions: names(&["sold_at"]),
                    filters: vec![filter("sold_at", FilterOperator::Lt, one("2024-02-01"))],
                    ..request(&["sale_count"])
                },
                manager(),
            ),
        ]);
        let month = |key: &str, month: &str, revenue: f64, count: u64| json!({ key: format!("2024-{month}-01T00:00:00"), "revenue": revenue, "sale_count": count });
        assert_eq!(results[0].0, ["sold_at__month", "revenue", "sale_count"]);
        assert_eq!(
            results[0].1,
            json!([
                month("sold_at__month", "01", 150.0, 2),
                month("sold_at__month", "02", 30.0, 1),
                month("sold_at__month", "03", 90.5, 2)
            ])
        );
        assert_eq!(
            results[1].1,
            json!([
                month("sold_at_utc__month", "01", 100.0, 1),
                month("sold_at_utc__month", "02", 80.0, 2),
                month("sold_at_utc__month", "03", 90.5, 2)
            ])
        );
        assert_eq!(
            results[2].1,
            json!([
                month("sold_on__month", "01", 150.0, 2),
                month("sold_on__month", "02", 30.0, 1),
                month("sold_on__month", "03", 90.5, 2)
            ])
        );
        assert_eq!(
            results[3].1,
            json!([{ "sold_at_utc__day": "2024-02-01T00:00:00", "revenue": 50.0, "sale_count": 1 }])
        );
        // 10:00 UTC on 15 January is 05:00 in New York; 04:30 UTC on
        // 1 February is still 31 January there, and so before the bound.
        assert_eq!(
            results[4].1,
            json!([
                { "sold_at": "2024-01-15T05:00:00", "sale_count": 1 },
                { "sold_at": "2024-01-31T23:30:00", "sale_count": 1 }
            ])
        );
    }

    #[test]
    fn an_order_a_cap_and_an_offset_make_a_page() {
        let top = |limit: u64, offset: u64| MetricRequest {
            dimensions: names(&["status"]),
            order_by: vec![MetricOrderBy {
                member: "sale_count".to_string(),
                direction: SortDirection::Desc,
            }],
            limit: Some(limit),
            offset: Some(offset),
            ..request(&["sale_count"])
        };
        let manager = || session("manager", None);
        let results = run(vec![
            (top(1, 0), manager()),
            // `cancelled` and `placed` tie; the status breaks the tie.
            (top(1, 1), manager()),
            (top(1, 2), manager()),
            (top(0, 0), manager()),
        ]);
        let page: Vec<(Json, bool)> = results
            .into_iter()
            .map(|(columns, rows, truncated)| {
                assert_eq!(columns, ["status", "sale_count"]);
                (rows, truncated)
            })
            .collect();
        assert_eq!(
            page,
            [
                (json!([{ "status": "delivered", "sale_count": 3 }]), true),
                (json!([{ "status": "cancelled", "sale_count": 1 }]), true),
                (json!([{ "status": "placed", "sale_count": 1 }]), false),
                (json!([]), true),
            ]
        );
    }

    #[test]
    fn a_top_n_by_a_measure_is_not_the_groups_with_no_value() {
        // `refunded` sums the cancelled sales, and only the northern region
        // has one: for the southern region and for the sale with no region it
        // is null. Postgres sorts nulls first when descending, which would
        // hand back the two empty groups and cut off the one real maximum.
        let top = |direction: SortDirection, limit: u64| MetricRequest {
            dimensions: names(&["region"]),
            order_by: vec![MetricOrderBy {
                member: "refunded".to_string(),
                direction,
            }],
            limit: Some(limit),
            ..request(&["refunded"])
        };
        let manager = || session("manager", None);
        let results: Vec<(Json, bool)> = run(vec![
            (top(SortDirection::Desc, 1), manager()),
            (top(SortDirection::Desc, 2), manager()),
            (top(SortDirection::Asc, 1), manager()),
            (top(SortDirection::Desc, 3), manager()),
        ])
        .into_iter()
        .map(|(_, rows, truncated)| (rows, truncated))
        .collect();
        assert_eq!(
            results,
            [
                (json!([{ "region": "North", "refunded": 30.0 }]), true),
                // The empty groups follow, in the order of the tie-break.
                (
                    json!([
                        { "region": "North", "refunded": 30.0 },
                        { "region": "South", "refunded": null }
                    ]),
                    true
                ),
                // Ascending, a null is not the smallest either.
                (json!([{ "region": "North", "refunded": 30.0 }]), true),
                (
                    json!([
                        { "region": "North", "refunded": 30.0 },
                        { "region": "South", "refunded": null },
                        { "region": null, "refunded": null }
                    ]),
                    false
                ),
            ]
        );
    }

    #[test]
    fn an_inherited_role_never_counts_a_cell_it_cannot_see() {
        // `member` is `customer` (c1's own sales, every column) and `clerk`
        // (delivered sales, without `quantity`). It sees sales 1, 2 and 4;
        // sale 4 is visible through `clerk` only, so its quantity is null:
        // it is in no `quantity` group, in no sum, and passes no filter.
        let member = || session("member", Some("c1"));
        let results = rows(vec![
            (
                request(&["sale_count", "revenue", "units", "big_sales"]),
                member(),
            ),
            (
                MetricRequest {
                    dimensions: names(&["quantity"]),
                    ..request(&["sale_count"])
                },
                member(),
            ),
        ]);
        assert_eq!(
            results,
            [
                // Sale 4 has four units; a manager would be told 7 and 2.
                json!([{ "sale_count": 3, "revenue": 170.0, "units": 3, "big_sales": 1 }]),
                json!([
                    { "quantity": 1, "sale_count": 1 },
                    { "quantity": 2, "sale_count": 1 },
                    { "quantity": null, "sale_count": 1 }
                ]),
            ]
        );
    }
}
