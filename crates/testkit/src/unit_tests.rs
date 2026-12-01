//! Unit tests for the pure parts of the kit: fixture loading (`!include`),
//! the tests-py-faithful response comparison, and migration-file validation.
//! They need neither Postgres nor a running engine.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;

use std::collections::BTreeMap;

use super::*;
use crate::model::substitute;

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn tempdir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "donat_conformance_fixture_{tag}_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap();
    }
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[test]
fn duplicate_migration_versions_are_rejected() {
    let dir = tempdir("duplicate_migration_versions");
    write(&dir, "V2__first.sql", "SELECT 1;");
    write(&dir, "V2__second.sql", "SELECT 2;");

    let err = apply_sql_migration_dir("postgresql://unused", &dir)
        .expect_err("duplicate migration versions must be rejected");
    assert!(
        format!("{err:#}").contains("duplicate version 2"),
        "{err:#}"
    );

    std::fs::remove_dir_all(dir).expect("remove migration test directory");
}

#[test]
fn load_fixture_resolves_string_include_relative_to_file() {
    // The quoted-string spelling, resolved against the *including*
    // file's directory — including transitively from a subdirectory.
    let dir = tempdir("string");
    write(
        &dir,
        "suite/case.yaml",
        "setup: \"!include sub/inner.yaml\"\nname: top\n",
    );
    write(
        &dir,
        "suite/sub/inner.yaml",
        "deep: \"!include leaf.yaml\"\n",
    );
    write(&dir, "suite/sub/leaf.yaml", "- 1\n- two\n");

    let v = load_fixture(&dir.join("suite/case.yaml")).unwrap();
    assert_eq!(v["name"], json!("top"));
    assert_eq!(v["setup"]["deep"], json!([1, "two"]));
}

#[test]
fn load_fixture_resolves_real_yaml_tag_include() {
    let dir = tempdir("tag");
    write(&dir, "case.yaml", "steps: !include steps.yaml\n");
    write(&dir, "steps.yaml", "- url: /v1/graphql\n  status: 200\n");

    let v = load_fixture(&dir.join("case.yaml")).unwrap();
    assert_eq!(v["steps"][0]["url"], json!("/v1/graphql"));
    assert_eq!(v["steps"][0]["status"], json!(200));
}

#[test]
fn load_fixture_missing_include_target_errors() {
    let dir = tempdir("missing");
    write(&dir, "case.yaml", "setup: \"!include nope.yaml\"\n");
    let err = load_fixture(&dir.join("case.yaml")).unwrap_err();
    assert!(format!("{err:#}").contains("nope.yaml"), "got: {err:#}");
}

#[test]
fn load_fixture_preserves_numbers_and_non_string_keys() {
    let dir = tempdir("scalars");
    write(
        &dir,
        "case.yaml",
        "int: 5\nbig: 18446744073709551615\nfloat: 1.5\nmap:\n  1: one\n",
    );
    let v = load_fixture(&dir.join("case.yaml")).unwrap();
    assert_eq!(v["int"], json!(5));
    assert_eq!(v["big"], json!(18446744073709551615u64));
    assert_eq!(v["float"], json!(1.5));
    // Non-string YAML keys are stringified.
    assert_eq!(v["map"]["1"], json!("one"));
}

// ----------------------------------------- json/response matching

#[test]
fn numbers_coerce_across_int_and_float() {
    assert!(json_matches(&json!(1), &json!(1.0), None));
    assert!(json_matches(&json!(1.0), &json!(1), None));
    assert!(!json_matches(&json!(1), &json!(2.0), None));
    assert!(json_matches(&json!({"n": 1}), &json!({"n": 1.0}), None));
}

#[test]
fn objects_without_selection_tree_compare_unordered() {
    let exp = json!({"a": 1, "b": 2});
    let act = json!({"b": 2, "a": 1});
    assert!(json_matches(&exp, &act, None));
}

