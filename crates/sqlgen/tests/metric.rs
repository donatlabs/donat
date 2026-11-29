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

fn desc(output: usize) -> MetricOrder {
    MetricOrder {
        output,
        direction: OrderDirection::Desc,
        nulls: NullsOrder::First,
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
    // A date is bucketed as the timestamp of its midnight, with no zone.
    assert!(
        sql.contains(r#"("_t0"."sold_on")::timestamp AS "v0""#),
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
        sql.contains("ORDER BY 2 DESC NULLS FIRST, 1 ASC NULLS LAST LIMIT"),
        "{sql}"
    );
    assert!(
        sql.contains(
            r#"row_number() OVER (ORDER BY "_t2"."o1" DESC NULLS FIRST, "_t2"."o0" ASC NULLS LAST) AS "n""#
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
fn metric_request_filters_after_predicate() {
    // The role's filter and the tenant are the innermost WHERE; what the
    // request asked to filter by sits outside it, over projected values, and
    // can only narrow.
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
        .find(r#"FROM "public"."sale" AS "_t0" WHERE ("_t0"."customer_id" = ('c1')::"text" AND "_t0"."tenant_id" = ('7b0a5c8e-0000-4000-8000-000000000001')::"uuid")) AS "_t1""#)
        .unwrap_or_else(|| panic!("the permission predicate is the innermost WHERE: {sql}"));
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

/// Run metric queries over the sales, under a session zone that is neither of
/// the zones a cube declares, and return each one's result.
fn run(queries: Vec<MetricQuery>) -> Vec<Json> {
    let mut client = postgres_client();
    let mut tx = client.transaction().expect("begin");
    tx.batch_execute(SALES).expect("create the sales");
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
                .unwrap_or_else(|error| panic!("the statement must run: {error}\n{sql}"));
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
