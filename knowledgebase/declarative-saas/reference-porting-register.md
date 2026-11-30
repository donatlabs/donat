# Reference porting register

This register is the authoritative provenance record for the declarative SaaS
runtime. A specification may summarize entries, but an implementation may not
copy, vendor, generate from, or adapt an upstream file until this register has
the required immutable record.

## Admission rule

A source-level port is allowed only when all of the following are recorded in
the same pull request before the imported artifact:

1. upstream repository URL and full immutable commit;
2. exact source file or generated-artifact path and SHA-256;
3. license classification and the required copyright or NOTICE text;
4. destination path in this repository and the responsible module;
5. the Donat test that was added first and failed before the implementation;
6. review of every copied diff, including any generated output.

Apache-2.0, MIT, and BSD-compatible sources are eligible only after that
record. Non-permissive sources are behavior-only references: no source file,
fixture, generated artifact, or large verbatim text may be copied. A future
port creates or updates root THIRD_PARTY_NOTICES.md before it lands. This
register does not waive upstream obligations.

## Active references

| ID | Upstream and revision | Exact source surface | License | Status and permitted use | First Donat test destination |
| --- | --- | --- | --- | --- | --- |
| DONAT-NATIVE | current repository revision at implementation time | crates/metadata, catalog, schema, ir, sqlgen, server, conformance | Apache-2.0 | native source; extend established patterns rather than copy external code | crate-local unit/insta plus crates/conformance |
| CEL-0252 | google/cel-spec cb51b4176013ad19bd00df94be273c322916a620 | doc/, conformance/proto2/, conformance/proto3/, conformance/test/ | Apache-2.0 | behavior and selected expected-value cases only; no protobuf or generated Go is planned | crates/rules tests and command/process integration |
| TEMPORAL-RUST | temporalio/sdk-rust d2769368df9077a311537431ff4594c9c14db4e7 | ARCHITECTURE.md, crates/sdk-core/, crates/workflow/ | MIT | durable-history, replay, lease, and retry behavior only; no Temporal client, server, protocol, or source import | crates/server process integration |
| STRIPE-OAS | stripe/openapi 6dfda253ec9229dd4d20e0cac3ec9b1ff31fac69 | openapi/spec3.json, openapi/fixtures3.json | MIT | Checkout contract reference; an individual schema/generated artifact is eligible but no file is copied yet | crates/server connectors/stripe contract tests |
| STRIPE-MOCK | stripe/stripe-mock 3f370d112ba55a8a12c09b162547ba32f26b9693 | executable release; main_test.go, server/, spec/ for behavior reading | MIT | black-box test server only; Go source is not compiled or ported | connector stripe-mock integration test |
| AIRBYTE-STRIPE | airbytehq/airbyte 32ec364b51e96f748e6aea28bbbac2dd9aac8bd9 | source-stripe manifest.yaml, acceptance-test-config.yml, integration_tests/, unit_tests/ | ELv2 | behavior and test-category reference only; no source or fixture copy | Donat-owned Stripe acceptance fixtures |
| TEMPORAL-DOCS | [Temporal safe deployments](https://docs.temporal.io/develop/safe-deployments), accessed 2026-07-28 | deployment compatibility and worker versioning concepts | documentation | behavior-only reference for revision ABI fencing; no code, fixture, or text copy | process rolling-deploy integration tests |
| AWS-SFN-DOCS | [AWS Step Functions Task](https://docs.aws.amazon.com/step-functions/latest/dg/state-task.html) and [error handling](https://docs.aws.amazon.com/step-functions/latest/dg/concepts-error-handling.html), accessed 2026-07-28 | task timeout and typed error-routing concepts | documentation | behavior-only reference for distinct activity deadlines and on_error routes; no code, fixture, or text copy | process timeout/error-route tests |
| CAMUNDA-DMN-DOCS | [Camunda decision-table hit policies](https://docs.camunda.io/docs/8.8/components/modeler/dmn/decision-table-hit-policy/), accessed 2026-07-28 | first/unique decision-table semantics | documentation | behavior-only reference; no code, fixture, or text copy | rules decision-table tests |
| INNGEST-DOCS | [Inngest concurrency](https://www.inngest.com/docs/guides/concurrency) and [throttling](https://www.inngest.com/docs/guides/throttling), accessed 2026-07-28 | deployment-wide concurrency and throttling concepts | documentation | behavior-only reference for shared operation capacity; no code, fixture, or text copy | two-worker capacity integration tests |
| LITELLM-SSO | [BerriAI/litellm](https://github.com/BerriAI/litellm) ccb97776b12b23392c77c0837d471b6dbcb3f5bd | `litellm/proxy/management_endpoints/ui_sso.py`, `litellm/proxy/auth/auth_checks.py`, `litellm/rust/crates/repositories/src/user/` and the files listed in `knowledgebase/api-surfaces/research-sso-reference-behaviour.md` §0 | MIT; `litellm/enterprise/` is under a commercial license and was not read | behavior only: sign-in flow, user resolution order, claim and role mapping, admission rules; no source, fixture, or text copy, and the weak spots in §12.2 of the research note are deliberately not reproduced | `crates/conformance/tests/it/sso_login.rs`, `crates/conformance/tests/it/auth_login.rs` |
| LITELLM-AUTH | [BerriAI/litellm](https://github.com/BerriAI/litellm) 6d8c2e009e512c0932b6577f0fa4dcbaff4528be | `litellm/proxy/mcp_server/gateway_dcr_flow.py` (refresh grant, RFC 7009 revocation), `litellm/proxy/auth/password_policy.py`, `litellm/proxy/auth/login_utils.py`, and the files each PORT-2026-02x record below names | MIT (root `LICENSE`); `litellm/enterprise/` is under a commercial license and was not read | source-level translation of the functions in PORT-2026-021, PORT-2026-022…; behaviour reference for connections and revocation (`gateway_dcr_flow.py`) and for access keys — expiry, rotation grace, revocation, service accounts (`litellm/proxy/management_endpoints/key_management_endpoints.py`), with no code translated; no file copied verbatim; no identifier, comment, message, key or environment variable in donat names the upstream | `crates/conformance/tests/it/mcp_oauth.rs`, `crates/conformance/tests/it/auth_login.rs` |
| LITELLM-SPEND-LOGS | [BerriAI/litellm](https://github.com/BerriAI/litellm) 6d8c2e009e512c0932b6577f0fa4dcbaff4528be | `litellm/proxy/db/spend_log_batching.py`; behaviour only: `litellm/proxy/schema.prisma` (`model LiteLLM_SpendLogs`, the `LiteLLM_Daily*Spend` models), `litellm/proxy/db/db_spend_update_writer.py`, `litellm/proxy/db/db_transaction_queue/spend_log_cleanup.py`; read and not ported: `litellm/proxy/db/daily_spend_bulk_upsert.py`, `litellm/proxy/db/spend_log_tool_index.py` | MIT, "Copyright (c) 2023 Berri AI" (root `LICENSE`); `litellm/enterprise/` is under a commercial license and was not opened; the `premium_user` run-time gate in some of these files does not change their license | source-level translation of the functions in PORT-2026-030 and 031; the table's shape, the timed flush, the re-queue of a failed flush and the bounded retention deletes taken as behaviour; no file copied verbatim; no identifier, comment, message or key in donat names the upstream | `crates/server/src/journal` tests; `crates/conformance/tests/it/mcp_journal.rs` |
| LITELLM-MCP-GATEWAY | [BerriAI/litellm](https://github.com/BerriAI/litellm) 6d8c2e009e512c0932b6577f0fa4dcbaff4528be | `litellm/proxy/mcp_server/` (`AGENTS.md`, `upstream.py`, `utils.py`, `tool_catalog_guard.py`, `mcp_server_manager.py`, `faults/`), `litellm/proxy/guardrails/guardrail_hooks/mcp_end_user_permission/`, `mcp_security/`, `mcp_jwt_signer/` — paths, lines and hashes in `specs/021-mcp-gateway.md` § The behaviour reference | MIT; `litellm/enterprise/` is under a commercial license and was not read | behaviour only: a pinned tool catalog with drift reported and never adopted, the fault class alone deciding the sentence, the first text of an `isError` result relayed and bounded, fail-closed credentials, no forwarding of the caller's credential (refused, as are stdio upstreams and a live per-credential tool cache); no code, fixture or text copied | `crates/conformance/tests/it/mcp_gateway.rs` |
| RYU-JS-1.0.2 | [boa-dev/ryu-js](https://github.com/boa-dev/ryu-js) b8e8098f350af02a1ad7d21488ed41ab71ec5438 | `src/pretty/mod.rs`, `tests/d2s_test.rs`, crates.io package `ryu-js` 1.0.2 | Apache-2.0 OR BSL-1.0; Donat selects Apache-2.0 | compiled dependency for RFC 8785 / ECMAScript finite-binary64 formatting only; no upstream source is copied | `crates/connector-catalog/tests/it/remediation_red.rs` |
| MEDUSA-PETSHOP-BEHAVIOR | [medusajs/medusa](https://github.com/medusajs/medusa) 5b732d40ee78e4c9973fdb1e0ac247b319611f51 | store catalogue, cart, checkout, payment, fulfilment, cancellation, and refund behavior | MIT; behavior-only reference | no upstream bytes are copied; independently author Donat-owned executable store behavior | `examples/petshop/metadata/**/*_test.yaml` |
| SALEOR-PETSHOP-BEHAVIOR | [saleor/saleor](https://github.com/saleor/saleor) 8e6164e3d12327496660f91f836d5c3222d8d2b6 | product catalogue, checkout, order, payment, fulfilment, and refund behavior | BSD-3-Clause; behavior-only reference | no upstream bytes are copied; independently author Donat-owned executable store behavior | `examples/petshop/metadata/**/*_test.yaml` |
| SPREE-PETSHOP-BEHAVIOR | [spree/spree](https://github.com/spree/spree) b839535c9e634d61196b5ab341cd2b1ec062526c | storefront, cart, order, payment, fulfilment, cancellation, and refund behavior | BSD-3-Clause; behavior-only reference | no upstream bytes are copied; independently author Donat-owned executable store behavior | `examples/petshop/metadata/**/*_test.yaml` |
| LIBERATION-FONTS-2.1.5 | [liberationfonts/liberation-fonts](https://github.com/liberationfonts/liberation-fonts) release `2.1.5`, as packaged by Debian `fonts-liberation` 1:2.1.5-3 | `LiberationSans-{Regular,Bold,Italic,BoldItalic}.ttf`, `LiberationMono-{Regular,Bold,Italic,BoldItalic}.ttf` | SIL OFL 1.1 | embedded asset; the eight upstream `.ttf` files are copied verbatim into `crates/connectors/assets/fonts` and compiled into the binary; no glyph or table is modified; notice and per-file SHA-256 in root `THIRD_PARTY_NOTICES.md` | `crates/connectors/tests/local_document.rs::pdf_uses_only_embedded_fonts` |
| TYPST-0.15.1 | crates.io packages `typst`, `typst-layout`, `typst-pdf` 0.15.1 | compiled dependency; `typst::World` is implemented by Donat in `crates/connectors/src/local/document/world.rs` | Apache-2.0 | compiled dependency only; no upstream source is copied, and the sandbox (file resolution, package denial, fonts, clock) is Donat-owned | `crates/connectors/tests/local_document.rs::pdf_world_denies_filesystem_and_packages` |
| MRML-6.0.1 | crates.io package `mrml` 6.0.1 | compiled dependency; MJML parse and render only, with `default-features = false` so no HTTP or filesystem include loader is built | MIT | compiled dependency only; no upstream source is copied; interpolation and escaping are Donat-owned | `crates/connectors/tests/local_document.rs::email_render_escapes_by_default` |
| RUST-XLSXWRITER-0.97.1 | crates.io package `rust_xlsxwriter` 0.97.1 | compiled dependency; workbook writing only | MIT OR Apache-2.0; Donat selects Apache-2.0 | compiled dependency only; no upstream source is copied; formula-injection defence and the typed-cell mapping are Donat-owned | `crates/connectors/tests/local_document.rs::spreadsheet_rejects_formula_injection` |
| ICALENDAR-0.17.13 | crates.io package `icalendar` 0.17.13 | compiled dependency; iCalendar building and parsing | MIT OR Apache-2.0; Donat selects Apache-2.0 | compiled dependency only; no upstream source is copied; UID and DTSTAMP policy is Donat-owned | `crates/connectors/tests/local_document.rs::calendar_uid_comes_from_input` |
| QRCODE-0.14.1 | crates.io package `qrcode` 0.14.1 | compiled dependency; matrix encoding through `qrcode::bits` and the module grid only, with `default-features = false` so neither the `image` nor the `svg` renderer is built | MIT OR Apache-2.0; Donat selects Apache-2.0 | compiled dependency only; no upstream source is copied; the payload typing, the pre-render capacity check, and both output writers are Donat-owned | `crates/connectors/tests/it/local_code.rs::qr_capacity_is_checked_before_render` |
| BARCODERS-2.0.0 | crates.io package `barcoders` 2.0.0 | compiled dependency; Code128, Code39, and EAN-13 module encoding only, with `default-features = false` so the `ascii`, `json`, and `svg` generators are not built | MIT | compiled dependency only; no upstream source is copied; the raster and SVG layout are Donat-owned | `crates/connectors/tests/it/local_code.rs::code_render_is_deterministic` |
| IMAGE-0.25.10 | crates.io package `image` 0.25.10 | compiled dependency; PNG, JPEG, GIF, and WebP decoding plus PNG and JPEG encoding, with `default-features = false` so the feature list is the format allowlist | MIT OR Apache-2.0; Donat selects Apache-2.0 | compiled dependency only; no upstream source is copied; the fixed decode order — allowlist, header format, pre-allocation dimension check, decoder limits, frame probe, metadata-dropping re-encode — is Donat-owned | `crates/connectors/tests/local_image.rs::image_dimensions_are_checked_before_allocation` |
| CALAMINE-0.36.0 | crates.io package `calamine` 0.36.0 | compiled dependency; `.xlsx` reading only — sheet ranges, cached formula values, the workbook's 1904 flag, and `ExcelDateTime::to_ymd_hms_milli` — with `default-features = false` so neither the `dates`/`chrono` conversions nor the `picture` extractor is built | MIT | compiled dependency only; no upstream source is copied; the archive guard that runs before it, the declared-schema binding, and every coercion rule are Donat-owned | `crates/connectors/tests/local_ingest.rs::ingest_date_systems_are_exact` |
| CSV-1.4.0 | crates.io package `csv` 1.4.0 | compiled dependency; record reading only | Unlicense OR MIT; Donat selects MIT | compiled dependency only; no upstream source is copied; the header binding, the row bounds, and the coercion rules are Donat-owned | `crates/connectors/tests/local_ingest.rs::ingest_is_deterministic` |
| ZIP-8.6.0 | crates.io package `zip` 8.6.0 | compiled dependency; central-directory reading and deflate extraction, with `default-features = false` so `deflate` is the only compression method built | MIT | compiled dependency only; no upstream source is copied; the ordered bounds — entry count and declared expansion before extraction, real uncompressed bytes during it — are Donat-owned | `crates/connectors/tests/local_ingest.rs::ingest_bounds_precede_decompression` |
| RRULE-0.14.0 | crates.io package `rrule` 0.14.0 | compiled dependency; RFC 5545 `RRULE` parsing, validation, and occurrence iteration only, with `default-features = false` so neither the `cli-tool` binary nor the deprecated `exrule` handling is built | MIT OR Apache-2.0; Donat selects Apache-2.0 | compiled dependency only; no upstream source is copied. The expansion is driven over naive wall-clock time and the zone is resolved by Donat, so the library's own DST behaviour never runs; the pre-expansion boundedness arithmetic, the declared DST policy, and the refusal of anything that would read the machine's timezone are Donat-owned | `crates/connectors/src/local/recurrence.rs::recurrence_rejects_unbounded_rules` |
| WRENAI-CONTEXT | [Canner/WrenAI](https://github.com/Canner/WrenAI) 7ec42c34e26ae883d7a8dbed8423a936463b592d | `core/wren-context-loader/src/project.rs`, `core/wren/src/wren/memory/{markdown.py,index_backend.py,schema_indexer.py,store.py,cli.py}`, `core/wren/src/wren/context_adapter.py`, `core/wren/src/wren/mcp_server.py`, `core/wren/src/wren/skills_content/usage/SKILL.md`, `core/wren/src/wren/skills_content/usage/references/memory.md` | Apache-2.0 (root `LICENSE` path map; `core/wren/pyproject.toml`, `core/wren-context-loader/Cargo.toml`) | source-level translation of the functions in PORT-2026-001…009 and PORT-2026-010…013; interface reference for the context tools' names, arguments and result keys (`WRENAI-CONTEXT-TOOLS`) and for the write tool's (`WRENAI-STORE-QUERY`); behaviour reference `WRENAI-STORE-SOURCE`; no file copied verbatim; no identifier, comment, message or key in donat names the upstream | `crates/metadata/src/knowledge.rs` tests; `crates/server/src/mcp/context` tests, `crates/conformance/tests/it/mcp_context.rs` and `crates/conformance/tests/it/mcp_stored_queries.rs` |
| WRENAI-METRICS | [Canner/WrenAI](https://github.com/Canner/WrenAI) 7ec42c34e26ae883d7a8dbed8423a936463b592d | `core/wren-core/core/src/mdl/{cube.rs,lineage.rs}`, `core/wren-core-base/manifest-macro/src/lib.rs`, `core/wren/src/wren/{mcp_server.py,cube_cli.py}`, `core/wren/src/wren/memory/schema_indexer.py` (cube blocks); behaviour only: `core/wren-core-base/src/mdl/builder.rs`, `core/wren/src/wren/{context.py,_json_values.py}`, `core/wren-mdl/mdl.schema.json` | Apache-2.0 (root `LICENSE` path map) | source-level translation of the functions in PORT-2026-014…020; SQL generation and filter rendering re-implemented against donat's IR with the reference as behaviour only (`WRENAI-METRICS-SQL`); no file copied verbatim; no identifier, comment, message or key in donat names the upstream | `crates/metadata/src/cubes.rs`, `crates/schema/src/metrics.rs`, `crates/server/src/mcp/metrics.rs` tests; `crates/conformance/tests/it/mcp_metrics.rs` |
| LITELLM-HELM | [BerriAI/litellm](https://github.com/BerriAI/litellm) 6d8c2e009e512c0932b6577f0fa4dcbaff4528be | `litellm/deploy/helm/litellm/` (chart), `litellm/deploy/terraform/litellm/` (README, `aws/versions.tf`, `aws/examples/default/{providers,versions}.tf`, `aws/tests/images.tftest.hcl`), `.github/workflows/test-terraform-modules.yml` | MIT (root `LICENSE`, "Copyright (c) 2023 Berri AI"); `litellm/enterprise/` is under a commercial license and was not read | source-level adaptation of deploy artefacts in PORT-2026-023…029: structure, helper templates, values layout and comments, rewritten around donat's commands, endpoints and drain; no engine code; no file in the chart or module names the upstream except its notice | `scripts/check_helm_chart.py` and `deploy/terraform/donat/tests/values.tftest.hcl`, run by `.github/workflows/deploy.yml` |
| GRAPHITI-DOCS | [getzep/graphiti](https://github.com/getzep/graphiti) project documentation (README, "bi-temporal data model"), read 2026-11-29 | facts as edges with a period of validity (`valid_at`, `invalid_at`); a newer fact that contradicts an older one ends the older instead of deleting it | Apache-2.0 (documentation read only) | behaviour-only reference for `remember_fact` / `recall_facts` (ADR api-surfaces/030); no source, prompt, fixture or text copied; no graph, embedding or model in the engine — the client's agent states the fact and the engine keys it on (about, topic) | `crates/conformance/tests/it/agent_facts.rs` |
| PRESIDIO-HTTP | [microsoft/presidio](https://github.com/microsoft/presidio) documentation of the analyzer and anonymizer HTTP APIs, read 2026-11-30 | `POST /analyze` (`text`, `language` → a JSON array of `{entity_type, start, end, score, analysis_explanation, recognition_metadata}`, the last two kept as they come) and `POST /anonymize` (`text`, `analyzer_results`, `anonymizers` → `{text, items}`) | MIT | behaviour reference for the request and answer shapes the `examples/support-notes` connectors declare; no code, fixture or text copied; Presidio runs as the deployment's own service | `examples/support-notes/metadata/flows/note-redaction_test.yaml` |
| AGENT-PLUGINS-SCHEMAS-1.0.0 | [agentplugins/agent-plugins-spec](https://github.com/agentplugins/agent-plugins-spec) 6395e8906b30e2f333b792bfaa981d790993d56f | `schemas/1.0.0/plugin.schema.json` (SHA-256 `0a4aad95ce337878ad38802ebf0daa3fde76abe3f65400c86bcbb1ec0b3ab883`), `schemas/1.0.0/mcp.schema.json` (`6539175bfcdf43085855183e86da40ea94b166547a72b47ae9a0a390516d3acb`), `LICENSES/Apache-2.0.txt` (`cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30`); behaviour reference: `spec/1.0.0.md` | Apache-2.0 for schemas (upstream `LICENSE.md`); the specification text is CC BY 4.0 and was not copied | vendored verbatim into `scripts/vendor/agent-plugins/` with its licence and a `SOURCE` file; read only by a CI check, never by the engine; the hashes are checked before use; the spec's rules that JSON Schema cannot express (skill discovery, URL and path rules, version agreement) are re-implemented in Python | `scripts/check_agent_plugin.py --self-test`, run by `.github/workflows/ci.yml` |

## Verified behavior references

### RYU-JS-1.0.2 — RFC 8785 number-format dependency

- Upstream: [boa-dev/ryu-js](https://github.com/boa-dev/ryu-js) @
  `b8e8098f350af02a1ad7d21488ed41ab71ec5438`
- Crates.io package checksum:
  `dd29631678d6fb0903b69223673e122c32e9ae559d0960a38d574695ebc0ea15`
- Formatter: `src/pretty/mod.rs`
  (SHA-256: `3d02810bb9bf62756591a46a1a0aef1729ff8d94443b268a147dcd65a5ca6b2b`)
- Upstream vectors: `tests/d2s_test.rs`
  (SHA-256: `570a6bcfb6fe3a3c3593f6dbf6bd2e6240668141574f8f3d436d6dc595dc41b1`)
- License: Apache-2.0 OR BSL-1.0; Donat selects Apache-2.0.
  `LICENSE-APACHE` SHA-256:
  `62c7a1e35f56406896d7aa7ca52d0cc0d272ac022b5d2796e7d6905db8a3636a`.
- Selected behavior: `Buffer::format_finite` supplies the ECMAScript
  `Number::toString` spelling required by RFC 8785 after Donat independently
  proves that a preserved raw decimal token has the same mathematical value
  as the parsed finite binary64.
- Destination: direct pure-Rust dependency of `donat-connector-catalog`; it
  adds no mandatory dependency, build script, JavaScript, Node, WASM,
  sidecar, or runtime-loaded module. No upstream source is copied.
- Initial RED evidence: `raw_numbers_use_exact_ecmascript_canonicalization`
  rejected the old formatter's `1.0 -> 1` contract and
  `every_finite_rfc_8785_appendix_b_vector_is_exact` independently fixes all
  finite Appendix B bit-pattern/output pairs.

### STRIPE-CHECKOUT-PHASE-1 — behavior-only contract audit

- Upstream: [stripe/openapi](https://github.com/stripe/openapi) @
  `6dfda253ec9229dd4d20e0cac3ec9b1ff31fac69`
- Source: `openapi/spec3.json`
  (SHA-256: `e24a26de4188fd64dec4c043d5d3726277fdcb07556a493ea481c305b0a223d8`)
- License: MIT. No OpenAPI schema, generated artifact, fixture, or source text
  is copied into Donat.
- Selected behavior: `POST /v1/checkout/sessions` accepts
  `application/x-www-form-urlencoded`; this Phase-1 module independently
  encodes only `mode`, `success_url`, `cancel_url`, `client_reference_id`, and
  `line_items[*].price`/`line_items[*].quantity`, then extracts the Checkout
  Session's `id`, `url`, `status`, and `expires_at` from a JSON response.
- Destination: independent Rust implementation in
  `crates/server/src/connectors/stripe.rs` and Donat-owned tests in
  `crates/server/tests/connectors_stripe.rs` plus crate-local unit tests.
- Initial RED evidence: the Donat-owned `connectors_stripe` integration target
  failed before the module existed with `no StripeConnector in
  connectors::stripe`. The later crate-local test
  `stripe_checkout_posts_form_and_returns_typed_session` covers the resulting
  form contract.

### STRIPE-MOCK-CHECKOUT-PHASE-1 — behavior-only mock-server audit

- Upstream: [stripe/stripe-mock](https://github.com/stripe/stripe-mock) @
  `3f370d112ba55a8a12c09b162547ba32f26b9693`
- Sources: `server/server.go`
  (SHA-256: `74e227ddf08787f7b070213dbc2e95c5dece69788ba664b0058b71693caa82fc`)
  and `server/server_test.go`
  (SHA-256: `96a68725ac45e277e90f7094fe236689ae078cca5c4dc5948b66c38abeafe154`)
- License: MIT. No Go source, fixture, executable, generated output, or test
  text is copied into Donat.
- Selected behavior: local tests independently verify form content type and a
  stable `Idempotency-Key` request header against a Donat-owned Axum stub; no
  Stripe account or live endpoint is used.
- Destination: independent Rust implementation in
  `crates/server/src/connectors/stripe.rs` and Donat-owned tests in
  `crates/server/tests/connectors_stripe.rs` plus crate-local unit tests.
- Initial RED evidence: the Donat-owned `connectors_stripe` integration target
  failed before the module existed with `no StripeConnector in
  connectors::stripe`. The later crate-local test
  `stripe_checkout_posts_form_and_returns_typed_session` covers the resulting
  form contract.

### WRENAI-CONTEXT-TOOLS — interface reference

- Upstream: [Canner/WrenAI](https://github.com/Canner/WrenAI) @
  `7ec42c34e26ae883d7a8dbed8423a936463b592d`
- Source: `core/wren/src/wren/mcp_server.py:342-469`
  (`_register_knowledge_tools`: `get_instructions` 343-351, `recall_queries`
  353-368, `get_context` 370-413, `describe_schema` 415-428,
  `list_stored_queries` 430-469)
  (SHA-256: `dd2d1cff010cd8c479f5625f036c14e8da9d2ce683c461d7a88d4843dba82aea`)
- License: Apache-2.0.
- Selected behavior: the names of the five engine-owned context tools, their
  parameter names and defaults (`limit` 3 for `recall_queries`, 5 for
  `get_context`), the keys of their results and the titles in their
  annotations follow this file, so that an agent or a skill written against
  the upstream's MCP server finds the same tools here. The tool descriptions
  are Donat's own sentences. What each returns is Donat's: rules and examples
  scoped to the caller's role, an example whose payload is a published tool
  call rather than SQL, and a schema text over the role's published surface.
  Not taken: `used_legacy` in the `get_instructions` result, the `note` of the
  full-text fallback, and every other tool that file registers.
- Destination: `crates/server/src/mcp/context/tools.rs` (`tool_defs`, `call`),
  published by the `context:` section of `mcp.yaml`. **Landed.** The one
  function body of this file that is translated, and its workflow prose, have
  their own record: PORT-2026-009.
- First Donat test: donat-conformance
  `mcp_context::context_tools_are_listed_before_the_published_ones_for_an_admitted_role`,
  which failed listing only the three published tools, and the fixture
  `fixtures/mcp/context/tools_list_with_context.yaml`.

### WRENAI-METRICS-SQL — behavior-only

- Upstream: [Canner/WrenAI](https://github.com/Canner/WrenAI) @
  `7ec42c34e26ae883d7a8dbed8423a936463b592d`
- Source: `core/wren-core/core/src/mdl/cube.rs:410-506` (`build_sql`) and
  `520-639` (`filter_to_sql`, `scalar_filter_value`, `quote_value`,
  `quote_string`, `format_number`, `raw_string_value`)
  (SHA-256: `9109fc28d996c630abbb1866f34e940a9e8be64a0f4d469cec5b679ec377fae8`)
- License: Apache-2.0.
- Selected behavior: the contract of the statement a metric request becomes —
  the select order (time dimensions, then dimensions, then measures); a time
  dimension's output name `<name>__<grain>`; grouping by every output that is
  not a measure; ordering by the first time dimension when no order is asked
  for, and by output position when one is; a date range that includes its
  start and excludes its end; limit and offset. From the filter rendering: the
  twelve operators and what each compares.
- Not taken: the source. Upstream writes the base name unquoted and
  interpolates every declared expression and every request value into the
  statement as text. No upstream source is copied; the SQL is planned through
  donat's IR (`RootField::Metric`, `MetricQuery`) and rendered by
  `crates/sqlgen` with its identifier and literal helpers.
- Deliberate differences: ties are broken by the remaining grouped outputs,
  ascending, and null ordering is written out (D5); the row cap plus one, the
  trimming and `truncated` are computed inside the statement; filter and range
  values are typed against the dimension (D4); `LIKE` wildcards in `contains`
  and `starts_with` are escaped (D3); `contains` and `starts_with` are refused
  on a column that is not text (D4); a `timestamptz` time dimension declares
  its zone and buckets are wall-clock (D9); a ratio casts to `numeric` and
  divides by `NULLIF(…, 0)` (D10). The one message taken from the filter
  rendering, `'<op>' filter requires a value`, is recorded under
  PORT-2026-014.
- Destination: `crates/ir/src/lib.rs` (`MetricQuery` and its types),
  `crates/sqlgen/src/lib.rs` (`Ctx::metric_expr`), `crates/schema/src/metrics.rs`
  (`plan_metric`).
- First Donat test: donat-sqlgen `metric_order_ties_and_probe`
  (`crates/sqlgen/tests/metric.rs`), which failed to compile before
  `RootField::Metric` existed (120 errors, every one a missing metric type).
  Green on 2026-11-29: `cargo test -p donat-sqlgen --test metric` — `test
  result: ok. 25 passed; 0 failed`. Twelve of them pin the statement as insta
  snapshots, each read before it was accepted; seven run statements against
  Postgres under a session zone that is neither of the zones a query declares
  and compare what comes back.

### WRENAI-STORE-QUERY — interface reference

- Upstream: [Canner/WrenAI](https://github.com/Canner/WrenAI) @
  `7ec42c34e26ae883d7a8dbed8423a936463b592d`
- Source: `core/wren/src/wren/mcp_server.py:496-527` (`_register_write_tools`,
  `store_query`), `:26-33` (`ServeContext.allow_write`), `:666-678`
  (`build_server`; the tool is registered only with writing enabled, at
  673-674), `:616-656` (`_workflow_text`; its last step, 650-654, exists only
  then)
  (SHA-256: `dd2d1cff010cd8c479f5625f036c14e8da9d2ce683c461d7a88d4843dba82aea`)
- License: Apache-2.0.
- Selected behavior: the tool name `store_query`, the argument names
  `nl_query` and `tags` (one string, split on commas, each part trimmed and
  the empty ones dropped, as line 513 does), the result key `path`, the title
  `Store Query`, and that the tool exists only where writing is enabled. The
  description is Donat's, following the when-to-store guidance of
  PORT-2026-013.
- Not taken: `sql_query` (Donat stores a published tool and its arguments,
  as `tool` and `arguments`); `datasource` (a published tool already names its
  source); writing a file into the project; the best-effort second write into
  an index. The gate is per role (`context.store_query.permissions`), where
  upstream's is one flag for the process. The annotations state all four
  hints, where upstream sets only `readOnlyHint: false` and leaves the
  protocol's defaults for the rest. The workflow step is carried by the tool's
  description and not by `initialize`, which Donat answers before it knows the
  caller. Added after the independent review of 2026-11-29: only a published
  tool that reads can be stored — a table tool's `query` operation or a saved
  query that is a query — where upstream stores whatever query it is handed;
  a tool that writes is refused as an unpublished one is.
- Destination: `crates/server/src/mcp/context/memory.rs` (`store_query_def`,
  `split_tags`, `call`), published by `context.store_query` in `mcp.yaml`.
  **Landed**; this record preceded the code, as the admission rule requires.
- First Donat test: fixture
  `fixtures/mcp/stored_queries/tools_list_store_query_user.yaml`, run by
  donat-conformance `mcp_stored_queries::mcp_stored_queries_tool`, and
  `mcp_stored_queries::store_query_is_listed_after_the_read_tools_for_a_role_that_may_store`.
  Both failed in the red run recorded under PORT-2026-010: the role was
  listed the five read tools and its three business tools, and no
  `store_query`.

### WRENAI-STORE-SOURCE — behavior-only

- Upstream: [Canner/WrenAI](https://github.com/Canner/WrenAI) @
  `7ec42c34e26ae883d7a8dbed8423a936463b592d`
- Source: `core/wren/src/wren/memory/store.py:46-59` (`_tag_source`), `:62-64`
  (`_has_tag`)
  (SHA-256: `e918732d1a90232966c8b895102ad29fbe29a18e23108dd2e40d854806742647`);
  `core/wren/src/wren/memory/cli.py:973-981` (`_parse_source`)
  (SHA-256: `dc25b516369b3fbd486d306067109cda7da41c8a8e63ea6be2fbe30d2a1798f5`)
- License: Apache-2.0.
- Selected behavior: a pair written through the store tool carries no source
  of its own, and that is kept apart from the display default `user`, so a
  filter by source never sweeps up rows it should not. Donat expresses it as a
  typed origin instead of a tag token: a stored pair is served with the
  reserved source `agent`, and a knowledge file that claims `agent` is refused
  at load.
- No upstream source is copied.
- First Donat test: donat-metadata
  `knowledge::tests::agent_source_is_reserved_in_an_example`; donat-conformance
  `mcp_stored_queries::validate_refuses_an_example_claiming_the_agent_source`.

No source-level port is made by the records of this section; the translations
are under "Source-level ports" below, and `THIRD_PARTY_NOTICES.md` carries
their notice.

## Source-level ports

Each record below is a translation of named upstream functions into Donat's
Rust, admitted under the rule at the top of this file. `WRENAI-CONTEXT` in
"Active references" is the reference they share. PORT-2026-001 … 004 were each
written before their code, as the admission rule requires. PORT-2026-005 … 009
were listed here as planned — source, hash and destination — before any of
their code existed, and their full records were written in the same change as
the code, which is as early as their adaptations could be stated.
PORT-2026-010 … 013 — the stored queries of
[[api-surfaces/decisions/016-a-stored-query-belongs-to-the-person-who-stored-it-and-is-proven-again-on-every-read]]
— were written here, each with its source, hash, destination and red test,
before any of their code; a record whose code has not landed says **planned**.
Every record names the test that failed first. Line ranges are against the commit named and
were re-read at the source when the record was written; every file hash was
re-taken from that checkout on 2026-11-28. The checkout was read and hashed
only, never executed.

Per the attribution rule in
[[api-surfaces/decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]],
this register, that decision, decisions 016 and 017 beside it and
`THIRD_PARTY_NOTICES.md` are the only places that name the upstream. A Rust file holding translated code carries the single
line `// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.`
and nothing more specific.

### PORT-2026-001 — knowledge front-matter splitting

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren-context-loader/src/project.rs:1379 (fence constant),
  1858 (unclosed-fence message), 1869-1930 (`front_matter`, `leading_block`,
  `split_lines`)
  (SHA-256: 317f13b82ff3b98d88e4a06fc7c3a47c9b300e652263e0197abb58ae37314607)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/metadata/src/knowledge.rs (`split_front_matter`,
  `split_lines`)
- Adaptation: `leading_block` and `front_matter` become one
  `split_front_matter`; `split_lines` keeps its shape. Changed: a text that
  does not open with a fence is an error, where upstream answers "no front
  matter"; the text after the closing fence is returned as the body, joined
  with `\n` and trimmed, where upstream returns only the block; the file line
  the block starts on is returned too, so that a YAML error is reported
  against the file's own line numbers; the set of line endings is narrowed to
  `\n`, `\r\n`, `\r`, U+2028 and U+2029 — U+000B, U+000C, U+001C–U+001E and
  U+0085, which upstream also treats as line ends, stay inside their line here
  and are refused as control characters; the unclosed-fence message is
  reworded. Not ported: `parse_front_matter_yaml` (1860-1867) — merge keys are
  not applied, and the block is deserialized into a typed struct that refuses
  unknown keys, `<<` among them.
- Red test: donat-metadata `knowledge::tests::unclosed_front_matter_is_an_error`
- Green evidence: `cargo test -p donat-metadata --lib knowledge::` on 2026-11-28
  — `test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 49 filtered
  out`, among them
  `unclosed_front_matter_is_an_error`,
  `front_matter_skips_bom_and_leading_blank_lines`,
  `indented_fence_does_not_close_front_matter` and
  `cr_only_and_paragraph_separator_line_endings_split`. Red before the
  implementation: the same command against functions that accepted everything
  failed 16 of these 17.
- Reviewer: pending — the independent review of the whole feature range
  (CLAUDE.md, "Quality Review at Feature Completion")

### PORT-2026-002 — knowledge id rule

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren-context-loader/src/project.rs:1932-1942
  (`is_declared_default_id`)
  (SHA-256: 317f13b82ff3b98d88e4a06fc7c3a47c9b300e652263e0197abb58ae37314607)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/metadata/src/knowledge.rs (`is_knowledge_id`)
- Adaptation: the predicate is translated unchanged and renamed. It is applied
  to the stem of a file name, where upstream applies it to an id declared
  inside a file.
- Red test: donat-metadata `knowledge::tests::file_name_must_be_a_slug`
- Green evidence: the run recorded under PORT-2026-001;
  `file_name_must_be_a_slug` failed before the implementation and passes.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-003 — example loader

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/markdown.py:44-93 (`parse_query_markdown`,
  `load_query_pairs`)
  (SHA-256: d11221419a23b3ea4ce2503064aafd7ccc6fad386d29ae36d2275fe680e87154)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/metadata/src/knowledge.rs (`load_knowledge`,
  `parse_example`)
- Adaptation: structure only — the files of one directory read in sorted
  order, each a front-matter mapping and a kept body. Changed: a malformed
  file is a load error naming the file, where upstream returns an empty
  mapping (61) and skips the file (84-85); the payload is `tool` and
  `arguments` (a JSON object), not `sql`; `nl` is `question`; `roles` is added
  and required; there is no `datasource`; `source` has no default, where
  upstream defaults it to `user`; unknown keys are refused; the front matter
  is split by PORT-2026-001's function rather than by this file's own line
  scan; items are ordered by id; every field has a byte ceiling. Rule files
  go through the same loader: upstream reads rules as unstructured text, so
  the rule format is Donat's own.
- Red test: donat-metadata
  `knowledge::tests::unknown_front_matter_key_names_the_file`
- Green evidence: the run recorded under PORT-2026-001;
  `unknown_front_matter_key_names_the_file` and
  `rules_and_examples_load_in_file_name_order` failed before the
  implementation and pass. `cargo test -p donat-metadata` as a whole:
  66 unit and 191 integration tests passed, none failed.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-004 — served form of the rules

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/context_adapter.py:1357-1360 (`rules_document`)
  (SHA-256: 37178cb267f1b3664426527e395eb416011b429a5818abd432c54b17b0f64c0f).
  Read as the behaviour the tool serves, not translated:
  core/wren/src/wren/context.py:872-889 (`load_rules`)
  (SHA-256: ebf1c4cf31ab442450c80fa150fc5275fdf2ff303624e4cdb50ac27caa5690d6).
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/mod.rs (`render_instructions`)
- Adaptation: one expression — each rule under a `## <path>` heading, rules
  joined by one blank line. Changed: the heading is `## rules/<stem>.md`, the
  file's place under `knowledge/`, where upstream prints the path it stored;
  the rule's `description` line stands between the heading and the body,
  where upstream has only the file's content; no newline is appended to the
  joined text; the rules are the ones in the caller's role view, in id order,
  where upstream serves every rule to its one reader; a role whose text is
  over 262,144 bytes stops the deployment, where upstream has no bound. Not
  taken from `load_rules`: the legacy `instructions.md` and the `used_legacy`
  flag.
- Red test: donat-conformance
  `mcp_context::validate_refuses_rules_that_exceed_what_get_instructions_returns`
  — it computes the byte count from the served form and failed with "the
  deployment unexpectedly validated" against an engine without it.
- Green evidence: `cargo test -p donat-server --lib mcp::context` on
  2026-11-28 — `test result: ok. 22 passed; 0 failed; 0 ignored; 0 measured;
  512 filtered out`, among them
  `instructions_render_each_rule_under_its_file_name` and
  `instructions_at_the_ceiling_are_served_and_one_byte_more_is_refused`; and
  `cargo test -p donat-conformance --test it mcp_context::` — `test result:
  ok. 12 passed; 0 failed`.
- Reviewer: pending — as PORT-2026-001

### How PORT-2026-005 … 009 were seen to fail

The five records below landed together, on 2026-11-28, behind one conformance
module. It was red twice, and each record names the run it failed in.

- **Run A — no context tool exists.** `cargo test -p donat-conformance --test
  it mcp_context:: -- --test-threads=4` against the engine as the previous
  slice left it: `test result: FAILED. 13 passed; 6 failed`. The six were
  every test that calls a tool or reads `initialize`; each failed on its first
  step, with `unknown tool` or with `instructions` missing from the
  `initialize` result. `mcp_context_tools` runs its fixtures in order and stops
  at the first that differs, which was `initialize_instructions.yaml`.
- **Run B — the first three tools served, the two searches not.** The same
  command with `get_instructions`, `list_stored_queries`, `describe_schema`,
  `tools/list` and `initialize` implemented and `recall_queries` and
  `get_context` still answering `unknown tool`: `test result: FAILED. 15
  passed; 4 failed`. `mcp_context_tools` passed its first eleven fixtures and
  stopped at `recall_queries_user.yaml`;
  `get_context_searches_a_large_schema` got past `describe_schema` and failed
  at `get_context`. This run was made after the fact, by switching the two
  tools off in a finished implementation, to record the state a
  tool-by-tool order would have passed through.

The unit tests of `crates/server/src/mcp/context` were written beside the code
they test, not before it, and are green evidence only.

### PORT-2026-005 — lexical search over worked examples

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/index_backend.py:26-30 (`_TOKEN_RE`,
  `_tokens`), 91-107 (`GrepIndex.search`)
  (SHA-256: 90f05ccb7641bdd6d295de0ad453d7c12f7fd7c955dd26ab7eb34dd2c398f59f)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/search.rs (`tokens`,
  `Question::new`, `Question::score`, `rank`, `Document::of`,
  `Document::of_example`); the `recall_queries` arm of `answer` in
  `crates/server/src/mcp/context/tools.rs` runs them
- Adaptation: the rule is translated unchanged — lower-case, every run of
  `[a-z0-9]`, runs of two characters or more, as a set; one point per shared
  word; five more when the whole trimmed, lower-cased question is inside the
  example's lower-cased question; zero scores dropped; a stable sort by score
  descending, then question; cut to the limit. No normalization, folding or
  stemming is added. Changed: the payload whose words count beside the
  question's is the tool call — the tool's name, a space, and the compact JSON
  of `arguments` — where upstream uses the SQL text; the corpus is the
  examples in the caller's role view, where upstream reads every file for its
  one reader; the `datasource` filter (98-99) is not ported, there being no
  such field; the one function is split into a scorer and a ranker so that
  PORT-2026-008's schema search runs the same code over other texts; and what
  a question is matched against — the word set and the lower-cased phrase of
  each example and of each schema item — is a `Document` built once when the
  engine compiles its state, where upstream tokenises every file on every
  search. The scores and the order are the same. The row a match is returned
  as is PORT-2026-009.
- Extended on 2026-11-29 (decision 016, the read side of PORT-2026-010): the
  corpus `recall_queries` ranks is the examples in the caller's role view
  **and** the caller's own stored pairs, read by one statement for that call
  and proven again for the reader (`memory::stored_pairs`). Both are scored by
  the same `Document` (`Document::of_call`, which `of_example` now delegates
  to), so the rule above is unchanged. Added, with no counterpart upstream:
  the order of equal scores is hand-written before stored, then question, then
  path; and every match carries `source`. Destination of the merge:
  `recall_result` in `crates/server/src/mcp/context/tools.rs`. Red test:
  donat-conformance `mcp_stored_queries::mcp_stored_queries_recall_and_list`
  at the fixture `fixtures/mcp/stored_queries/recall_queries_merges_stored.yaml`
  (run against the engine before the change: the matches had no `source` and
  none was a stored pair), and `mcp_context::mcp_context_tools` at
  `fixtures/mcp/context/recall_queries_user.yaml` once it expected `source`.
- Red test: donat-conformance `mcp_context::mcp_context_tools`, at the fixture
  `fixtures/mcp/context/recall_queries_user.yaml` (run B: the expected two
  matches against `unknown tool`).
- Green evidence: `cargo test -p donat-server --lib mcp::context::search` on
  2026-11-28 — `test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured;
  568 filtered out`, among them `ascii_tokens_match_the_reference_rule`,
  `score_counts_shared_tokens`, `whole_question_substring_adds_five`,
  `ties_break_by_question`, `zero_score_is_dropped` and
  `search_is_deterministic_across_runs`; and
  `cargo test -p donat-conformance --test it mcp_context:: -- --test-threads=4` — `test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 343 filtered out`,
  with the fixtures `recall_queries_user.yaml`,
  `recall_queries_substring_bonus.yaml` and `recall_queries_viewer_empty.yaml`.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-006 — schema text

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/schema_indexer.py:94-124
  (`describe_schema`), 127-152 (`_describe_model`), 155-196
  (`_describe_column`), 216-227 (`_describe_relationship`), 611-624
  (`_prop_description`, `_prop_value`: an empty description is an absent one)
  (SHA-256: d2bc99e486bcd89e02a582f0944240ec821a3a22860c2e5fcd3c7ea1d08f4f01)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/schema_text.rs
  (`describe_schema`, `describe_model`, `describe_column`,
  `describe_relationship`). What the text is rendered from — `build`, the
  `Schema` of one role's view — is Donat's own, as is
  `crates/server/src/mcp/context/reach.rs`.
- Adaptation: the line shapes are translated unchanged: `### Model: <name>`
  with ` — <description>`, `  Primary key: …`, `  Columns:`, a column line of
  `    - <name> (<type>)` then ` — <description>`, ` [relationship: <name>]`,
  ` NOT NULL`, ` PRIMARY KEY` in upstream's order, `### Relationship: <name>`,
  `  <from> → <to> (<join type>)`, `  Condition: …` only when there is one, a
  blank line after each block, the lines joined by a newline, and `?` for an
  unknown type. Changed: the input is the caller's published view, built per
  role at boot, where upstream renders its one manifest; a model is a tracked
  table under the name an agent sees, in name order; a type is the database's
  own name for it (`int4`), and `object` or `array` for a relationship field;
  a primary key is one or more columns joined by `, `, printed — and its
  columns marked — only when the role sees all of them; a relationship is
  named `<model>_<field>`, has the join type `many_to_one` (object) or
  `one_to_many` (array), and its condition is built from the column pairs the
  metadata or the catalog gives and printed only when the role sees every
  column of it; ` [write only]` is added for a column the role may write and
  not read; a column is printed under its GraphQL field name where the table
  renames it; a relationship is printed only when the role may select both of
  its tables, and its condition only when the role reads — not merely writes
  — every column of it; and every name and type, like every description, is
  folded to one line of visible text before it is printed (`name`,
  `one_line`), where upstream prints its manifest's strings as they are. Not
  ported, there being no counterpart: the catalog/schema line
  (102-106), the layer tag (131-133), the data scope (142-144), the
  calculated, derived-from, accepted-values and test annotations of a column
  (164-167, 173-181, 188-194), views and cubes (116-122, 230-306), and the
  type checks of `_as_list`, `_iter_section` and `_relationship_models`
  (26-57, 73-91, 199-213), which guard a hand-written manifest.
- Red test: donat-conformance
  `mcp_context::get_context_searches_a_large_schema`, whose first call is
  `describe_schema` (run A: `unknown tool`). The fixture
  `fixtures/mcp/context/describe_schema_user.yaml` was written before the code
  and was not reached in run A, which stopped one fixture earlier.
- Green evidence: `cargo test -p donat-server --lib mcp::context` on
  2026-11-28 — `test result: ok. 63 passed; 0 failed; 0 ignored; 0 measured;
  512 filtered out`, among them the insta snapshots `schema_text_user` and
  `schema_text_viewer` (both read before they were accepted),
  `relationship_to_invisible_table_is_omitted`,
  `primary_key_line_needs_every_key_column_visible` and
  `a_join_is_told_only_when_the_role_sees_both_of_its_columns`; and the
  conformance run recorded under PORT-2026-005, with the fixtures
  `describe_schema_user.yaml`, `describe_schema_viewer.yaml` and
  `describe_schema_hides_unpublished_table.yaml`.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-007 — schema search items

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/schema_indexer.py:309-331
  (`extract_schema_items`, the model, column and relationship loops), 366-401
  (`_model_record`, the twenty-column cap at 373), 404-448 (`_column_record`),
  451-474 (`_relationship_record`), 647-653 (`_column_constraints`)
  (SHA-256: d2bc99e486bcd89e02a582f0944240ec821a3a22860c2e5fcd3c7ea1d08f4f01)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/schema_text.rs (`schema_items`,
  `model_record`, `column_record`, `relationship_record`,
  `column_constraints`, `SchemaItem`; `index` pairs each item with the
  `Document` it is searched by, once per role)
- Adaptation: the sentence templates and the record fields `text`,
  `item_type`, `model_name`, `item_name`, `data_type`, `expression`,
  `is_calculated` are translated unchanged, the cap of twenty columns in a
  model's sentence included. Changed: the records are of the caller's view;
  `mdl_hash` and `indexed_at` are not produced, there being no index to
  invalidate; a field upstream leaves null is an empty string; a
  relationship's ` Condition: ….` sentence is left out when the role may not
  see the join, where upstream prints it empty; `is_calculated` is always
  false. Not ported: the layer, data-scope, calculated, derived-from,
  accepted-values and test parts of the sentences, and the view and cube
  records (333-358, 477-608).
- Red test: donat-conformance
  `mcp_context::get_context_searches_a_large_schema` (run B: `get_context`
  answered `unknown tool` where search results were expected).
- Green evidence: `cargo test -p donat-server --lib mcp::context::schema_text`
  on 2026-11-28 — `test result: ok. 11 passed; 0 failed; 0 ignored; 0
  measured; 564 filtered out`, among them
  `schema_items_are_one_sentence_per_model_column_and_relationship` and
  `schema_items_cap_columns_at_twenty`; and the conformance run recorded under
  PORT-2026-005, in which `get_context_searches_a_large_schema` reads the
  sentences of a forty-table deployment.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-008 — whole schema text or search

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/schema_indexer.py:60-70
  (`SCHEMA_DESCRIBE_THRESHOLD` and its rationale)
  (SHA-256: d2bc99e486bcd89e02a582f0944240ec821a3a22860c2e5fcd3c7ea1d08f4f01);
  core/wren/src/wren/memory/store.py:313-344 (`get_context`). Read as the
  behaviour the search branch has, not translated: store.py:346-377
  (`_search_schema` — the `item_type` and `model_name` equality filters, then
  the limit)
  (SHA-256: e918732d1a90232966c8b895102ad29fbe29a18e23108dd2e40d854806742647)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/schema_text.rs
  (`SCHEMA_DESCRIBE_THRESHOLD`, `served_whole`, `get_context`,
  `search_schema`)
- Adaptation: the switch is translated unchanged — the whole text, with
  `strategy: full`, when it is at most 30,000 characters, counted as
  characters; otherwise `strategy: search` — and so is the fact that the
  filters are ignored while the whole text is served. Changed, and the one
  deliberate difference in ranking: upstream searches an embedding index, and
  Donat has no embedding model, so the items of PORT-2026-007 are ranked by
  PORT-2026-005's lexical score over each item's `text`, with the
  whole-question bonus applied to that text, items scoring nothing dropped,
  and equal scores ordered by item type, then model, then item name. The
  text and the items are those of the caller's role, so a `model_name`
  outside its view matches nothing. Whether the text is served whole is
  decided once per role when the engine compiles its state (`served_whole`),
  not counted again on each call. The `threshold` parameter and the manifest
  hash (336, 342) are not ported.
- Red test: donat-conformance
  `mcp_context::get_context_searches_a_large_schema` (run B, as
  PORT-2026-007). The fixture `fixtures/mcp/context/get_context_full.yaml` was
  written before the code and was not reached in either run.
- Green evidence: the unit run recorded under PORT-2026-007, among them
  `full_strategy_at_exactly_30000_characters`, `search_strategy_at_30001` and
  `schema_search_filters_before_it_ranks_and_breaks_ties_by_kind_model_and_name`;
  and the conformance run recorded under PORT-2026-005, with the fixture
  `get_context_full.yaml` and `get_context_searches_a_large_schema`, which
  sees `strategy: search` for the role that reaches forty tables and
  `strategy: full` for the role that reaches one.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-009 — worked-example rows, their listing, and the workflow text

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/index_backend.py:33-45 (`_pair_to_result`)
  (SHA-256: 90f05ccb7641bdd6d295de0ad453d7c12f7fd7c955dd26ab7eb34dd2c398f59f);
  core/wren/src/wren/mcp_server.py:451-469 (the branch of
  `list_stored_queries` that reads the files), 616-656 (`_workflow_text`,
  prose re-expressed)
  (SHA-256: dd2d1cff010cd8c479f5625f036c14e8da9d2ce683c461d7a88d4843dba82aea)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/tools.rs (`StoredExample::new`,
  `StoredExample::recalled`, `StoredExample::listed`,
  `stored_queries_result`, the `recall_queries` and `list_stored_queries` arms
  of `answer`, `WORKFLOW`, `initialize_instructions`)
- Adaptation: a match is `nl_query`, the payload, `tags`, `path` and `score`,
  and a listed example the same without `score` and with `source`; a source
  the file does not name is `user`; a `source` argument keeps the examples
  whose source equals it and an empty one filters nothing; the list is cut to
  `limit`. Changed: the payload is `tool` and `arguments`, where upstream has
  `sql_query` and `datasource`; `tags` is the comma-joined string in both
  tools, where upstream's file-reading branch returns the front-matter list
  as it found it; `path` is the file's place under the metadata directory
  (`knowledge/examples/<stem>.md`), never the path it was read from; the
  examples are the ones in the caller's role view, in id order; a row also
  carries `notes`, the body of the example's file, when the file has one —
  upstream has no such field; `limit` is
  bounded (1–1000, and 1–20 for recall) and refused outside its range, where
  upstream caps the list at 10,000. The branch that reads an index (442-450)
  is not ported. The workflow text keeps upstream's opening sentence shape
  and its order — schema, then rules, then examples, then the call — and is
  rewritten for these five tools and a published tool call; the steps about
  resources, SQL, dry runs, cubes and storing a query are not taken. It is
  served as `initialize.instructions`, where upstream serves a prompt.
- Red test: donat-conformance `mcp_context::mcp_context_tools`, at the fixture
  `fixtures/mcp/context/initialize_instructions.yaml` (run A: the result had
  no `instructions`). The fixture `list_stored_queries_user.yaml` was written
  before the code and was not reached in run A.
- Green evidence: the unit run recorded under PORT-2026-006, among them
  `list_stored_queries_lists_the_callers_examples_in_id_order`,
  `recall_queries_ranks_the_callers_examples` and
  `initialize_instructions_fit_in_2000_bytes`; the conformance run recorded
  under PORT-2026-005, with the fixtures `initialize_instructions.yaml`,
  `list_stored_queries_user.yaml` and `list_stored_queries_by_source.yaml`;
  and the whole contract binary, `cargo test -p donat-conformance --test it -- --test-threads=8` — `test result: ok. 362 passed; 0 failed`.
- Reviewer: pending — as PORT-2026-001

### PORT-2026-010 — stored query dedupe

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/store.py:381-412 (`store_query`), 538-558
  (`_existing_pairs_index`), 615-684 (`load_queries`: overwrite 634-640,
  upsert 644-665, skip 667-684)
  (SHA-256: e918732d1a90232966c8b895102ad29fbe29a18e23108dd2e40d854806742647)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/memory.rs (the store statement)
- Adaptation: the three modes of `load_queries` are re-expressed as one SQL
  statement over one caller's rows. *Upsert by question* is the only way a
  pair is written: the same trimmed question, compared exactly, within one
  `(role, subject, tenant)`, updates the live pair in place. *Skip an exact
  pair* becomes "an identical call keeps no copy and only renews
  `stored_at` and `expires_at`". *Overwrite by source* is not ported: there is
  no bulk load. Added, with no counterpart upstream: the replaced call is kept
  as one superseded row, and an earlier superseded row of the question is
  removed; a ceiling per caller, at which the least recently stored pair is
  evicted; an expiry; the registry's serving gate in a tenanted deployment.
  The embedding (390-392) is not ported. One thing the SQL form needed that
  the source does not: the parts of a statement with several writes run in no
  promised order, and a row one part has changed is skipped by a later part
  that tries to lock it — so the upsert is made to read the part that copies
  the old call, which reads the part that locks it. Without that the copy was
  never kept (measured against Postgres 16 before the statement was written
  this way).
  Changed after the independent review of 2026-11-29, each with no
  counterpart upstream: a store evicts every live pair of the caller beyond
  the ceiling, not one, so that stores at the same moment cannot leave an
  overage that never recovers; the pairs to evict are locked first, and one
  that another statement holds, or that was stored again since the statement
  began, is passed over; an evicted pair's superseded copy goes in the same
  statement; the tenant kept is the registry's own text for the claimed key;
  and the pair's id — the same derivation, pinned to the same values — is
  computed inside the statement from that text, where it was computed in Rust
  from the claim.
- Red test: donat-conformance
  `mcp_stored_queries::the_same_question_updates_in_place_and_keeps_one_previous_call`.
  Red run, on 2026-11-29, against the engine as the previous slice left it —
  the declaration loaded and checked, no tool: `cargo test -p
  donat-conformance --test it mcp_stored_queries:: -- --test-threads=4` —
  `test result: FAILED. 9 passed; 13 failed`. The nine were the deploy-time
  cases and `store_query_is_absent_without_the_block`; every test that calls
  the tool failed on its first call with `unknown tool`, and the listing test
  on a list without `store_query`.
- Green evidence: the same command on 2026-11-29 — `test result: ok. 22
  passed; 0 failed; 0 ignored; 0 measured; 368 filtered out`, among them
  `the_same_question_updates_in_place_and_keeps_one_previous_call`,
  `an_identical_store_keeps_no_copy`,
  `two_concurrent_first_stores_make_one_pair`,
  `the_two_hundred_and_first_question_evicts_the_oldest` and
  `a_suspended_tenant_stores_nothing`; and `cargo test -p donat-server --lib
  mcp::context` — `test result: ok. 98 passed; 0 failed; 0 ignored; 0
  measured; 513 filtered out`, among them the reviewed snapshots
  `the_store_statement_untenanted` and `the_store_statement_tenanted`; and
  the whole contract binary, which a new engine migration touches, `cargo
  test -p donat-conformance --test it -- --test-threads=8` — `test result:
  ok. 390 passed; 0 failed`. The unit tests of the statement were written
  before it and first run after it; they are green evidence only.
  For the changes after the review: red, on 2026-11-29, against the engine as
  it was reviewed, `cargo test -p donat-conformance --test it --
  --test-threads=8 mcp_stored_queries::` — `test result: FAILED. 42 passed;
  15 failed`, among them
  `a_burst_of_new_questions_at_the_ceiling_is_undone_by_the_next_store` ("the
  caller held 210; one store later it must be back at the ceiling"),
  `a_pair_being_renewed_is_not_evicted_by_a_new_question`,
  `an_evicted_pair_takes_the_call_it_replaced_with_it` and
  `a_tenant_claim_spelled_another_way_is_the_same_tenant`; green, the same
  command after the change — `test result: ok. 58 passed; 0 failed`. The ids
  the statement derives are pinned by
  `the_id_of_a_pair_frames_what_it_is_derived_from`, which replaces the unit
  tests of the Rust derivation.
- Reviewer: one independent review of the whole feature range, run on
  2026-11-29 (CLAUDE.md, "Quality Review at Feature Completion"); its
  findings and where each landed are in decision 016, "After the independent
  review"

### PORT-2026-011 — knowledge file writer for dumped pairs

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/markdown.py:29 (`_MAX_SLUG_LEN`), 32-37
  (`slugify`), 96-109 (`_resolve_slug`), 112-139 (`render_query_markdown`),
  142-176 (`write_query_markdown`)
  (SHA-256: d11221419a23b3ea4ce2503064aafd7ccc6fad386d29ae36d2275fe680e87154)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/memory_cli.rs (`slugify`, `place` — first
  landed as `resolve_slug` — `render_example_file`, `write_example_file`)
- Adaptation: used by `donat memory dump` at deploy time and never by a
  request; the front matter is a knowledge example's (`question`, `tool`,
  `arguments`, `roles`, `tags`, `source: stored query`); no `created_at`, no
  `datasource`. The slug rule is translated unchanged: lower-cased, every run
  outside `[a-z0-9]` one `-`, trimmed, cut to 60 and trimmed on the right
  again, `query` when empty. The resolve rule is translated unchanged — a file
  asking the same question is rewritten in place and keeps its body, another
  question takes `-2`, `-3`, … — with two differences: "the same question" is
  read by the knowledge loader's own front-matter split
  (`knowledge::example_on_disk`, first landed as
  `example_question_and_notes`), and the suffix stops at `-999` with an error,
  so that every name stays a knowledge id. A file of the name that is no
  example at all is left alone, as upstream's is.
  A third difference, made after the independent review of 2026-11-29 and
  deliberate: upstream rewrites any file that asks the same question, because
  every such file there was written by the tool. Here an analyst writes
  examples by hand in the same directory, so only a file that still carries
  the dump's marker (`source: stored query`) is rewritten in place; a file a
  person wrote or reviewed that asks the question is left byte for byte, the
  stored call is written beside it under the next free name and the command
  says so, and a pair that repeats such a file's call exactly is not written.
  The marker is also refused by the knowledge loader, so that a dumped file
  cannot load before a person has replaced it.
- Red test: donat-server `memory_cli::tests::slug_matches_the_reference_rule`.
  The writer and its unit tests were written together, so the red run is a
  mutation: with the trim after the cut removed and a file asking another
  question taken over, `cargo test -p donat-server --lib memory_cli::` on
  2026-11-29 gave `test result: FAILED. 4 passed; 2 failed` —
  `slug_matches_the_reference_rule` and `colliding_slug_takes_a_numeric_suffix`.
- Green evidence: the same command on 2026-11-29 — `test result: ok. 6 passed;
  0 failed; 0 ignored; 0 measured; 617 filtered out`: the two above,
  `same_question_rewrites_the_file_and_keeps_its_body`,
  `an_example_file_is_what_an_analyst_would_have_written`,
  `one_question_is_one_example_naming_every_role_that_stored_the_call` and
  `a_control_character_is_printed_as_its_escape`. End to end:
  donat-conformance `mcp_stored_queries::memory_dump_writes_loadable_example_files`,
  in which the dumped directory passes `donat validate`.
  For the change after the review: that test became
  `memory_dump_writes_example_files_that_load_once_reviewed`, red against the
  engine as it was reviewed (the analyst's `which-pets-can-i-buy.md` was
  taken over: no `which-pets-can-i-buy-2.md` in the directory), green after;
  and donat-server `memory_cli::tests::a_file_a_person_wrote_is_never_rewritten`
  and donat-metadata
  `knowledge::tests::a_dumped_example_is_refused_until_a_person_sets_its_source`,
  the latter red before the loader refused the marker.
- Reviewer: as PORT-2026-010

### PORT-2026-012 — list, forget and dump of stored pairs

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/store.py:440-471 (`list_queries`), 481-503
  (`forget_queries_by_ids`), 505-519 (`forget_queries_by_source`), 523-536
  (`dump_queries`)
  (SHA-256: e918732d1a90232966c8b895102ad29fbe29a18e23108dd2e40d854806742647);
  core/wren/src/wren/memory/cli.py:825-844 (`list`), 903-967 (`forget`),
  1018-1056 (`dump`)
  (SHA-256: dc25b516369b3fbd486d306067109cda7da41c8a8e63ea6be2fbe30d2a1798f5)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/memory_cli.rs; crates/server/src/main.rs
  (`MemoryCommand`)
- Adaptation: an id is the row's uuid, where upstream's is a position that
  shifts under concurrent writes; forget by subject, confirmed by repeating
  it; no interactive mode; `--source` is the metadata source, as in every
  other donat command; dump writes knowledge files, not one YAML document;
  `load` is not ported. Kept: the listing is newest first, a page of 20 by
  default, with the footer `Showing {a}-{b} of {n} pairs.` and `No pairs
  found.`; `Forgot {n} pair(s).`; the dump is oldest first, with `Dumped {n}
  pair(s) to {out}` and `No pairs to dump.`; `--id` and the bulk mode exclude
  each other. Changed beyond the above: "newest" and "oldest" are by when a
  pair was last stored, the column an update refreshes, where upstream sorts
  by the one timestamp it has; the listing filters by role, subject and
  tenant, never by a source tag; it prints no arguments unless asked, because
  they may hold a person's data; a superseded call is listed only with
  `--include-superseded`; forgetting a live pair by id also removes the call
  it replaced, and the count is every row removed; and a dump makes one
  example of one question — every role that stored the same call is named in
  it, and where the calls differ the one stored last is written and the dump
  says how many there were. Added after the independent review of 2026-11-29:
  `forget --expired`, which runs the engine's sweep once for a database no
  engine sweeps — no counterpart upstream, which has no expiry — so that
  `--id`, `--subject` and `--expired` exclude one another.
- Red test: donat-conformance
  `mcp_stored_queries::memory_forget_by_subject_requires_confirmation_and_erases_every_role`.
  Red run, on 2026-11-29, against the engine as the previous slice left it:
  `cargo test -p donat-conformance --test it -- --test-threads=8
  mcp_stored_queries::the_sweep mcp_stored_queries::memory_
  mcp_stored_queries::tenancy_` — `test result: FAILED. 0 passed; 6 failed`:
  the three `memory_*` tests on `error: unrecognized subcommand 'memory'`,
  the two tenancy tests on a removal and an export that did not name
  `donat.stored_query`, and the sweep test on a table that still held every
  row after its deadline.
- Green evidence: the same command on 2026-11-29 — `test result: ok. 6 passed;
  0 failed; 0 ignored; 0 measured; 398 filtered out`.
- Reviewer: as PORT-2026-010

### PORT-2026-013 — when an agent stores a pair (prose)

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/skills_content/usage/SKILL.md:162-186
  (SHA-256: 19cd8543d562cbb06a10e0b30fdf71ab5f8a32762badd5ace9500ca097031e1a);
  core/wren/src/wren/skills_content/usage/references/memory.md:72-95
  (SHA-256: 9bb6297d03dc5f4e8b8f40b73482c384a9049d6b4c77c166881f590dbb10b25f)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: the `store_query` description in
  crates/server/src/mcp/context/memory.rs (`store_query_def`) — **landed**;
  plugins/donat/skills/donat-api-surfaces/SKILL.md ("What the agent
  remembers") — **landed**: it says what the block means and what it may not
  become, and leaves when to store to the tool's own description, which the
  agent that has the tool is shown
- Adaptation: prose, re-expressed for a tool call — store by default once a
  call answered a clear question; not when it failed, the answer was wrong,
  the call was exploratory, there was no question, or the user declined; the
  question in the user's own words. No sentence is copied. The automatic
  detection of an exploratory query is not ported: it reads SQL. One sentence
  is Donat's own, added after the independent review of 2026-11-29: only a
  call that reads can be stored.
- Red test: fixture
  `fixtures/mcp/stored_queries/tools_list_store_query_user.yaml`, which pins
  the description word for word (the red run recorded under PORT-2026-010).
- Green evidence: the conformance run recorded under PORT-2026-010, in which
  `mcp_stored_queries_tool` checks that fixture; and donat-server
  `mcp::context::tests::the_write_tool_says_what_it_does`.
- Reviewer: as PORT-2026-010

### The metric ports, PORT-2026-014 … 020

`WRENAI-METRICS` in "Active references" is the reference these seven share,
and `WRENAI-METRICS-SQL` above is what was read for behaviour only. Each record
was written, with its source, hash, destination and red test, before its code.
The deliberate differences they cite by number are these, and
[[api-surfaces/decisions/017-a-metric-is-a-declared-cube-and-query-cube-is-planned-not-written]]
argues each: **D1** not-found lists no cubes and is identical for a forbidden
cube; **D2** measures and dimensions are typed, with no SQL expression; **D3**
`LIKE` wildcards in `contains`/`starts_with` are escaped; **D4** filter and
range values are typed against the dimension, and `contains` is for text only;
**D5** ties are broken by the remaining groups, ascending; **D6** duplicate
list entries are refused and no output is renamed; **D7** no `sql_only`; **D8**
rows are returned in `structuredContent` only; **D9** a time dimension on
`timestamptz` declares its zone and buckets are wall-clock; **D10** a ratio
casts to `numeric` and divides by `NULLIF(…, 0)`. Line ranges are against the
commit named and were re-read at the source on 2026-11-29, when every file hash
was re-taken from that checkout. The checkout was read and hashed only, never
executed.

### PORT-2026-014 — metric request vocabulary and validation

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren-core/core/src/mdl/cube.rs:25-153 (`CubeQuery`,
  `CubeOrderBy`, `SortDirection`, `TimeDimensionFilter`, `Granularity`,
  `CubeFilter`, `FilterOperator`, `FilterValue`, `deserialize_date_range`),
  184-263 (`find_cube`, `validate_query`), 508-518 (`resolve_dim_expr`),
  591-600 (the message of `scalar_filter_value`)
  (SHA-256: 9109fc28d996c630abbb1866f34e940a9e8be64a0f4d469cec5b679ec377fae8)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/schema/src/metrics.rs (`MetricRequest`, `TimeGrain`,
  `FilterOperator`, `SortDirection`, `validate_request`, and the part of
  `plan_metric` that resolves a dimension name)
- Adaptation: D1, D4. The request is built by the MCP argument parser, never
  deserialized from a client, so the serde attributes and
  `deserialize_date_range` become plain types and a pair. `validate_query`
  keeps its order and its messages; its first check, the empty projection, is
  not ported, because a measure is always required here. `find_cube`'s message
  is not ported: an unknown cube and one outside the caller's view get one
  answer that lists nothing. `resolve_dim_expr` — a time-dimension name among
  the dimensions is the raw value — is kept, the raw value being the wall-clock
  value in the declared zone. Filter values are typed against the dimension
  instead of carried as an untagged JSON value.
- Red test: donat-schema `metrics::tests::validate_request_follows_the_reference_order`
- Green evidence: `cargo test -p donat-schema --lib metrics::` on 2026-11-29 —
  `test result: ok. 34 passed; 0 failed; 0 ignored; 0 measured; 35 filtered
  out`, among them `validate_request_follows_the_reference_order`,
  `filter_values_are_typed_by_dimension`, `contains_escapes_like_wildcards`,
  `date_range_is_half_open_on_wall_clock`,
  `default_order_is_first_time_dimension_then_groups`,
  `explicit_order_then_remaining_groups`,
  `a_time_dimension_among_the_dimensions_is_its_raw_wall_clock_value` and
  `an_unknown_and_a_forbidden_cube_are_refused_alike`. Red: the same command
  with `validate_metric_request` accepting every request, the filter typing
  answering one fixed comparison and `plan_metric` returning an empty query
  failed 17 of the 33 tests there were then — every test of the request and of
  the plan. That run was made after the fact, by switching those three off in a
  finished implementation; the sixteen that passed are the catalog checks of
  the slice before and the vocabulary test. End to end, `cargo test -p donat-sqlgen
  --test metric planned` plans requests for a role, renders them and runs
  them against Postgres: `test result: ok. 5 passed`.
- Reviewer: one independent review of the whole feature range was run
  (CLAUDE.md, "Quality Review at Feature Completion"). Its findings changed
  behaviour this record and the six after it describe — measure filters with a
  column comparison are refused, nulls sort last in both directions, the
  `rows` check refuses only what a filter's shape proves, request filters never
  run on a row the predicate hides, an offset is at most the largest `bigint`,
  enum and float values are checked before a statement and a database's value
  refusal is answered in the typed sentence, and a zone is asked of the
  database at boot — each with its regression test; ADR 017 holds the
  decisions

### PORT-2026-015 — cube load checks

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren-core/core/src/mdl/lineage.rs:303-371 (`validate_cubes`,
  `validate_measure_cycles`)
  (SHA-256: d2c12d3e419a17e02e9bada65a80f40b126383b7f1a47c8f9cfc25214d09d008)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/metadata/src/cubes.rs (`validate_cubes`)
- Adaptation: translated for intent, D2. "The base object is a defined model
  or view" becomes "the table is tracked in exactly one Postgres source".
  The measure-dependency graph and its cycle check become two refusals — a
  ratio names two measures of its own cube, and neither is a ratio — after
  which no cycle can be declared, so no graph is built. The hierarchy check is
  not ported: hierarchies are not accepted. Everything else `validate_cubes`
  refuses here — names, ceilings, roles, `rows` — is donat's own.
- Red test: donat-metadata `cubes::tests::ratio_naming_a_ratio_is_refused`
- Green evidence: `cargo test -p donat-metadata --lib cubes::` on 2026-11-29 —
  `test result: ok. 46 passed; 0 failed; 0 ignored; 0 measured; 79 filtered
  out`, among them `ratio_naming_a_ratio_is_refused`,
  `ratio_naming_a_non_measure_is_refused`,
  `the_table_must_be_tracked_in_one_postgres_source` and
  `cubes_without_metrics_are_refused`. Red before the implementation: the same
  command against a `validate_cubes` that accepted everything failed 34 of the
  44 tests there were then, each with `Ok(())` where a refusal was expected;
  the ten that passed assert parsing only. The two tests added since, about a
  role served through grants and a cross-tenant read, were written beside the
  code they test and are green evidence only.
- Reviewer: as PORT-2026-014

### PORT-2026-016 — cube declaration shape

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren-core-base/manifest-macro/src/lib.rs:269-389 (the
  `measure`, `cube_dimension`, `time_dimension` and `cube` macros)
  (SHA-256: 9213d8d6bc1eb85c26fa0bbc6a2009acd200ae44959fe1652c5f50b578442b1e)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/metadata/src/cubes.rs (`Cube`, `Measure`, `Dimension`,
  `TimeDimension`)
- Adaptation: translated for shape, D2, D9. `base_object` becomes `table`
  (and an optional `source`); `expression` becomes `aggregate` with `column`
  and `filter`, or `ratio`, on a measure, and `column` on a dimension; `type`
  is not declared, it is computed from the catalog; `hierarchies` is dropped;
  `description`, `time_zone` and `permissions` with `rows` are added; unknown
  keys are refused, where upstream ignores them.
- Red test: donat-metadata `cubes::tests::unknown_key_is_refused`
- Green evidence: the run recorded under PORT-2026-015, among them
  `unknown_key_is_refused` (upstream's `hierarchies`, `type` and `expression`
  are each an unknown field), `rows_is_required_on_every_role`,
  `a_cube_survives_serialization` and `a_cube_may_live_in_a_file_of_its_own`.
  These assert the shape of the types and were green as soon as the types
  existed; before `crates/metadata/src/cubes.rs` existed the crate did not
  compile them.
- Reviewer: as PORT-2026-014

### PORT-2026-017 — metric tool interface and the row-cap probe

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/mcp_server.py:22-23 (row limits), 41-54
  (`_table_to_result`), 74-91 (`_query_cube_with_limit_probe`), 122-179
  (`query_cube`), 272-319 (`list_cubes`, `describe_cube`), 647-649 (the
  workflow sentence)
  (SHA-256: dd2d1cff010cd8c479f5625f036c14e8da9d2ce683c461d7a88d4843dba82aea)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/metrics.rs: `list_cubes` and
  `describe_cube` (`list_cubes_result`, `describe_cube_result`, `tool_defs`),
  the workflow sentence (`WORKFLOW_STEP`), and `query_cube` (`query_cube`,
  `query_cube_result`, and the argument checks at the head of
  `parse_request`). The half of the probe that is arithmetic is elsewhere: the default of 1,000 and
  the maximum of 10,000 applied to a requested limit, with zero a limit and
  not "no limit", in crates/schema/src/metrics.rs (`plan_metric`,
  `DEFAULT_ROW_LIMIT`, `MAX_ROW_LIMIT`; donat-schema
  `metrics::tests::the_row_limit_defaults_and_is_capped`), and the cap plus
  one, the trimming and `truncated` in crates/sqlgen/src/lib.rs
  (`Ctx::metric_expr`; donat-sqlgen `metric_order_ties_and_probe`,
  `metric_zero_limit_probes_one_row`,
  `the_cap_trims_and_says_so_and_a_page_is_a_page`).
- Adaptation: D7, D8; translated for the probe and the argument checks, taken
  as interface for the tool names, arguments and result keys. `sql_only` is
  not an argument, and the generated statement is never returned. The
  presence check (`query_cube requires 'cube' and at least one measure.`) is
  made after the measure strings are split, so a list of blanks is no
  measure; the upstream checks before and lets one through. The limit check
  keeps its sentence and gains a sibling for a negative offset, which the
  upstream leaves to its deserializer. The result is `{columns, rows,
  row_count, truncated}` as upstream, with `rows` in `structuredContent`
  only: they are database values. `columns` comes from the plan and
  `row_count` from the length of the rows; trimming to the cap and
  `truncated` are computed in the statement, so nothing here slices a result.
  `list_cubes` and `describe_cube` answer only for the cubes in the caller's
  view, `describe_cube` returns a rendering of the typed declaration instead
  of the file as loaded, with the two keys role scoping forces (`rows`,
  `time_zone`), and its not-found sentence is the upstream's, for a forbidden
  cube as well.
- Red test: donat-conformance fixture `mcp/metrics/query_cube_order_and_truncated.yaml`;
  for the two tools that read no row, `mcp_metrics::mcp_metric_tools`
  (`list_cubes_manager.yaml`, `describe_cube_manager.yaml`)
- Green evidence: for `list_cubes`, `describe_cube` and the workflow sentence,
  `cargo test -p donat-conformance --test it mcp_metrics::` on 2026-11-29 —
  `test result: ok. 19 passed; 0 failed`, among them `mcp_metric_tools`,
  `an_unknown_and_a_forbidden_cube_are_refused_alike` and
  `list_and_describe_text_is_the_json_of_the_result`. Red: the same command
  against an engine without the tools failed those three — `unknown tool` for
  each call, and an `initialize` result without `instructions`. For
  `query_cube`: the same command on 2026-11-29 — `test result: ok. 24 passed;
  0 failed`, among them `mcp_metric_tools` (twenty-three `query_cube_*`
  fixtures, `query_cube_order_and_truncated.yaml` and `query_cube_offset.yaml`
  among them), `query_cube_refusals_have_exact_text`,
  `query_cube_rows_never_reach_content`, `query_cube_is_one_statement`,
  `query_cube_refuses_under_the_allowlist` and
  `a_cube_is_scoped_by_the_tenant`. Red: the same command with the tool's
  dispatch switched off failed seven of the twenty-four with `unknown tool`.
  That run was made after the fact, in a finished implementation
- Reviewer: as PORT-2026-014

### PORT-2026-018 — metric request string grammars

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/cube_cli.py:40-152 (`_parse_filter`,
  `_parse_time_dimension`, `_parse_order_by`, `_parse_order_by_specs`,
  `_build_cube_query`)
  (SHA-256: 116e6bce3733f273bb712810ed60b779db7ed0e7c0bc65b8e086b7ae5ce5da2e)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/metrics.rs (`parse_filter`,
  `parse_time_dimension`, `parse_order_by`, `name_list`, and the body of
  `parse_request` that assembles them)
- Adaptation: D6. The flag a message names (`--filter`, `--time-dimension`,
  `--order-by`) becomes the argument's name, and the rest of each sentence is
  kept. `measures` and `dimensions` arrive as lists and each element is split
  on commas, where the upstream joins the list and splits the string: the
  same names result. A name repeated in either, and a filter repeated, are
  refused instead of renamed. The grain, the operator and the direction are
  left as text by the grammar, as upstream, and judged afterwards — by donat
  with a sentence that names the value and lists the words, where the
  upstream's deserializer reports a byte position. Bounds the upstream does
  not have: 64 entries a list (16 for `order_by`), counted before and after
  splitting, and 512 bytes for a filter and for the time dimension, which a
  refusal reflects.
- Red test: donat-server `mcp::metrics::tests::filter_value_may_contain_colons`
- Green evidence: `cargo test -p donat-server --lib mcp::metrics` on
  2026-11-29 — `test result: ok. 29 passed; 0 failed`, among them
  `filter_value_may_contain_colons`, `in_requires_at_least_one_value`,
  `in_values_are_trimmed_and_blanks_dropped`,
  `time_dimension_range_needs_two_dates`, `order_by_rejects_three_parts`,
  `order_by_splits_on_commas`, `measures_split_on_commas_and_trim`,
  `direction_is_case_sensitive`, `limit_is_capped_at_ten_thousand` and
  `zero_limit_probes_one_row`. Red: the tests were written with the functions
  they call, so they did not compile before; the first run that compiled
  failed one, a bound the test had counted a byte short. End to end, each
  grammar's refusal is asserted byte for byte over `/mcp` by donat-conformance
  `mcp_metrics::query_cube_refusals_have_exact_text`
- Reviewer: as PORT-2026-014

### PORT-2026-019 — schema text and search items for cubes

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren/src/wren/memory/schema_indexer.py:230-292
  (`_describe_cube`), 337-358 and 497-608 (the cube records)
  (SHA-256: d2bc99e486bcd89e02a582f0944240ec821a3a22860c2e5fcd3c7ea1d08f4f01)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/mcp/context/cubes.rs (`describe`,
  `describe_cube`, `describe_dimension`, `records`, `cube_record`,
  `member_record`), with the four item kinds added to `ItemType` in
  crates/server/src/mcp/context/schema_text.rs
- Adaptation: a block and its records are rendered per role, for the cubes in
  that role's view and no others, from the typed declaration: a member's type
  is the one computed from the catalog and its expression the readable
  rendering `describe_cube` returns, so neither can be missing and the
  upstream's "when present" branches are not ported. The hierarchies block is
  not ported; a record has no hash and no timestamp. A dimension's expression
  is left out of its line when it is the dimension's own name, as upstream;
  `model_name` is the base table for a cube and the cube for a member, and
  only a measure is `is_calculated`, as upstream. Every name, type and
  expression is made one line of visible text before it is printed, by the
  rule the rest of the schema text is held to. `get_context` lists the four
  kinds in its definition only where the deployment publishes the metric
  tools, and names all seven in its refusal everywhere.
- Red test: donat-server insta `schema_text_with_cube`
- Green evidence: `cargo test -p donat-server --lib mcp::` on 2026-11-29 —
  `test result: ok. 282 passed; 0 failed`, among them
  `mcp::context::cubes::tests::schema_text_with_cube`,
  `a_cube_is_four_kinds_of_search_item`,
  `get_context_search_finds_a_cube_by_what_it_measures` and
  `search_never_returns_a_cube_outside_the_callers_view`; and `cargo test -p
  donat-conformance --test it mcp` — `test result: ok. 150 passed; 0 failed`,
  among them `mcp_metrics::the_context_tools_describe_the_callers_cubes`
  (`describe_schema_with_cube.yaml`). Red: the unit tests were written with
  the module they test; the conformance test failed before it, the engine
  refusing to start on a worked example that named `query_cube`
- Reviewer: as PORT-2026-014

### PORT-2026-020 — selected metric test cases

- Upstream: Canner/WrenAI @ 7ec42c34e26ae883d7a8dbed8423a936463b592d
- Source: core/wren-core/core/src/mdl/cube.rs:641-1585 (the test module)
  (SHA-256: 9109fc28d996c630abbb1866f34e940a9e8be64a0f4d469cec5b679ec377fae8)
- License: Apache-2.0; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/sqlgen/tests/metric.rs, crates/sqlgen/src/lib.rs
  (unit tests), crates/schema/src/metrics.rs (unit tests), and
  crates/conformance/fixtures/mcp/metrics/ with
  crates/conformance/tests/it/mcp_metrics.rs
- Adaptation: cases are translated as behaviour, not as source: each asserts
  donat's statement or donat's plan, never the upstream's SQL text. Translated:
  the select order with time dimensions first; the default order by the first
  time dimension and an explicit order replacing it; order by an unselected or
  a repeated member refused; a time-dimension name among the dimensions; a
  date range's two bounds, and a bound carrying a quote
  (`test_date_range_bounds_escaped`); a scalar operator without a value; the
  unknown-measure, -dimension, -time-dimension and -filter-dimension refusals.
  Not translated: every `derived_*` case (the function they test is not
  ported), the dialect-comment cases, the JSON deserialization cases (no
  request is deserialized), and `test_quote_value`.
- Red test: donat-sqlgen `metric_literals_go_through_quote_lit`
- Green evidence: for the cases about the statement, the run recorded under
  `WRENAI-METRICS-SQL` — `metric_literals_go_through_quote_lit` (a date-range
  bound carrying a quote), `metric_measures_only`,
  `metric_time_bucket_timestamptz_zone`, `metric_order_ties_and_probe`,
  `metric_offset`, `metric_request_filters_are_written_outside_the_predicate` (formerly `metric_request_filters_after_predicate`) and
  `a_date_range_is_half_open_in_the_declared_zone`. The cases about the
  request — the default and explicit order, the refusals — are the planner's,
  and are recorded under PORT-2026-014. End to end, over `/mcp`: the run
  recorded under PORT-2026-017 — `query_cube_date_range_half_open.yaml`,
  `query_cube_time_dimension_in_dimensions.yaml`,
  `query_cube_order_and_truncated.yaml`, and the refusals of
  `query_cube_refusals_have_exact_text`.
- Reviewer: as PORT-2026-014


### PORT-2026-021 — password composition rules and breached-password screening

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/proxy/auth/password_policy.py:29 (`HIBP_TIMEOUT_SECONDS`),
  35-55 (`_has_uppercase`, `_has_lowercase`, `_has_digit`,
  `_has_special_character`), 86-95 (`_policy_violations`), 118-123
  (`_is_suffix_in_range_response`), 126-143 (`_is_password_breached`)
  (SHA-256: ab139caae9737ad1339d5e994822199030779c0360df67e16ecf94a315895920);
  litellm/proxy/auth/login_utils.py:62-75 (`BREACH_RECHECK_INTERVAL`,
  `_breach_recheck_due`), 78-108 (`screen_login_password_for_breach`), 63
  (`PASSWORD_RESET_ALLOWED_ROUTES`, as the list of what a session that must
  change its password may still do)
  (SHA-256: 5763792fbd8c69d0be39ce6b5b8c96cfae85c1dce59a9dd02c104d1039840460)
- License: MIT; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/auth/password.rs (composition checks, range
  parser, the screening request), crates/server/src/auth/mod.rs (login-time
  screening, the session that may only change its password),
  crates/server/src/auth/config.rs (`DONAT_AUTH_PASSWORD_REQUIRE`,
  `DONAT_AUTH_PASSWORD_BREACH_CHECK`, `DONAT_AUTH_PASSWORD_BREACH_API`)
- Adaptation: the record was written before the code (commit 71126d5, before
  47b129b). The class checks keep their Unicode-aware rule: a letter or digit
  of any script is alphanumeric, so an accented letter never counts as the
  special character. Changed: composition rules and screening are off by
  default (upstream: on), because the login's existing rule is length only and
  screening sends a request to a third party; donat's own minimum length and
  floor are kept; messages follow the login's lower-case sentences and keep
  its error code `weak_password`, and a breached password is a new code
  `breached_password`; the screening request goes through the engine's shared
  HTTP client, its base address is configurable and must be https or
  loopback; a lookup that failed at sign-in is recorded like one that was
  made, as upstream records the time either way, so while the service is down
  a person waits on it once a day rather than at every sign-in; setting a
  password clears the last-check time; a session that must change its password
  is refused everywhere but the password change, the session report and
  sign-out (upstream lists its own three routes), and a password set by an
  operator from the command line must be changed unless `--no-change-required`
  is given. Not ported: bulk validation (`validate_passwords_bulk`) — the
  engine sets one password at a time; offline-mode detection.
- Red test: crates/conformance/tests/it/auth_login.rs —
  `a_password_an_operator_set_must_be_changed_before_anything_else`,
  `composition_rules_apply_only_where_a_deployment_names_them`,
  `a_breached_password_is_refused_where_a_password_is_chosen`,
  `a_password_found_breached_at_sign_in_must_be_changed` (red before 47b129b;
  the fail-open case passed before screening existed, as it should)
- Green evidence: on 47b129b, `cargo test -p donat-conformance --test it --
  auth_login:: sso_login:: mcp_oauth::` — 70 passed, 0 failed;
  `cargo test -p donat-server --lib` — 759 passed, 0 failed
- Reviewer: pending — the independent review of the whole feature range


### PORT-2026-022 — sign-in by a code typed on another device

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/proxy/management_endpoints/ui_sso.py:193-195, 199
  (start rate-limit window and count, user-code alphabet and shape), 331-341
  (`_hash_cli_sso_secret`, `_normalize_cli_sso_user_code`,
  `_generate_cli_sso_user_code`), 352-353 (`_is_valid_cli_sso_user_code`)
  (SHA-256: 34f118a4b59c3ba1e41d23b01adef5ca2a9425da317195b1eebb4b56d9e9a064)
- License: MIT; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/auth/device.rs (user code, its normal form,
  the stored form of the device code), crates/server/src/auth/oauth.rs (the
  device-code grant at the token endpoint)
- Adaptation: the record was written before the code (commit 971541c, before
  0eb5db2). The wire protocol is RFC 8628 (device authorization grant) rather
  than the upstream's own start and poll endpoints; what is translated is the
  user code — eight characters of an alphabet without look-alikes, drawn
  without modulo bias, shown as `XXXX-XXXX`, compared after upper-casing and
  dropping everything that is not a letter or digit — the SHA-256 stored form
  of the secret half, and the per-address start limit, 30 a minute, for which
  the throttle gained a per-key window. Changed: a poll that presents a real
  device code from its own client is taken back off the token endpoint's
  guessing count, since a device polling every five seconds for ten minutes is
  not guessing; the person's answer goes through the same person-at-their-own-
  browser check as the consent screen; an approved device code is deleted by
  the trigger that ends a person's grants. Not ported: the upstream's team
  picker and its poll secret header (RFC 8628 has the device code itself as
  the secret).
- Red test: crates/conformance/tests/it/mcp_oauth.rs — the device-flow cases
  (19 passed, 7 failed before 0eb5db2: six new cases and the metadata
  assertion)
- Green evidence: on 0eb5db2, `mcp_oauth::` 27 passed, `auth_login::` 30
  passed, `sso_login::` 20 passed; `cargo test -p donat-server --lib` 767
  passed
- Reviewer: pending — the independent review of the whole feature range
### The deploy artefacts, PORT-2026-023 … 029

The Helm chart, the Terraform module and their CI workflow
([[operations/decisions/008-a-cluster-deployment-is-a-chart-that-refuses-what-the-engine-would]])
adapt `LITELLM-HELM`. These are deploy files, not engine code, so the
"red test" field names the mechanical check that holds each one, and that
check was written with the file, not before it. Every source file was read
and hashed from the read-only checkout on 2026-11-29 after
`git sparse-checkout add '/litellm/deploy/*'`; the workflow was read with
`git show HEAD:.github/workflows/test-terraform-modules.yml`. Nothing in the
checkout was executed. `litellm/enterprise/` was not opened. Each adapted
file carries `Contains adapted third-party material; see
THIRD_PARTY_NOTICES.md.` and nothing more specific; the chart ships its own
copy of the notice so a packaged chart carries it.

Green evidence shared by all seven, on 2026-11-29 (helm v4.3.2, kubeconform
v0.7.0, terraform v1.9.8, hashicorp/helm provider v3.3.0):
`python3 scripts/check_helm_chart.py` printed `helm lint` clean for both
values files, `kubeconform` `Valid: 5, Invalid: 0` for the defaults and
`Valid: 12, Invalid: 0` for `ci/full-values.yaml`, and `33 refusal and render
cases hold`. In `deploy/terraform/donat`, `terraform fmt -recursive -check`
exited 0, `terraform validate` printed `Success! The configuration is valid.`,
and `terraform test` printed `10 passed, 0 failed`. `terraform validate` in
`examples/default` printed the same success line.

### PORT-2026-023 — chart metadata and ignore list

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/deploy/helm/litellm/Chart.yaml
  (SHA-256: 82a6eb95a98ccbc60a388d8d6c567066ffc171b7f5a837cc226ec35501505200);
  litellm/deploy/helm/litellm/.helmignore
  (SHA-256: 004332a708e44ab8f17bd33bd32bbde6034d49109f452858a143bdffb6913b36)
- License: MIT; notice in THIRD_PARTY_NOTICES.md "LiteLLM (MIT)" and
  deploy/helm/donat/THIRD_PARTY_NOTICES.md
- Destination: deploy/helm/donat/Chart.yaml, deploy/helm/donat/.helmignore
- Adaptation: `.helmignore` kept, except that `/tests/` is dropped because the
  chart has no helm-unittest suite. In `Chart.yaml`, only the shape is kept
  (`apiVersion: v2`, `type: application`, the image-source annotation). Name,
  description, versions, `kubeVersion`, home, sources and keywords are
  donat's. `appVersion` is `0.10.0`, the first release after the engine's own
  login landed (v0.9.0 lacks `donat.auth_user`), and `cut-release.yml` now
  refuses to tag a version it does not match.
- Red test: `scripts/check_helm_chart.py` (`helm lint`, both values files)
- Green evidence: shared, above
- Reviewer: pending (the independent review of the whole feature range)

### PORT-2026-024 — values layout, schema and the full CI values

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/deploy/helm/litellm/values.yaml
  (SHA-256: 032b75af7525f75f8fbf10dde67121cb16d11cd1c5d37c73f76e1a1b2c3de098);
  litellm/deploy/helm/litellm/values.schema.json
  (SHA-256: d14170ef8f6cb86881c09912e8a009bf93eea99461bf6ff35b75526dc95944fa);
  litellm/deploy/helm/litellm/ci/test-values.yaml
  (SHA-256: ef1f7edbbc76f21aa51d1dedcdcb997cb2a1e627dfa3aecbf8e4576d0b46b932)
- License: MIT; notice as PORT-2026-023
- Destination: deploy/helm/donat/values.yaml, deploy/helm/donat/values.schema.json,
  deploy/helm/donat/ci/full-values.yaml
- Adaptation: kept the `image` block (`repository`, `tag` falling back to
  appVersion, `digest` pinning the bytes) and its schema, `imagePullSecrets`,
  the migration Job's `hooks.helm` / `hooks.argocd` switch,
  `activeDeadlineSeconds` with the reasoning for it, `serviceAccountName`
  with the hook-ordering explanation, `podAnnotations` (the Istio sidecar
  example), and the PDB fallback wording. The schema keeps the draft-07 shape
  and the `image` rules; every other property is donat's. Everything else is
  donat's: `secrets` (Secret references only), `env` with its refused names,
  `login`, `metadata` and `migrations.application` with three sources,
  `validate.where`, `database.sslRootCert`, `panel`, `shutdown`, the probes
  on `/readyz` and `/healthz`, and non-empty hardening defaults (upstream
  ships them empty). Not carried over: componentized/monolith modes, master
  key, model configuration, Redis, connection pool, KEDA, metrics server,
  collector, billing metrics, Lens, the admin UI. The CI values file keeps
  only its purpose (one file that switches everything on for a render) and
  is rewritten for donat.
- Red test: `scripts/check_helm_chart.py` (lint and render with
  `ci/full-values.yaml`; the `metadata.source=bogus` and
  `validate.where=sometimes` refusals come from the schema)
- Green evidence: shared, above
- Reviewer: pending

### PORT-2026-025 — helper templates

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/deploy/helm/litellm/templates/_helpers.tpl
  (SHA-256: dcb7ed5c18d07165d7413d53911911f52b6b0d7179e3af77f0d0c567c486f4be)
- License: MIT; notice as PORT-2026-023
- Destination: deploy/helm/donat/templates/_helpers.tpl
- Adaptation: kept and renamed `name`, `fullname` (plus the common
  "release name already contains the chart name" rule), `image`,
  `commonLabels` (plus `app.kubernetes.io/version`), one `selectorLabels`,
  `serviceAccountName`, the migration Job's ServiceAccount fallback to
  `default` (with its reasoning), the `podLabels` selector-collision refusal,
  and `envFrom`, which now takes `envConfigMaps`, `secrets.existingSecret`
  and `secrets.extraSecrets`. The PDB helper moved into its template
  (PORT-2026-028). New and donat's own: `donat.checks` (every render-time
  refusal), `donat.credentialPattern` (names that end like a credential),
  `donat.publicUrl` (`DONAT_AUTH_PUBLIC_URL`, named once: https only for a
  host listed under `ingress.tls`, otherwise explicit),
  `donat.migrations.jobName` (a hashed name when the Job is not a hook),
  `donat.env` (keeps `DONAT_METADATA_DIR` out of the Job), the file-key and
  ConfigMap/volume helpers, `donat.hookAnnotations`, and
  `donat.terminationGracePeriodSeconds` (delay + grace + 10). Every
  LiteLLM-specific helper was left out.
- Red test: `scripts/check_helm_chart.py`, the 22 refusal cases
- Green evidence: shared, above
- Reviewer: pending

### PORT-2026-026 — the workload: Deployment, Service, HPA

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/deploy/helm/litellm/templates/_workload.tpl
  (SHA-256: 1e5779600b8a9468282b7969a2314bc618c43a730cf940168ff86c3071837f37),
  through templates/monolith/deployment.yaml
  (SHA-256: cd702995d55653628d0e02af8048d89de8d91fa2b42dd9a0b2a1f881525b0f44),
  templates/monolith/service.yaml
  (SHA-256: 753d4eb74867624bdb53e580850bf43abc4c7baa0aad26600301b992e5535865) and
  templates/monolith/hpa.yaml
  (SHA-256: 0be5d5a7f8f4f30284b9e20aa7c499e7f655dd3d419b80806af38ec9d20631b4)
- License: MIT; notice as PORT-2026-023
- Destination: deploy/helm/donat/templates/deployment.yaml, service.yaml, hpa.yaml
- Adaptation: kept the Deployment's shape (replicas omitted under an
  autoscaler, `minReadySeconds`, `strategy`, the config checksum annotation,
  ServiceAccount and token automount, pod and container security context,
  `extraInitContainers` / `extraContainers` through `tpl`, scheduling fields,
  the grace period), the Service, and the HPA's CPU and memory metrics.
  Changed: one container running `donat serve` on 8080; the checksums cover
  the metadata and migration files, because the engine reads both at boot;
  an optional `validate` init container; the metadata, CA and `/tmp`
  volumes; `terminationGracePeriodSeconds` is always set, from the shutdown
  pair. Not carried over: the metrics and collector sidecars, KEDA, the
  request- and token-rate HPA metrics, the metrics Service and the
  ServiceMonitor (the engine has no `/metrics` yet).
- Red test: `scripts/check_helm_chart.py` (`terminationGracePeriodSeconds:
  40`, `path: /readyz`, `readOnlyRootFilesystem: true`,
  `DONAT_METADATA_DIR` present in the Deployment, kubeconform on both renders)
- Green evidence: shared, above
- Reviewer: pending

### PORT-2026-027 — the migration Job

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/deploy/helm/litellm/templates/migrations-job.yaml
  (SHA-256: 2d117e387471d3a59436f086083676a90cea8ba5cb33a34731bf6a58467c8c64)
- License: MIT; notice as PORT-2026-023
- Destination: deploy/helm/donat/templates/migrations-job.yaml (and the
  donat-only deploy/helm/donat/templates/configmaps.yaml it mounts)
- Adaptation: kept the Helm pre-install/pre-upgrade hook with
  `before-hook-creation`, the alternative Argo CD PreSync hook,
  `backoffLimit`, `ttlSecondsAfterFinished` (left out under Argo CD),
  `activeDeadlineSeconds`, the merged pod labels, `restartPolicy: Never`,
  and no ServiceAccount token. Changed: one container whose script runs
  `donat migrate` over the engine's migrations, then the application's, then
  `donat migrate --metadata-dir` for Process revisions and event-trigger
  DDL (one per listed source), then `donat validate`. The environment is
  the engine's, without `DONAT_METADATA_DIR`, and the script unsets it in
  case a whole Secret carries it. New: the hook-scoped
  ConfigMap copies (the Job's weight minus one, deleted after the hooks
  succeed), and a hashed Job name when it is not a hook. Without
  them the hook could not mount metadata the same release creates. Not
  carried over: the control-plane mode, the Prisma command, command/args
  overrides.
- Red test: `scripts/check_helm_chart.py` (`DONAT_METADATA_DIR` absent from
  the Job; full render validated by kubeconform)
- Green evidence: shared, above
- Reviewer: pending

### PORT-2026-028 — ServiceAccount, PDB, Ingress, NOTES, extra resources, README

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: templates/serviceaccount.yaml
  (SHA-256: dc9cd93cc2ec03a7f4ead7553afa4323142c08ed181bc3bcbd1c2d690cfd1ae6);
  templates/monolith/poddisruptionbudget.yaml
  (SHA-256: b2b09d235de67191a678ab19f6fb899e4a3b3faaa2a55fec0b9a09bbf06578fb)
  with the `litellm.pdb` helper in `_helpers.tpl` (hash above);
  templates/ingress.yaml
  (SHA-256: 0e5cfa7b8de663362475b4b1e62db1e7efc979df2625759af0e1bda6f8c0d925);
  templates/NOTES.txt
  (SHA-256: fc29503c39fb1aa194db26f771ca3cf0d573e9224dbedb173d410d670ce44a73);
  templates/extra-resources.yaml
  (SHA-256: 76da7b05530b0069db8da805e9757f088eff0c05c5bbe86096bc321373e9799e);
  README.md
  (SHA-256: bb4145dce2cdc1918bec5d5a3f43bdd73520fd2a5c0224686d1165c8a1ff670b);
  all under litellm/deploy/helm/litellm/
- License: MIT; notice as PORT-2026-023
- Destination: deploy/helm/donat/templates/serviceaccount.yaml,
  poddisruptionbudget.yaml, ingress.yaml, NOTES.txt, extra-resources.yaml;
  deploy/helm/donat/README.md
- Adaptation: one ServiceAccount, not three. The PDB keeps its
  minAvailable-wins rule, its explicit-zero handling and its
  `maxUnavailable: 1` fallback. The Ingress keeps its className,
  annotations and TLS passthrough and the monolith catch-all; donat's routes
  are one server on one origin, so every host gets `/` to the one Service,
  and the per-component paths, controller-specific path types and
  `extraPaths` are gone. NOTES keeps only the release line and the
  port-forward; the rest is donat's (how a role is established, the first
  person by `donat auth invite`). `extra-resources.yaml` is verbatim apart
  from its marker. The README keeps only a section order (install, then
  modes, then testing), and its text is donat's.
- Red test: `scripts/check_helm_chart.py` (`ingress.enabled` with no host is
  refused; the full render with PDB, Ingress and extra resources is
  validated by kubeconform)
- Green evidence: shared, above
- Reviewer: pending

### PORT-2026-029 — Terraform module layout, its test and the CI workflow

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/deploy/terraform/litellm/README.md
  (SHA-256: 55d6e792949b5e90ecca02b4d67a01c21dcf6ddf657fa0339f57cabc9271f47f);
  litellm/deploy/terraform/litellm/aws/versions.tf and
  aws/examples/default/versions.tf (identical; SHA-256:
  cb6690cd1d39468eb2bb8f0136b230b445a0e9501f5deb4b1f5fc1691ad02c1d);
  aws/examples/default/providers.tf
  (SHA-256: 166a2a784dc04b383dbc6b2c1182c0bc562bec16e0fb0843730146736edaec8b);
  aws/tests/images.tftest.hcl
  (SHA-256: 099ca3d23dda275d1892ea37d770ff87e8193e17ef78cd6c814b568048070eec);
  .github/workflows/test-terraform-modules.yml
  (SHA-256: d4451ccffc71d6ee721f2e4da23346b9cc25102ad530d7870ba2c4c212067b26)
- License: MIT; notice as PORT-2026-023. (`litellm/deploy/terraform/provider/`
  carries its own Apache-2.0 `LICENSE` and was not used.)
- Destination: deploy/terraform/donat/versions.tf,
  deploy/terraform/donat/examples/default/{versions,providers}.tf,
  deploy/terraform/donat/tests/values.tftest.hcl, .github/workflows/deploy.yml
- Adaptation: the upstream modules build AWS ECS and GCP Cloud Run stacks,
  and none of their resources is used. Kept: the principle that the module
  configures no provider and the example root does (with the reason, in
  `providers.tf`); `required_version = ">= 1.9.0"`; the `examples/default`
  layout; plan-only `terraform test` runs against `mock_provider` with
  `expect_failures` for refused inputs; and the CI steps (`fmt -recursive
  -check -diff`, `init -backend=false -input=false`, `validate`, `test`,
  path filters, `concurrency`, read-only permissions). Changed: the one
  provider is `hashicorp/helm` `>= 3.0.0, < 4.0.0`, and the module is one
  `helm_release` of the chart. `main.tf`, `variables.tf` and `outputs.tf`
  are donat's, and so are the ten test runs. The workflow adds a Helm job
  that runs `scripts/check_helm_chart.py` after installing kubeconform, and
  validates the example as well as the module.
- Red test: `deploy/terraform/donat/tests/values.tftest.hcl` (ten runs,
  among them `a_credential_is_not_a_plain_setting`, `metadata_has_one_source`
  and `login_needs_an_origin`)
- Green evidence: shared, above
- Reviewer: pending

### The journal ports, PORT-2026-030 … 031

The call journal of
[[api-surfaces/decisions/025-every-call-leaves-one-row-and-the-journal-is-read-through-tools-a-deployment-names]]
translates the two functions of one upstream file; `LITELLM-SPEND-LOGS` in
"Active references" is the reference they share, and lists what was only read.
Both records were written in the same change as the code, after the red run
below and before the code was reviewed. Line ranges are against the commit
named; every hash was taken from that checkout on 2026-11-29, which was read
and hashed only, never executed. As for the WrenAI ports, a Rust file holding
translated code carries the single line
`// Contains translated third-party code; see THIRD_PARTY_NOTICES.md.`, and
this register, decision 025 and `THIRD_PARTY_NOTICES.md` are the only places
that name the upstream.

How both were seen to fail: the conformance suite was written first and run
against the engine with the declaration loaded and nothing behind it, on
2026-11-29: `cargo test -p donat-conformance --test it mcp_journal:: --
--test-threads=6` — `test result: FAILED. 1 passed; 14 failed`. The one that
passed was `validate_refuses_a_tracked_call_log`, a metadata check written
with the declaration; among the fourteen,
`the_queue_drops_the_oldest_calls_over_its_budget_and_says_so` (`left: 0,
right: 2` — nothing was written) and
`the_queue_is_flushed_once_more_when_the_engine_stops` (`left: 0, right: 3`).

### PORT-2026-030 — the queue's budget and drop-oldest

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/proxy/db/spend_log_batching.py:35-67
  (`_row_payload_bytes`, `spend_log_row_bytes`), 70-101
  (`spend_log_queue_within_budget`)
  (SHA-256: 717bee97b1131a729a805b672d7226a33b5f180d3ca0ef29ca8bee5a309b8a42)
- License: MIT; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/journal/queue.rs (`CallQueue::push`,
  `CallQueue::put_back`, `CallQueue::trim`, `CallQueue::take_dropped`)
- Adaptation: a row is measured by its encoded length, as upstream measures a
  row by serializing it — but here the row is queued already encoded, as the
  JSON object the insert statement reads, so the measure is the bytes that go
  on the wire and nothing is serialized twice; upstream's refusal of an
  unserializable row (counted as zero) has no counterpart, because an encoded
  row cannot fail to measure. The drop is the same rule — oldest first, until
  the queue is within budget, the newest kept whatever it costs — kept as a
  running total so a push measures only what it adds and what it drops. Added,
  with no counterpart upstream: a row budget beside the byte budget (upstream
  argues against a row cap on a queue whose rows may carry prompts; a journal
  row here never carries an argument or a result and is a few hundred bytes,
  so a row cap is the knob an operator can reason about, and the byte budget
  still bounds memory); `put_back`, which returns a batch a flush could not
  write to the front of the queue and drops from it first (the re-queue is
  behaviour taken from `db_spend_update_writer.py`'s "re-queued for retry on
  next tick"); and the count of what was dropped, which the next flush logs.
- Red test: donat-conformance
  `mcp_journal::the_queue_drops_the_oldest_calls_over_its_budget_and_says_so`
  (the red run above)
- Green evidence: the same suite on 2026-11-29 — `test result: ok. 15 passed;
  0 failed`, and after the review's four cases were added `19 passed; 0
  failed`; and `cargo test -p donat-server --lib journal` — among them
  `the_oldest_rows_go_first_over_the_row_budget`,
  `the_oldest_rows_go_first_over_the_byte_budget`,
  `the_newest_row_is_kept_whatever_it_costs` and
  `rows_put_back_are_older_than_what_arrived_since_and_go_first`, written with
  the implementation and green evidence only.
- Reviewer: one independent review of the whole feature range, run on
  2026-11-29 (CLAUDE.md, "Quality Review at Feature Completion"); its findings
  and where each landed are in decision 025, "After the independent review"

### PORT-2026-031 — cutting a flush into bounded statements

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/proxy/db/spend_log_batching.py:31-32
  (`_STATEMENT_FRAMING_BYTES`, `_ROW_SEPARATOR_BYTES`), 104-144
  (`spend_log_write_batches`)
  (SHA-256: 717bee97b1131a729a805b672d7226a33b5f180d3ca0ef29ca8bee5a309b8a42)
- License: MIT; notice in THIRD_PARTY_NOTICES.md "Source-level ports"
- Destination: crates/server/src/journal/queue.rs (`write_batches`,
  `payload`)
- Adaptation: the loop is translated unchanged — consecutive slices, each
  within a row cap and a byte budget that counts the framing and one separator
  per row after the first, a row over the byte budget yielded alone rather than
  dropped. Changed: the framing constants are those of the payload this engine
  sends, a JSON array (`[]` and `,`), written down rather than derived from a
  serializer, because the payload is joined by hand from encoded rows;
  `payload` joins them, so what is measured and what is sent are one string;
  slices are returned as index ranges; the caps are this engine's (500 rows,
  1 MiB). The statement each slice becomes — one `INSERT ... SELECT ... FROM
  jsonb_to_recordset($1)`, with the tenant mapped through the registry and
  `on conflict (id) do nothing` — has no counterpart upstream.
  Changed after the independent review of 2026-11-29, with no counterpart
  upstream: a batch the database refuses for its data (SQLSTATE class 22 or
  23) is written again row by row and a row refused alone is dropped and
  counted, so one row cannot hold back every flush after it; red first as
  `mcp_journal::a_name_the_caller_wrote_neither_stops_the_journal_nor_is_kept`
  (the review's red run: `test result: FAILED. 15 passed; 4 failed`), green
  in the same suite afterwards (`19 passed`).
- Red test: donat-conformance
  `mcp_journal::the_queue_is_flushed_once_more_when_the_engine_stops` (the red
  run above)
- Green evidence: the run recorded under PORT-2026-030; and
  `batches_cover_every_row_once_within_both_budgets`,
  `a_row_over_the_byte_budget_is_written_alone` and
  `the_byte_budget_measures_the_payload_exactly`, written with the
  implementation and green evidence only.
- Reviewer: as PORT-2026-030

### PORT-2026-032 — the request metrics and their latency buckets

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/integrations/prometheus.py:720-768 (the request counters and
  the end-to-end latency histogram)
  (SHA-256: f0417389c22bf4d3de40bfb7497eb07511497cc95ffef74f4dcabc71d40fd5fd);
  litellm/types/integrations/prometheus.py:147-166 (`LATENCY_BUCKETS`)
  (SHA-256: 0270ed2d63e691b742add06600a4a669ecbd0fde4cbd45fb4d4b8d9293a0ba24)
- License: MIT; notice in THIRD_PARTY_NOTICES.md (LiteLLM)
- Destination: crates/server/src/telemetry.rs
- Adaptation: the split between every request and the failed ones, and one
  end-to-end latency histogram, are taken; the bucket bounds are taken up to
  120 s (this engine's statement timeout is 30 s, so 300-600 s buckets would
  never be reached). Changed: labels are this engine's — surface, role,
  status, error code, and for an MCP call the tool it named when the
  deployment has one — never a person, a tenant or a caller's text; no model,
  token, spend or budget metric (the engine routes no model). The exposition
  is written by hand (no client library), and served on a port of its own.
- Red test: donat-conformance
  `metrics_endpoint::calls_are_counted_and_served_on_the_metrics_port_only`
- Green evidence: the same case, and `telemetry::tests` in donat-server.
- Reviewer: pending

### PORT-2026-033 — reading a credential from HashiCorp Vault

- Upstream: BerriAI/litellm @ 6d8c2e009e512c0932b6577f0fa4dcbaff4528be
- Source: litellm/secret_managers/hashicorp_secret_manager.py:151-215 (AppRole
  login), 276-330 (namespace header, KV v2 URL layout)
  (SHA-256: 05eb8358695ac64a2a5aad460a96049bee10c957185f5bdd94f1cd77501b5ac3)
- License: MIT; notice in THIRD_PARTY_NOTICES.md (LiteLLM)
- Destination: crates/server/src/secrets.rs
- Adaptation: the KV v2 URL (`/v1/<mount>/data/<path>`), the
  `X-Vault-Namespace` header and the AppRole login body and token path are
  taken. Changed: a secret is named by a reference in the variable that holds
  the credential (`vault://mount/path#key`) instead of by a lookup the
  application makes; it is read once at start-up, before any thread exists,
  and written into the environment; Kubernetes service-account login is added;
  TLS-certificate login and token caching across calls are not taken (one
  resolution per start); no secret value is ever put in a message.
- Red test: donat-conformance
  `secret_store::a_credential_is_read_from_vault_before_anything_reads_it`
- Green evidence: the same suite (`secret_store::`), and `secrets::tests` in
  donat-server.
- Reviewer: pending

### Not ported

Recorded so that nobody ports them by assuming they were missed:
`core/wren/src/wren/declared_defaults.py:185-198` (SHA-256:
`8a346fd3df63d6bbae15786eb6953e38b00e835a7cbff092601d0b109c192a7a`), the
Python twin of PORT-2026-001's source, read as a behaviour reference only;
`slugify` at `core/wren/src/wren/memory/markdown.py:32-37` for any use by a
request, because Donat writes no knowledge file at run time (PORT-2026-011
plans it for the deploy-time `donat memory dump` only); the parsers and the
index synchronisation of the same directory
(`markdown.py:44-66`, `69-93`; `store.py:686-719`) and the `store` and `load`
commands (`cli.py:396-439`, `1059-1158`), because Donat keeps no run-time
files and no index, and `load` writes agent memory from a file, which is the
reverse of the direction Donat allows; and the paged schema index and the
id-resolving reader of `core/wren/src/wren/context_adapter.py` (619-629,
1047-1180), which an earlier design planned to translate and the accepted one
does not use.

From the metric work (`WRENAI-METRICS`), for the same reason:
`core/wren-core/core/src/mdl/cube.rs:271-408` (`resolve_measures`,
`find_measure_refs`, `sql_offset`; SHA-256:
`9109fc28d996c630abbb1866f34e940a9e8be64a0f4d469cec5b679ec377fae8`), which
inlines a derived measure by substituting SQL text and is replaced by a typed
`ratio`; `core/wren/src/wren/_json_values.py:16-61` (`unique_column_names`,
`normalize_value`; SHA-256:
`b640324a596e087cb0416bb2ff18d9f0186067de6a30832988ce85f3b8c13463`), because
duplicate outputs are refused, member names are unique per cube and values are
Postgres's own JSON rendering; `core/wren/src/wren/context.py:704-821`
(SHA-256: `ebf1c4cf31ab442450c80fa150fc5275fdf2ff303624e4cdb50ac27caa5690d6`),
the cube file layout and loader, read as a behaviour reference only — a cube
here is a section read by the ordinary loader, and a malformed one refuses the
load where upstream skips it; `core/wren-core-base/src/mdl/builder.rs:358-462`
(SHA-256: `6ce5e351c55d3615fc959d200e1376fee88cb69114e34e49ea64bd8e4c263bb6`),
test builders, behaviour only; and `core/wren-mdl/mdl.schema.json:124-229`,
`481-535` (SHA-256:
`8109f34e80a06ec384cd5b86d41f46f9c541e12a7c77d60f5e983d6c0667ee6e`) with
`docs/core/guides/cubes.md` (SHA-256:
`91cf243e261b0db37a4441867bdeee0aa6351612180f7978f6ccac57d1de0a1f`; CC BY 4.0),
the field reference and its prose, read for behaviour with no text copied.

From the journal (`LITELLM-SPEND-LOGS`), for the same reason:
`litellm/proxy/db/daily_spend_bulk_upsert.py` (SHA-256:
`9b5b5115b73a5588c8875ff6209080ba723581ce1aa948630b8c323d35369e44`), the daily rollup upsert, because totals are one statement
over the raw rows and were measured fast enough (decision 025);
`litellm/proxy/db/spend_log_tool_index.py` (SHA-256:
`b4c1984deae894a9622166e9da318311b5fb0b00696bdf9cf879e7d1500ec093`), the per-tool index, because a journal row is one call of
one tool and `operation` is indexed per tenant; and, read as behaviour only,
`litellm/proxy/schema.prisma` (SHA-256: `de72b0ecb7f4cb2d76141d4167506ced050b0d81bda8d022cbe15757625ed1be`; `model
LiteLLM_SpendLogs` at 930-973 and the `LiteLLM_Daily*Spend` models),
`litellm/proxy/db/db_spend_update_writer.py` (SHA-256: `fde39ce81b70ae8b3f6abb0d41e21cd6f140716c2014b719e5a361a691c46973`;
the timed flush and the re-queue of what a flush could not write), and
`litellm/proxy/db/db_transaction_queue/spend_log_cleanup.py` (SHA-256:
`59082d4492d174448c4cf3b55cd4ddebf89d9ea41c7effca1e5b69cd64a012d9`; retention as bounded batch deletes, oldest first), with no
code translated from any of them.

## Per-port record template

Add one subsection for every actual imported file:

~~~markdown
### PORT-YYYY-NNN — short description

- Upstream: owner/repo @ full-commit
- Source: exact/path.ext (SHA-256: ...)
- License: SPDX identifier; notice copied to THIRD_PARTY_NOTICES.md line ...
- Destination: crates/.../file.rs
- Adaptation: what was changed in the independent Rust rewrite
- Red test: crate/test path and exact test identifier
- Green evidence: command and reviewed output
- Reviewer: name/date
~~~

A code review rejects a port whose source path, license, notice, red test, or
destination is absent. A source reference with status behavior only cannot be
promoted to copied code by changing its description; it needs a new eligible
record.