#[test]
fn object_key_set_mismatch_fails() {
    // Missing, extra, and renamed keys all fail even order-insensitively.
    assert!(!json_matches(
        &json!({"a": 1}),
        &json!({"a": 1, "b": 2}),
        None
    ));
    assert!(!json_matches(
        &json!({"a": 1, "b": 2}),
        &json!({"a": 1}),
        None
    ));
    assert!(!json_matches(&json!({"a": 1}), &json!({"b": 1}), None));
}

#[test]
fn arrays_require_equal_length_and_order() {
    assert!(json_matches(&json!([1, 2]), &json!([1, 2]), None));
    assert!(!json_matches(&json!([1, 2]), &json!([2, 1]), None));
    assert!(!json_matches(&json!([1, 2]), &json!([1, 2, 3]), None));
}

#[test]
fn data_key_order_is_enforced_per_selection_tree() {
    let query = "query { a b }";
    let exp = json!({"data": {"a": 1, "b": 2}});
    let in_order = json!({"data": {"a": 1, "b": 2}});
    let reordered = json!({"data": {"b": 2, "a": 1}});
    assert!(response_matches(&exp, &in_order, Some(query)));
    assert!(!response_matches(&exp, &reordered, Some(query)));
}

#[test]
fn nested_selection_order_is_enforced_per_level() {
    let query = "query { items { x y } }";
    let exp = json!({"data": {"items": [{"x": 1, "y": 2}]}});
    let good = json!({"data": {"items": [{"x": 1, "y": 2}]}});
    let bad = json!({"data": {"items": [{"y": 2, "x": 1}]}});
    assert!(response_matches(&exp, &good, Some(query)));
    assert!(!response_matches(&exp, &bad, Some(query)));
}

#[test]
fn aliases_key_the_selection_tree() {
    // The response key is the alias; ordering is enforced on aliases.
    let query = "query { first: item { v } second: item { v } }";
    let exp = json!({"data": {"first": {"v": 1}, "second": {"v": 2}}});
    let good = json!({"data": {"first": {"v": 1}, "second": {"v": 2}}});
    let swapped = json!({"data": {"second": {"v": 2}, "first": {"v": 1}}});
    assert!(response_matches(&exp, &good, Some(query)));
    assert!(!response_matches(&exp, &swapped, Some(query)));
}

#[test]
fn fragment_spread_fields_join_the_selection_tree() {
    let query = "
        query { item { ...F } }
        fragment F on Item { p q }
    ";
    let exp = json!({"data": {"item": {"p": 1, "q": 2}}});
    let good = json!({"data": {"item": {"p": 1, "q": 2}}});
    let bad = json!({"data": {"item": {"q": 2, "p": 1}}});
    assert!(response_matches(&exp, &good, Some(query)));
    assert!(
        !response_matches(&exp, &bad, Some(query)),
        "fragment fields must take part in order enforcement"
    );
}

#[test]
fn inline_fragment_fields_join_the_selection_tree() {
    let query = "query { item { ... on Item { p q } } }";
    let exp = json!({"data": {"item": {"p": 1, "q": 2}}});
    let bad = json!({"data": {"item": {"q": 2, "p": 1}}});
    assert!(!response_matches(&exp, &bad, Some(query)));
}

#[test]
fn jsonb_value_under_data_leaf_is_not_order_enforced() {
    // `payload` is a leaf field (no sub-selection): its object value is
    // a jsonb column, where Postgres does not guarantee key order.
    let query = "query { item { payload } }";
    let exp = json!({"data": {"item": {"payload": {"x": 1, "y": 2}}}});
    let act = json!({"data": {"item": {"payload": {"y": 2, "x": 1}}}});
    assert!(response_matches(&exp, &act, Some(query)));
}

#[test]
fn keys_outside_the_selection_tree_are_not_order_enforced() {
    // Only keys present in the selection tree participate in the
    // relative-order check (collapse_order_not_selset semantics).
    let query = "query { a }";
    let exp = json!({"data": {"extra": 0, "a": 1}});
    let act = json!({"data": {"a": 1, "extra": 0}});
    assert!(response_matches(&exp, &act, Some(query)));
}

