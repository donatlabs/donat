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
| WRENAI-CONTEXT | [Canner/WrenAI](https://github.com/Canner/WrenAI) 7ec42c34e26ae883d7a8dbed8423a936463b592d | `core/wren-context-loader/src/project.rs`, `core/wren/src/wren/memory/markdown.py`, `core/wren/src/wren/context_adapter.py`; planned: `core/wren/src/wren/memory/{index_backend.py,schema_indexer.py,store.py}`; interface only: `core/wren/src/wren/mcp_server.py` | Apache-2.0 (root `LICENSE` path map; `core/wren/pyproject.toml`, `core/wren-context-loader/Cargo.toml`) | source-level translation of the functions in PORT-2026-001…004, with the further ports listed as planned under "Source-level ports"; interface reference for the context tools' names and result shapes; no file copied verbatim; no identifier, comment, message or key in donat names the upstream | `crates/metadata/src/knowledge.rs` tests; `crates/server/src/mcp/context` tests and `crates/conformance/tests/it/mcp_context.rs` |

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
- License: Apache-2.0. No function body is copied.
- Selected behavior: the names of the five engine-owned context tools, their
  parameter names and defaults, and the keys of their results follow this
  file, so that an agent or a skill written against the upstream's MCP server
  finds the same tools here. What each returns is Donat's: rules and examples
  scoped to the caller's role, an example whose payload is a published tool
  call rather than SQL, and a schema text over the role's published surface.
- Destination: independent Rust implementation in `crates/server/src/mcp`,
  published by the `context:` section of `mcp.yaml`. **Not yet landed**; no
  red test is named until the slice that adds the tools.

No source-level port is made by these records, so `THIRD_PARTY_NOTICES.md` is
not created or changed for this slice.

## Source-level ports

Each record below is a translation of named upstream functions into Donat's
Rust, admitted under the rule at the top of this file. `WRENAI-CONTEXT` in
"Active references" is the reference they share. Each record was written
before its code, as the admission rule requires, and names the test that
failed first. Line ranges are against the commit named; every file hash was
re-taken from that checkout on 2026-11-28. The checkout was read and hashed
only, never executed.

Per the attribution rule in
[[api-surfaces/decisions/015-engine-owned-context-tools-are-published-through-mcp-yaml]],
this register, that decision and `THIRD_PARTY_NOTICES.md` are the only places
that name the upstream. A Rust file holding translated code carries the single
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

### Planned, not yet admitted

These translations belong to later slices. They are listed so that the
reference's whole surface is in one place; none has a record, a red test or a
translated byte in the repository yet, and each gets its own `PORT-` record,
with the test that fails first, before the change that lands it. The hashes
are of the files as read on 2026-11-28.

| What | Upstream source | SHA-256 of file | Planned destination |
| --- | --- | --- | --- |
| Lexical search | `core/wren/src/wren/memory/index_backend.py:26-30` (`_tokens`), `91-107` (`GrepIndex.search`) | `90f05ccb7641bdd6d295de0ad453d7c12f7fd7c955dd26ab7eb34dd2c398f59f` | `crates/server/src/mcp/context` |
| Schema text | `core/wren/src/wren/memory/schema_indexer.py:94-124`, `127-152`, `155-196`, `216-227`, `647-653` | `d2bc99e486bcd89e02a582f0944240ec821a3a22860c2e5fcd3c7ea1d08f4f01` | `crates/server/src/mcp/context` |
| Schema search documents | `core/wren/src/wren/memory/schema_indexer.py:309-360`, `366-401`, `404-448`, `451-474` | same file | `crates/server/src/mcp/context` |
| Full-or-search switch | `core/wren/src/wren/memory/schema_indexer.py:70`; `core/wren/src/wren/memory/store.py:313-344` (`get_context`) | `store.py`: `e918732d1a90232966c8b895102ad29fbe29a18e23108dd2e40d854806742647` | `crates/server/src/mcp/context` |

Not ported, recorded so that nobody ports them by assuming they were missed:
`core/wren/src/wren/declared_defaults.py:185-198` (SHA-256:
`8a346fd3df63d6bbae15786eb6953e38b00e835a7cbff092601d0b109c192a7a`), the
Python twin of PORT-2026-001's source, read as a behaviour reference only; and
`slugify` at `core/wren/src/wren/memory/markdown.py:32-37`, because Donat
writes no knowledge file at run time.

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
