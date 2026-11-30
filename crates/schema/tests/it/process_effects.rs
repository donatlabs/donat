use std::collections::{BTreeMap, BTreeSet, HashMap};

use donat_catalog_types::Catalog;
use donat_ir::{
    CommandExecutionValue, ProcessStartPolicy, ResolvedCommandEffect, Scalar, TypeRef,
    ValueContractCatalog, ValueContractField, ValueScalar, ValueType,
};
use donat_metadata::Metadata;
use donat_rules::compile_catalog;
use donat_schema::{
    CompiledMultiSourceSchema, FinalizedCommandEffect, MultiSourcePlan, MultiSourcePlanner,
    ProcessEffectContract, ProcessEffectContractCatalog, ProcessEffectContractSource,
    ProcessSignalEffectContract, Session, compile_command_catalog, finalize_command_effects,
};
use serde_json::json;

fn required(scalar: ValueScalar) -> ValueContractField {
    ValueContractField {
        required: true,
        type_ref: TypeRef {
            nullable: false,
            value_type: ValueType::Scalar { scalar },
        },
    }
}

fn contract(fields: impl IntoIterator<Item = (&'static str, ValueScalar)>) -> ValueContractCatalog {
    ValueContractCatalog {
        roots: fields
            .into_iter()
            .map(|(name, scalar)| (name.to_owned(), required(scalar)))
            .collect(),
        named_objects: BTreeMap::new(),
    }
}

fn command_metadata() -> Metadata {
    serde_json::from_value(json!({
        "version": 3,
        "sources": [{
            "name": "default",
            "kind": "postgres",
            "configuration": {
                "connection_info": { "database_url": "postgres://unused" }
            }
        }],
        "commands": [{
            "name": "kickoff",
            "source": "default",
            "permissions": [{ "role": "customer" }],
            "arguments": [
                { "name": "request_id", "type": "uuid!" },
                { "name": "order_id", "type": "uuid!" },
                { "name": "decision", "type": "String!" }
            ],
            "steps": [],
            "result": {
                "order_id": { "arg": "order_id" }
            },
            "idempotency": {
                "key": { "argument": "request_id" },
                "scope": "command"
            },
            "effects": [
                {
                    "start_process": {
                        "process": "checkout",
                        "process_key": { "arg": "order_id" },
                        "input": {
                            "order_id": { "arg": "order_id" }
                        },
                        "idempotency_key": { "argument": "request_id" }
                    }
                },
                {
                    "signal_process": {
                        "process": "approval",
                        "signal": "approval_decision",
                        "correlate": {
                            "order_id": { "arg": "order_id" }
                        },
                        "payload": {
                            "decision": { "arg": "decision" },
                            "optional_note": { "literal": null }
                        },
                        "idempotency_key": { "argument": "request_id" }
                    }
                }
            ]
        }]
    }))
    .expect("command metadata deserializes")
}

fn effect_contracts() -> ProcessEffectContractCatalog {
    let mut approval_payload = contract([("decision", ValueScalar::String)]);
    approval_payload.roots.insert(
        "optional_note".to_owned(),
        ValueContractField {
            required: false,
            type_ref: TypeRef {
                nullable: true,
                value_type: ValueType::Scalar {
                    scalar: ValueScalar::String,
                },
            },
        },
    );
    ProcessEffectContractCatalog {
        sources: BTreeMap::from([(
            "default".to_owned(),
            BTreeMap::from([
                (
                    "approval".to_owned(),
                    ProcessEffectContract {
                        process_name: "approval".to_owned(),
                        current_revision: "approval-r1".to_owned(),
                        start_policy: ProcessStartPolicy::Enabled,
                        start_input: contract([]),
                        process_key: None,
                        caller_session_variables: BTreeMap::new(),
                        person_session_variables: Default::default(),
                        signals: BTreeMap::from([(
                            "approval_decision".to_owned(),
                            ProcessSignalEffectContract {
                                signal_name: "approval_decision".to_owned(),
                                contract_revision: "approval-r1".to_owned(),
                                correlation: contract([("order_id", ValueScalar::Uuid)]),
                                payload: approval_payload,
                                compatible_revisions: BTreeSet::from([
                                    "approval-r1".to_owned(),
                                    "approval-r0".to_owned(),
                                ]),
                            },
                        )]),
                    },
                ),
                (
                    "checkout".to_owned(),
                    ProcessEffectContract {
                        process_name: "checkout".to_owned(),
                        current_revision: "checkout-r4".to_owned(),
                        start_policy: ProcessStartPolicy::RejectRetired,
                        start_input: contract([("order_id", ValueScalar::Uuid)]),
                        process_key: Some(TypeRef {
                            nullable: false,
                            value_type: ValueType::Scalar {
                                scalar: ValueScalar::Uuid,
                            },
                        }),
                        caller_session_variables: BTreeMap::new(),
                        person_session_variables: Default::default(),
                        signals: BTreeMap::new(),
                    },
                ),
            ]),
        )]),
    }
}

fn compiled_commands() -> donat_schema::CompiledCommandCatalog {
    compile_command_catalog(
        &command_metadata(),
        &HashMap::from([("default".to_owned(), Catalog::default())]),
        &compile_catalog(&[], &[]).expect("empty Rules catalog compiles"),
        true,
    )
    .expect("pre-process Commands compile")
}

#[test]
fn process_effect_contract_source_is_neutral_and_object_safe() {
    let catalog = effect_contracts();
    let source: &dyn ProcessEffectContractSource = &catalog;
    let contract = source
        .process_effect_contract("default", "checkout")
        .expect("source-qualified process exists");

    assert_eq!(contract.current_revision, "checkout-r4");
    assert_eq!(contract.start_policy, ProcessStartPolicy::RejectRetired);
    assert!(
        source
            .process_effect_contract("other", "checkout")
            .is_none(),
        "a process name never crosses its database source"
    );
}

#[test]
fn process_effect_finalization_pins_targets_without_changing_command_fingerprint() {
    let commands = compiled_commands();
    let before = commands
        .source("default")
        .unwrap()
        .command("kickoff")
        .unwrap()
        .descriptor()
        .definition_fingerprint
        .clone();

    let finalized =
        finalize_command_effects(commands.clone(), &effect_contracts()).expect("effects finalize");
    let command = finalized
        .source("default")
        .unwrap()
        .command("kickoff")
        .unwrap();

    assert_eq!(command.command.descriptor().definition_fingerprint, before);
    assert_eq!(command.effects.len(), 2);
    match &command.effects[0] {
        FinalizedCommandEffect::Start(effect) => {
            assert_eq!(effect.source, "default");
            assert_eq!(effect.process_name, "checkout");
            assert_eq!(effect.process_revision, "checkout-r4");
            assert_eq!(effect.start_policy, ProcessStartPolicy::RejectRetired);
            assert_eq!(effect.effect_position, 0);
        }
        other => panic!("expected a finalized start effect, got {other:?}"),
    }
    match &command.effects[1] {
        FinalizedCommandEffect::Signal(effect) => {
            assert_eq!(effect.source, "default");
            assert_eq!(effect.process_name, "approval");
            assert_eq!(effect.process_revision, "approval-r1");
            assert_eq!(effect.signal_name, "approval_decision");
            assert_eq!(
                effect.compatible_revisions,
                BTreeSet::from(["approval-r0".to_owned(), "approval-r1".to_owned()])
            );
            assert_eq!(effect.effect_position, 1);
        }
        other => panic!("expected a finalized signal effect, got {other:?}"),
    }
}

#[test]
fn process_effect_finalization_rejects_unknown_signal_and_incompatible_payload() {
    let commands = compiled_commands();
    let mut unknown = effect_contracts();
    unknown
        .sources
        .get_mut("default")
        .unwrap()
        .get_mut("approval")
        .unwrap()
        .signals
        .clear();
    let error = finalize_command_effects(commands.clone(), &unknown)
        .expect_err("an undeclared process signal must fail closed");
    assert_eq!(error.path, "commands[0].effects[1].signal_process.signal");
    assert_eq!(
        error.message,
        "process 'default.approval' has no signal 'approval_decision'"
    );

    let mut incompatible = effect_contracts();
    incompatible
        .sources
        .get_mut("default")
        .unwrap()
        .get_mut("approval")
        .unwrap()
        .signals
        .get_mut("approval_decision")
        .unwrap()
        .payload
        .roots
        .insert("decision".to_owned(), required(ValueScalar::Boolean));
    let error = finalize_command_effects(commands, &incompatible)
        .expect_err("a command payload cannot be widened into the process contract");
    assert_eq!(
        error.path,
        "commands[0].effects[1].signal_process.payload.decision"
    );
    assert_eq!(
        error.message,
        "command effect value of type String! is not assignable to Boolean!"
    );
}

#[test]
fn serving_schema_consumes_the_exact_finalized_effect_snapshot() {
    let metadata = command_metadata();
    let catalogs = HashMap::from([("default".to_owned(), Catalog::default())]);
    let rules = compile_catalog(&[], &[]).expect("empty Rules catalog compiles");
    let contracts = effect_contracts();
    let commands = compile_command_catalog(&metadata, &catalogs, &rules, true)
        .expect("pre-process Commands compile");
    let before = commands
        .source("default")
        .unwrap()
        .command("kickoff")
        .unwrap()
        .descriptor()
        .definition_fingerprint
        .clone();
    let finalized =
        finalize_command_effects(commands, &contracts).expect("process effects finalize");

    let schema = CompiledMultiSourceSchema::compile_with_command_catalog_and_process_effects(
        &metadata, &catalogs, &rules, &finalized, &contracts, true,
    )
    .expect("serving schema accepts the co-compiled effect snapshot");

    assert_eq!(
        schema
            .command_catalog()
            .source("default")
            .unwrap()
            .command("kickoff")
            .unwrap()
            .descriptor()
            .definition_fingerprint,
        before
    );

    let mut stale = finalized;
    stale
        .sources
        .get_mut("default")
        .unwrap()
        .commands
        .get_mut("kickoff")
        .unwrap()
        .effects
        .pop();
    let error = CompiledMultiSourceSchema::compile_with_command_catalog_and_process_effects(
        &metadata, &catalogs, &rules, &stale, &contracts, true,
    )
    .expect_err("a stale finalized effect list must fail closed");
    assert_eq!(error.path, "commands[0].effects");
    assert_eq!(
        error.message,
        "finalized command effects do not match the process contract snapshot"
    );
}

#[test]
fn request_planner_lowers_finalized_effects_to_closed_source_local_ir() {
    let metadata = command_metadata();
    let catalogs = HashMap::from([("default".to_owned(), Catalog::default())]);
    let rules = compile_catalog(&[], &[]).expect("empty Rules catalog compiles");
    let contracts = effect_contracts();
    let commands = compile_command_catalog(&metadata, &catalogs, &rules, true)
        .expect("pre-process Commands compile");
    let finalized =
        finalize_command_effects(commands, &contracts).expect("process effects finalize");
    let schema = CompiledMultiSourceSchema::compile_with_command_catalog_and_process_effects(
        &metadata, &catalogs, &rules, &finalized, &contracts, true,
    )
    .expect("serving schema retains the finalized effect snapshot");
    let planner = MultiSourcePlanner::from_compiled(&metadata, &catalogs, &schema)
        .expect("request planner binds the immutable serving snapshot");
    let document = graphql_parser::parse_query::<String>(
        r#"
        mutation {
          kickoff(
            request_id: "550e8400-e29b-41d4-a716-446655440001"
            order_id: "550e8400-e29b-41d4-a716-446655440002"
            decision: "approved"
          ) {
            order_id
          }
        }
        "#,
    )
    .expect("effect-bearing command query parses")
    .into_static();
    let plan = planner
        .plan(
            &document,
            None,
            &serde_json::Map::new(),
            &Session {
                role: "customer".to_owned(),
                vars: HashMap::new(),
                backend_request: false,
            },
        )
        .expect("effect-bearing command plans");
    let MultiSourcePlan::Mutation { roots, .. } = plan else {
        panic!("expected a mutation plan");
    };
    let donat_ir::MutationRoot::Command { command, .. } = &roots[0] else {
        panic!("expected a command root");
    };

    assert_eq!(command.effects.len(), 2);
    let ResolvedCommandEffect::StartProcess(start) = &command.effects[0] else {
        panic!("first effect must be a resolved start");
    };
    assert_eq!(start.source, "default");
    assert_eq!(start.process_name, "checkout");
    assert_eq!(start.process_revision, "checkout-r4");
    assert_eq!(start.start_policy, ProcessStartPolicy::RejectRetired);
    assert_eq!(start.effect_position, 0);
    assert!(matches!(
        start.input.get("order_id"),
        Some(CommandExecutionValue::Scalar {
            value: Scalar::Json(value),
            pg_type,
        }) if value == "550e8400-e29b-41d4-a716-446655440002" && pg_type == "uuid"
    ));

    let ResolvedCommandEffect::SignalProcess(signal) = &command.effects[1] else {
        panic!("second effect must be a resolved signal");
    };
    assert_eq!(signal.source, "default");
    assert_eq!(signal.process_name, "approval");
    assert_eq!(signal.process_revision, "approval-r1");
    assert_eq!(signal.signal_name, "approval_decision");
    assert_eq!(signal.effect_position, 1);
    assert!(matches!(
        signal.payload.get("decision"),
        Some(CommandExecutionValue::Scalar {
            value: Scalar::Json(value),
            pg_type,
        }) if value == "approved" && pg_type == "text"
    ));
}

/// ADR declarative-saas/102: the person a request of the Process is made for
/// is kept beside the caller session when the starting session names one,
/// left out when it does not — the start still plans — and never kept from a
/// trigger's `invoke` session, whatever its row bound.
#[test]
fn process_start_effect_keeps_the_person_only_from_a_session_that_names_one() {
    let metadata = command_metadata();
    let catalogs = HashMap::from([("default".to_owned(), Catalog::default())]);
    let rules = compile_catalog(&[], &[]).expect("empty Rules catalog compiles");
    let mut contracts = effect_contracts();
    let checkout = contracts
        .sources
        .get_mut("default")
        .unwrap()
        .get_mut("checkout")
        .unwrap();
    checkout.caller_session_variables = BTreeMap::from([("customer".to_owned(), BTreeSet::new())]);
    checkout.person_session_variables = BTreeSet::from(["x-donat-user-id".to_owned()]);
    let commands = compile_command_catalog(&metadata, &catalogs, &rules, true)
        .expect("pre-process Commands compile");
    let finalized =
        finalize_command_effects(commands, &contracts).expect("process effects finalize");
    let schema = CompiledMultiSourceSchema::compile_with_command_catalog_and_process_effects(
        &metadata, &catalogs, &rules, &finalized, &contracts, true,
    )
    .expect("serving schema retains caller Process contracts");
    let planner = MultiSourcePlanner::from_compiled(&metadata, &catalogs, &schema)
        .expect("request planner binds the immutable serving snapshot");
    let document = graphql_parser::parse_query::<String>(
        r#"
        mutation {
          kickoff(
            request_id: "550e8400-e29b-41d4-a716-446655440001"
            order_id: "550e8400-e29b-41d4-a716-446655440002"
            decision: "approved"
          ) {
            order_id
          }
        }
        "#,
    )
    .expect("effect-bearing command query parses")
    .into_static();
    let kept = |vars: &[(&str, &str)]| {
        let session = Session {
            role: "customer".to_owned(),
            vars: vars
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            backend_request: false,
        };
        let plan = planner
            .plan(&document, None, &serde_json::Map::new(), &session)
            .expect("the start plans with or without a person");
        let MultiSourcePlan::Mutation { roots, .. } = plan else {
            panic!("expected a mutation plan");
        };
        let donat_ir::MutationRoot::Command { command, .. } = &roots[0] else {
            panic!("expected a command root");
        };
        let ResolvedCommandEffect::StartProcess(start) = &command.effects[0] else {
            panic!("first effect must be a resolved start");
        };
        assert_eq!(start.caller_role.as_deref(), Some("customer"));
        start
            .caller_session_variables
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(kept(&[("x-donat-user-id", "alice")]), ["x-donat-user-id"]);
    assert!(kept(&[]).is_empty());
    // A trigger's session keeps no person, and says nobody acted.
    assert_eq!(
        kept(&[
            ("x-donat-user-id", "alice"),
            (donat_metadata::INVOKED_SESSION_VARIABLE, "invoke"),
        ]),
        [donat_metadata::INVOKED_SESSION_VARIABLE]
    );
}

#[test]
fn process_start_effect_persists_only_the_compiled_caller_session_subset() {
    let metadata = command_metadata();
    let catalogs = HashMap::from([("default".to_owned(), Catalog::default())]);
    let rules = compile_catalog(&[], &[]).expect("empty Rules catalog compiles");
    let mut contracts = effect_contracts();
    contracts
        .sources
        .get_mut("default")
        .unwrap()
        .get_mut("checkout")
        .unwrap()
        .caller_session_variables = BTreeMap::from([(
        "customer".to_owned(),
        BTreeSet::from(["x-donat-user-id".to_owned()]),
    )]);
    let commands = compile_command_catalog(&metadata, &catalogs, &rules, true)
        .expect("pre-process Commands compile");
    let finalized =
        finalize_command_effects(commands, &contracts).expect("process effects finalize");
    let schema = CompiledMultiSourceSchema::compile_with_command_catalog_and_process_effects(
        &metadata, &catalogs, &rules, &finalized, &contracts, true,
    )
    .expect("serving schema retains caller Process contracts");
    let planner = MultiSourcePlanner::from_compiled(&metadata, &catalogs, &schema)
        .expect("request planner binds the immutable serving snapshot");
    let document = graphql_parser::parse_query::<String>(
        r#"
        mutation {
          kickoff(
            request_id: "550e8400-e29b-41d4-a716-446655440001"
            order_id: "550e8400-e29b-41d4-a716-446655440002"
            decision: "approved"
          ) {
            order_id
          }
        }
        "#,
    )
    .expect("effect-bearing command query parses")
    .into_static();
    let session = Session {
        role: "customer".to_owned(),
        vars: HashMap::from([
            (
                "x-donat-user-id".to_owned(),
                "550e8400-e29b-41d4-a716-446655440099".to_owned(),
            ),
            (
                "x-unrelated-request-header".to_owned(),
                "must-not-be-persisted".to_owned(),
            ),
        ]),
        backend_request: false,
    };
    let plan = planner
        .plan(&document, None, &serde_json::Map::new(), &session)
        .expect("the complete caller session plans");
    let MultiSourcePlan::Mutation { roots, .. } = plan else {
        panic!("expected a mutation plan");
    };
    let donat_ir::MutationRoot::Command { command, .. } = &roots[0] else {
        panic!("expected a command root");
    };
    let ResolvedCommandEffect::StartProcess(start) = &command.effects[0] else {
        panic!("first effect must be a resolved start");
    };
    assert_eq!(start.caller_role.as_deref(), Some("customer"));
    assert_eq!(
        start
            .caller_session_variables
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["x-donat-user-id"]
    );
    assert!(matches!(
        start.caller_session_variables.get("x-donat-user-id"),
        Some(CommandExecutionValue::Scalar {
            value: Scalar::Json(value),
            pg_type,
        }) if value == "550e8400-e29b-41d4-a716-446655440099" && pg_type == "text"
    ));

    let missing = planner
        .plan(
            &document,
            None,
            &serde_json::Map::new(),
            &Session {
                role: "customer".to_owned(),
                vars: HashMap::new(),
                backend_request: false,
            },
        )
        .expect_err("a missing compiled caller variable must fail before SQL");
    assert_eq!(
        missing.message,
        "missing session variable: \"x-donat-user-id\""
    );
}

/// A Process input contract inlines a declared input object, while a Command
/// argument keeps its nominal reference. Both describe the same closed
/// contract, so passing the typed list into the Process must be assignable.
#[test]
fn process_effect_accepts_a_named_input_object_against_its_inlined_contract() {
    let metadata: Metadata = serde_json::from_value(json!({
        "version": 3,
        "sources": [{
            "name": "default",
            "kind": "postgres",
            "configuration": {
                "connection_info": { "database_url": "postgres://unused" }
            }
        }],
        "custom_types": {
            "input_objects": [{
                "name": "ReturnLine",
                "fields": [
                    { "name": "order_line_id", "type": "uuid!" },
                    { "name": "requested_quantity", "type": "Int!" }
                ]
            }]
        },
        "commands": [{
            "name": "start_return",
            "source": "default",
            "permissions": [{ "role": "customer" }],
            "arguments": [
                { "name": "request_id", "type": "uuid!" },
                { "name": "lines", "type": "[ReturnLine!]!" }
            ],
            "steps": [],
            "result": { "request_id": { "arg": "request_id" } },
            "idempotency": {
                "key": { "argument": "request_id" },
                "scope": "command"
            },
            "effects": [{
                "start_process": {
                    "process": "returns",
                    "input": { "lines": { "arg": "lines" } },
                    "idempotency_key": { "argument": "request_id" }
                }
            }]
        }]
    }))
    .expect("named input-object command metadata deserializes");

    let commands = compile_command_catalog(
        &metadata,
        &HashMap::from([("default".to_owned(), Catalog::default())]),
        &compile_catalog(&[], &[]).expect("empty Rules catalog compiles"),
        true,
    )
    .expect("pre-process Commands compile");

    let element = TypeRef {
        nullable: false,
        value_type: ValueType::Object {
            fields: BTreeMap::from([
                ("order_line_id".to_owned(), required(ValueScalar::Uuid)),
                (
                    "requested_quantity".to_owned(),
                    required(ValueScalar::Int32),
                ),
            ]),
        },
    };
    let contracts = ProcessEffectContractCatalog {
        sources: BTreeMap::from([(
            "default".to_owned(),
            BTreeMap::from([(
                "returns".to_owned(),
                ProcessEffectContract {
                    process_name: "returns".to_owned(),
                    current_revision: "returns-r1".to_owned(),
                    start_policy: ProcessStartPolicy::Enabled,
                    start_input: ValueContractCatalog {
                        roots: BTreeMap::from([(
                            "lines".to_owned(),
                            ValueContractField {
                                required: true,
                                type_ref: TypeRef {
                                    nullable: false,
                                    value_type: ValueType::List {
                                        element: Box::new(element),
                                    },
                                },
                            },
                        )]),
                        named_objects: BTreeMap::new(),
                    },
                    process_key: None,
                    caller_session_variables: BTreeMap::new(),
                    person_session_variables: Default::default(),
                    signals: BTreeMap::new(),
                },
            )]),
        )]),
    };

    finalize_command_effects(commands, &contracts)
        .expect("a named input object is assignable to its own inlined contract");
}