#[test]
fn errors_compare_unordered() {
    // `errors` is outside `data`: key order inside error objects is free.
    let query = "query { a }";
    let exp = json!({"errors": [{
        "message": "boom",
        "extensions": {"code": "x", "path": "$"}
    }]});
    let act = json!({"errors": [{
        "extensions": {"path": "$", "code": "x"},
        "message": "boom"
    }]});
    assert!(response_matches(&exp, &act, Some(query)));
    // ...but error values still have to match.
    let wrong = json!({"errors": [{
        "message": "other",
        "extensions": {"code": "x", "path": "$"}
    }]});
    assert!(!response_matches(&exp, &wrong, Some(query)));
}

#[test]
fn top_level_response_keys_compare_unordered() {
    let query = "query { a }";
    let exp = json!({"data": {"a": 1}, "errors": [{"message": "partial"}]});
    let act = json!({"errors": [{"message": "partial"}], "data": {"a": 1}});
    assert!(response_matches(&exp, &act, Some(query)));
}

#[test]
fn unparsable_query_disables_order_enforcement() {
    assert!(sel_tree_from_query("not a graphql query {{{").is_none());
    let exp = json!({"data": {"a": 1, "b": 2}});
    let act = json!({"data": {"b": 2, "a": 1}});
    assert!(response_matches(
        &exp,
        &act,
        Some("not a graphql query {{{")
    ));
    assert!(response_matches(&exp, &act, None));
}

#[test]
fn sel_tree_covers_operations_and_marks_leaves() {
    let tree = sel_tree_from_query("mutation { insert_x { affected_rows } }").unwrap();
    assert!(tree.contains_key("insert_x"));
    let child = tree.get("insert_x").unwrap().as_ref().unwrap();
    assert!(child.contains_key("affected_rows"));
    // Leaf fields carry no sub-tree.
    assert!(child.get("affected_rows").unwrap().is_none());
}

// ---------------------------------------------------- subset_matches

#[test]
fn subset_ignores_keys_the_expectation_does_not_mention() {
    assert!(subset_matches(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
    assert!(!subset_matches(&json!({"a": 1, "b": 2}), &json!({"a": 1})));
    assert!(!subset_matches(&json!({"a": 1}), &json!({"a": 2})));
}

#[test]
fn subset_arrays_are_a_claim_about_length() {
    assert!(subset_matches(
        &json!([{"a": 1}]),
        &json!([{"a": 1, "b": 2}])
    ));
    assert!(!subset_matches(&json!([]), &json!([1])));
    assert!(!subset_matches(&json!([1]), &json!([1, 1])));
}

#[test]
fn subset_matchers_any_and_present() {
    assert!(subset_matches(&json!({"id": "@any"}), &json!({"id": null})));
    assert!(!subset_matches(
        &json!({"id": "@present"}),
        &json!({"id": null})
    ));
    assert!(subset_matches(
        &json!({"id": "@present"}),
        &json!({"id": 7})
    ));
    assert!(!subset_matches(&json!({"id": "@present"}), &json!({})));
    assert!(!subset_matches(&json!({"id": "@any"}), &json!({})));
}

#[test]
fn subset_numbers_coerce_like_fixtures() {
    assert!(subset_matches(&json!(1), &json!(1.0)));
    assert!(!subset_matches(&json!("1"), &json!(1)));
}

// ---------------------------------------------------- substitute

#[test]
fn a_whole_string_reference_keeps_the_captured_type() {
    let vars = BTreeMap::from([
        ("amount".to_string(), json!(2659)),
        ("id".to_string(), json!("abc")),
    ]);
    assert_eq!(
        substitute(&json!({"amount_minor": "${amount}"}), &vars).unwrap(),
        json!({"amount_minor": 2659})
    );
    assert_eq!(
        substitute(&json!("order ${id} for ${amount}"), &vars).unwrap(),
        json!("order abc for 2659")
    );
    assert!(substitute(&json!("${missing}"), &vars).is_err());
    assert!(substitute(&json!("x ${missing}"), &vars).is_err());
}

// ---------------------------------------------------- matchers

#[test]
fn typed_matchers() {
    let uuid = json!("550e8400-e29b-41d4-a716-446655440900");
    assert!(subset_matches(&json!("@uuid"), &uuid));
    assert!(!subset_matches(&json!("@uuid"), &json!("not-a-uuid")));
    assert!(subset_matches(&json!("@number"), &json!(2.5)));
    assert!(!subset_matches(&json!("@number"), &json!("2")));
    assert!(subset_matches(&json!("@string"), &json!("x")));
    assert!(subset_matches(&json!("@bool"), &json!(false)));
    assert!(subset_matches(&json!("@gt 0"), &json!(1)));
    assert!(!subset_matches(&json!("@gt 0"), &json!(0)));
    assert!(subset_matches(&json!("@gte 0"), &json!(0)));
    assert!(subset_matches(&json!("@lt 10"), &json!(9.5)));
    assert!(subset_matches(&json!("@lte 10"), &json!(10)));
    assert!(!subset_matches(&json!("@gt 0"), &json!("1")));
    assert!(subset_matches(
        &json!("@regex ^TRACK-\\d+$"),
        &json!("TRACK-1")
    ));
    assert!(!subset_matches(
        &json!("@regex ^TRACK-\\d+$"),
        &json!("track-1")
    ));
    assert!(subset_matches(&json!("@len 2"), &json!([1, 2])));
    assert!(subset_matches(&json!("@len 3"), &json!("abc")));
    assert!(!subset_matches(&json!("@len 2"), &json!([1])));
}

#[test]
fn a_literal_at_sign_is_not_a_matcher() {
    assert!(subset_matches(&json!("@handle"), &json!("@handle")));
    assert!(!subset_matches(&json!("@handle"), &json!("other")));
}

// ---------------------------------------------------- vars and for items

#[test]
fn dotted_references_reach_into_a_bound_item() {
    let vars = BTreeMap::from([("item".to_string(), json!({"role": "staff", "n": 2}))]);
    assert_eq!(
        substitute(
            &json!({"as": {"role": "${item.role}"}, "count": "${item.n}"}),
            &vars
        )
        .unwrap(),
        json!({"as": {"role": "staff"}, "count": 2})
    );
    assert!(substitute(&json!("${item.missing}"), &vars).is_err());
}

#[test]
fn a_for_step_does_not_nest() {
    let raw = json!({"for": [1], "do": [{"for": [2], "do": []}]});
    assert!(crate::model::Step::parse(raw).is_err());
}

// ---------------------------------------------------- HTTP-step capture

#[test]
fn a_captured_member_matches_whatever_the_engine_chose() {
    let raw = json!({
        "url": "/mcp",
        "body": {"params": {"name": "mark_pet_sold"}},
        "capture": {
            "call_id": "/result/structuredContent/approval/id",
            "expires_at": "/result/structuredContent/approval/expires_at"
        },
        "response": {"result": {"structuredContent": {"approval": {
            "id": "${call_id}", "status": "pending", "expires_at": "${expires_at}"
        }}}}
    });
    let mut vars = BTreeMap::new();
    let step = crate::model::substitute_http_step(&raw, &vars).unwrap();
    let capture = crate::model::http_capture(&step).unwrap();
    for id in [
        "0b5e6a0e-3d0c-4b8e-9a51-2f0f6c1d7e42",
        "11111111-2222-4333-8444-555555555555",
    ] {
        let actual = json!({"result": {"structuredContent": {"approval": {
            "id": id, "status": "pending", "expires_at": "2026-12-06T10:00:00Z"
        }}}});
        let expected =
            crate::model::bind_captured(&step["response"], &actual, &capture, &mut vars).unwrap();
        assert!(response_matches(&expected, &actual, None), "{expected}");
        assert_eq!(vars["call_id"], json!(id));
    }
    // Every other member is still compared exactly.
    let refused = json!({"result": {"structuredContent": {"approval": {
        "id": "x", "status": "executed", "expires_at": "2026-12-06T10:00:00Z"
    }}}});
    let expected =
        crate::model::bind_captured(&step["response"], &refused, &capture, &mut vars).unwrap();
    assert!(!response_matches(&expected, &refused, None));
}

#[test]
fn a_reference_to_a_name_nothing_captures_is_still_an_error() {
    let vars = BTreeMap::new();
    let raw = json!({
        "url": "/mcp",
        "capture": {"call_id": "/result/structuredContent/approval/id"},
        "response": {"result": {"structuredContent": {"id": "${other}"}}}
    });
    let error = crate::model::substitute_http_step(&raw, &vars).unwrap_err();
    assert!(
        format!("{error}").contains("`other` is neither declared"),
        "{error}"
    );
    // Outside the response, the step's own name is not yet known.
    let raw = json!({
        "url": "/mcp",
        "capture": {"call_id": "/result/structuredContent/approval/id"},
        "body": {"id": "${call_id}"}
    });
    assert!(crate::model::substitute_http_step(&raw, &vars).is_err());
    // A pointer is a pointer.
    let raw = json!({"url": "/mcp", "capture": {"call_id": "result.id"}});
    let error = crate::model::http_capture(&raw).unwrap_err();
    assert!(
        format!("{error}").contains("is not a JSON pointer"),
        "{error}"
    );
    // A value the response does not hold is named.
    let mut vars = BTreeMap::new();
    let capture = BTreeMap::from([("call_id".to_string(), "/result/id".to_string())]);
    let error =
        crate::model::bind_captured(&json!({}), &json!({"result": {}}), &capture, &mut vars)
            .unwrap_err();
    assert!(
        format!("{error}").contains("no value at /result/id"),
        "{error}"
    );
}

#[test]
fn a_captured_value_is_an_id_a_time_or_a_number_and_never_an_outcome() {
    // A boolean, a null, an object or a list is not a value the engine chose:
    // bound at its own place, it would match whatever happened there.
    let actual = json!({"result": {
        "isError": true, "structuredContent": null,
        "content": [{"type": "text"}], "meta": {"a": 1}
    }});
    for (pointer, kind) in [
        ("/result/isError", "a boolean"),
        ("/result/structuredContent", "null"),
        ("/result/content", "a list"),
        ("/result/meta", "an object"),
    ] {
        let mut vars = BTreeMap::new();
        let capture = BTreeMap::from([("outcome".to_string(), pointer.to_string())]);
        let error = crate::model::bind_captured(&json!({}), &actual, &capture, &mut vars)
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!(
                "capture `outcome`: the value at {pointer} is {kind}; a capture holds a string or a number the engine chose, such as an id or a time"
            )
        );
        assert!(vars.is_empty());
    }
    let mut vars = BTreeMap::new();
    let capture = BTreeMap::from([("n".to_string(), "/n".to_string())]);
    crate::model::bind_captured(&json!({}), &json!({"n": 7}), &capture, &mut vars).unwrap();
    assert_eq!(vars["n"], json!(7));
}

#[test]
fn a_placeholder_never_stands_where_the_outcome_is_reported() {
    // `isError`, `status`, `code`, `error` and `errors` say what happened. A
    // placeholder there would make a refusal step pass whatever the engine
    // did, so it is refused before the step runs.
    let vars = BTreeMap::new();
    for key in ["isError", "status", "code", "error", "errors"] {
        let raw = json!({
            "url": "/mcp",
            "capture": {"v": "/result/structuredContent/approval/id"},
            "response": {"result": {"structuredContent": {"approval": {key: "${v}"}}}}
        });
        let error = crate::model::substitute_http_step(&raw, &vars)
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!(
                "`{key}: ${{v}}`: a captured name matches whatever the engine put there, and `{key}` says what happened; write the value it must be"
            )
        );
        // In `allowed_responses` too, and inside a longer string.
        let raw = json!({
            "url": "/mcp",
            "capture": {"v": "/result/id"},
            "allowed_responses": [{"response": {"result": {key: "was ${v}"}}}]
        });
        assert!(crate::model::substitute_http_step(&raw, &vars).is_err());
    }
    // Anywhere else it stands for the engine's choice, as before.
    let raw = json!({
        "url": "/mcp",
        "capture": {"v": "/result/structuredContent/approval/id"},
        "response": {"result": {"isError": false, "structuredContent": {"approval": {"id": "${v}", "status": "pending"}}}}
    });
    assert!(crate::model::substitute_http_step(&raw, &vars).is_ok());
}

#[test]
fn a_captured_value_is_substituted_in_a_later_step() {
    let mut vars = BTreeMap::new();
    let capture = BTreeMap::from([(
        "call_id".to_string(),
        "/result/structuredContent/approval/id".to_string(),
    )]);
    let actual = json!({"result": {"structuredContent": {"approval": {"id": "abc"}}}});
    crate::model::bind_captured(&json!({}), &actual, &capture, &mut vars).unwrap();
    let later = json!({
        "url": "/mcp",
        "body": {"params": {"name": "approve_call", "arguments": {"id": "${call_id}"}}},
        "response": {"result": {"structuredContent": {"id": "${call_id}", "note": "request ${call_id}"}}}
    });
    let step = crate::model::substitute_http_step(&later, &vars).unwrap();
    assert_eq!(step["body"]["params"]["arguments"]["id"], json!("abc"));
    assert_eq!(
        step["response"]["result"]["structuredContent"]["id"],
        json!("abc")
    );
    assert_eq!(
        step["response"]["result"]["structuredContent"]["note"],
        json!("request abc")
    );
    // A step that captures a name again binds it afresh from its response,
    // and its request still uses the value captured before.
    let again = json!({
        "url": "/mcp",
        "body": {"id": "${call_id}"},
        "capture": {"call_id": "/result/id"},
        "response": {"result": {"id": "${call_id}"}}
    });
    let step = crate::model::substitute_http_step(&again, &vars).unwrap();
    assert_eq!(step["body"]["id"], json!("abc"));
    assert_eq!(step["response"]["result"]["id"], json!("${call_id}"));
}

// ---------------------------------------------------- held requests

#[test]
fn a_held_await_counts_one_request_unless_told_otherwise() {
    use crate::model::{Await, Step};
    let parsed = |raw| match Step::parse(raw).unwrap() {
        Step::Await(step) => match step.what {
            Await::Held { held, count } => (held, count),
            other => panic!("not a held await: {other:?}"),
        },
        other => panic!("not an await: {other:?}"),
    };
    assert_eq!(
        parsed(json!({"await": {"held": "/analyze"}})),
        ("/analyze".to_string(), 1)
    );
    assert_eq!(
        parsed(json!({"await": {"held": "/analyze", "count": 2}})),
        ("/analyze".to_string(), 2)
    );
}

#[test]
fn a_held_await_waits_for_as_many_parked_requests_as_it_counts() {
    let stub = crate::provider_stub::spawn();
    stub.set_default(
        "/analyze",
        crate::provider_stub::ScriptedResponse::ok(json!([])),
    );
    stub.hold("/analyze");
    let url = format!("{}/analyze", stub.base_url());
    let first = {
        let url = url.clone();
        std::thread::spawn(move || reqwest::blocking::Client::new().post(url).send())
    };
    let wait = std::time::Duration::from_secs(5);
    assert!(stub.await_held("/analyze", 1, wait));
    assert!(
        !stub.await_held("/analyze", 2, std::time::Duration::from_millis(200)),
        "one parked request is not two"
    );
    let second = std::thread::spawn(move || reqwest::blocking::Client::new().post(url).send());
    assert!(stub.await_held("/analyze", 2, wait));
    stub.release("/analyze");
    assert!(first.join().unwrap().unwrap().status().is_success());
    assert!(second.join().unwrap().unwrap().status().is_success());
}

static NEXT_DIR: AtomicU32 = AtomicU32::new(0);

/// `donat test` of an overlay runs its bases' tests and applies their
/// migrations first: what a package promises must still hold on top of it.
#[test]
fn an_overlay_brings_its_bases_tests_and_migrations() {
    let root = std::env::temp_dir().join(format!(
        "donat_testkit_bases_{}_{}",
        std::process::id(),
        NEXT_DIR.fetch_add(1, Ordering::Relaxed)
    ));
    let write = |rel: &str, text: &str| {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    // core <- billing (its own donat.test.yaml names its migrations) <- app
    write("core/metadata/version.yaml", "version: 3\n");
    write("core/migrations/V1__core.sql", "create table core ();\n");
    write("core/metadata/core_test.yaml", "tests: []\n");
    write(
        "billing/donat.test.yaml",
        "migrations: schema\nengine_env:\n  BILLING_URL: x\n",
    );
    write(
        "billing/schema/V2__billing.sql",
        "create table billing ();\n",
    );
    write(
        "billing/metadata/extends.yaml",
        "extends:\n  - path: ../../core/metadata\n",
    );
    write("billing/metadata/billing_test.yaml", "tests: []\n");
    write(
        "app/metadata/extends.yaml",
        "extends:\n  - path: ../../billing/metadata\n  - path: ../../core/metadata\n",
    );
    write("app/donat.test.yaml", "migrations: migrations\n");
    let root = root.canonicalize().unwrap();
    let app = crate::config::AppTestConfig::load(&root.join("app")).unwrap();
    let names: Vec<_> = app
        .bases
        .iter()
        .map(|base| {
            (
                base.metadata.strip_prefix(&root).unwrap().to_path_buf(),
                base.migrations
                    .as_ref()
                    .map(|m| m.strip_prefix(&root).unwrap().to_path_buf()),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            (
                PathBuf::from("core/metadata"),
                Some(PathBuf::from("core/migrations"))
            ),
            (
                PathBuf::from("billing/metadata"),
                Some(PathBuf::from("billing/schema"))
            ),
        ],
        "core once, before billing; each with its own migrations"
    );
    assert_eq!(
        app.bases[1]
            .engine_env
            .get("BILLING_URL")
            .map(String::as_str),
        Some("x")
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// An application test's `response:` keeps its exact shape and takes the
/// value patterns too: an MCP tool's result carries an id the test cannot
/// know (`transaction_id: "@number"`). A conformance fixture does not.
#[test]
fn an_app_response_takes_value_patterns_and_stays_exact() {
    use crate::matching::{app_response_matches, response_matches};
    let exp = json!({"jsonrpc": "2.0", "id": 1, "result": {"structuredContent": {"transaction_id": "@number", "status": "placed"}, "isError": false}});
    let act = json!({"jsonrpc": "2.0", "id": 1, "result": {"structuredContent": {"transaction_id": 1, "status": "placed"}, "isError": false}});
    assert!(app_response_matches(&exp, &act, None));
    assert!(!response_matches(&exp, &act, None));
    // Still exact: a key the expectation leaves out fails it.
    let more = json!({"jsonrpc": "2.0", "id": 1, "result": {"structuredContent": {"transaction_id": 1, "status": "placed", "extra": true}, "isError": false}});
    assert!(!app_response_matches(&exp, &more, None));
    // A pattern still checks the type.
    let text = json!({"jsonrpc": "2.0", "id": 1, "result": {"structuredContent": {"transaction_id": "1", "status": "placed"}, "isError": false}});
    assert!(!app_response_matches(&exp, &text, None));
    // A string that only starts with `@` is a literal.
    assert!(app_response_matches(
        &json!({"handle": "@donat"}),
        &json!({"handle": "@donat"}),
        None
    ));
}

/// Every kind of step may carry a `description` for the reader; it changes
/// nothing about the step.
#[test]
fn any_step_may_say_what_it_is_for() {
    use crate::model::Step;
    for raw in [
        json!({"description": "Seed a pet", "sql": "insert into pet (name) values ('Rex')"}),
        json!({"description": "As the clerk", "as": {"role": "clerk"}}),
        json!({"description": "List", "url": "/mcp", "body": {}, "response": {}}),
    ] {
        Step::parse(raw.clone()).unwrap_or_else(|e| panic!("{raw}: {e}"));
    }
    let wrong = Step::parse(json!({"description": 1, "sql": "select 1"})).unwrap_err();
    assert_eq!(
        wrong.to_string(),
        "a step's `description` is a sentence, a string"
    );
}
