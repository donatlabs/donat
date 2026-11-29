# Third-party notices

The donat engine is distributed under Apache-2.0. It also embeds material that
is not covered by that license and not covered by the license of the crate that
renders it. Everything embedded in the binary, and every source-level port, is
recorded here.

Compiled Rust dependencies whose license is permissive and whose source is not
copied are recorded by their manifest entry and by
`knowledgebase/declarative-saas/reference-porting-register.md`; this file lists
the material whose license obliges us to reproduce it.

## Embedded fonts

`crates/connectors/assets/fonts` holds the only fonts the PDF renderer can see.
They are compiled into the binary with `include_bytes!`, and system font
discovery is disabled — that is what makes two renders of one invoice
byte-identical regardless of the base image (spec 019 §3). A font is not
covered by its renderer's license, so embedding these is a separate decision
with its own notice.

| File | Family | Version | SHA-256 |
| --- | --- | --- | --- |
| `LiberationSans-Regular.ttf` | Liberation Sans (Regular) | 2.1.5 | `4659bc0c58c5028dd488ec928d41d9265db43d9b669fc14ca8b0832daca7b144` |
| `LiberationSans-Bold.ttf` | Liberation Sans (Bold) | 2.1.5 | `3973aa5054fb467dd5627245d3dc82e37bf16fe075756156a570455871351582` |
| `LiberationSans-Italic.ttf` | Liberation Sans (Italic) | 2.1.5 | `830c5fa600505fb4c1a271b4271c53c44bae43f492b2a240d0e98a3a7a380121` |
| `LiberationSans-BoldItalic.ttf` | Liberation Sans (Bold Italic) | 2.1.5 | `c80fa7f2ffa0e01d4d8dcd6a6d1e43eda665222d1b4db597dde1174c456006cf` |
| `LiberationMono-Regular.ttf` | Liberation Mono (Regular) | 2.1.5 | `395fa5ab8d40c8eba390ced528744ea75a7f69aabf3e68b6f925ca0e39a27370` |
| `LiberationMono-Bold.ttf` | Liberation Mono (Bold) | 2.1.5 | `626655e94dd82f3f42549daf995c921b0915fa8ab1f4b839559e8892ea41d240` |
| `LiberationMono-Italic.ttf` | Liberation Mono (Italic) | 2.1.5 | `a71b2c25c89da05cf0e7c4dbba8d473fdead0b181ae56165217747d2c1f39215` |
| `LiberationMono-BoldItalic.ttf` | Liberation Mono (Bold Italic) | 2.1.5 | `15eb161953e3ecc7fc05a3fec8a59e0f4e0a54a4e375736adf8e98d65981f813` |

**Liberation Fonts 2.1.5**, from
<https://github.com/liberationfonts/liberation-fonts> (release
`2.1.5`, as packaged by Debian `fonts-liberation` 1:2.1.5-3).

- Digitized data copyright (c) 2010 Google Corporation with Reserved Font Name
  Arimo, Tinos and Cousine.
- Copyright (c) 2012 Red Hat, Inc. with Reserved Font Name Liberation.
- License: SIL Open Font License, Version 1.1. Full text below.
- Register entry: `LIBERATION-FONTS-2.1.5` in
  `knowledgebase/declarative-saas/reference-porting-register.md`.

No glyph, table, or source file of these fonts was modified: the `.ttf` files
are the upstream release bytes, and their SHA-256 above is the check.

### SIL Open Font License, Version 1.1

```
-----------------------------------------------------------
SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
-----------------------------------------------------------

PREAMBLE
The goals of the Open Font License (OFL) are to stimulate worldwide
development of collaborative font projects, to support the font creation
efforts of academic and linguistic communities, and to provide a free and
open framework in which fonts may be shared and improved in partnership
with others.

The OFL allows the licensed fonts to be used, studied, modified and
redistributed freely as long as they are not sold by themselves. The
fonts, including any derivative works, can be bundled, embedded,
redistributed and/or sold with any software provided that any reserved
names are not used by derivative works. The fonts and derivatives,
however, cannot be released under any other type of license. The
requirement for fonts to remain under this license does not apply
to any document created using the fonts or their derivatives.

DEFINITIONS
"Font Software" refers to the set of files released by the Copyright
Holder(s) under this license and clearly marked as such. This may
include source files, build scripts and documentation.

"Reserved Font Name" refers to any names specified as such after the
copyright statement(s).

"Original Version" refers to the collection of Font Software components as
distributed by the Copyright Holder(s).

"Modified Version" refers to any derivative made by adding to, deleting,
or substituting -- in part or in whole -- any of the components of the
Original Version, by changing formats or by porting the Font Software to a
new environment.

"Author" refers to any designer, engineer, programmer, technical
writer or other person who contributed to the Font Software.

PERMISSION & CONDITIONS
Permission is hereby granted, free of charge, to any person obtaining
a copy of the Font Software, to use, study, copy, merge, embed, modify,
redistribute, and sell modified and unmodified copies of the Font
Software, subject to the following conditions:

1) Neither the Font Software nor any of its individual components,
in Original or Modified Versions, may be sold by itself.

2) Original or Modified Versions of the Font Software may be bundled,
redistributed and/or sold with any software, provided that each copy
contains the above copyright notice and this license. These can be
included either as stand-alone text files, human-readable headers or
in the appropriate machine-readable metadata fields within text or
binary files as long as those fields can be easily viewed by the user.

3) No Modified Version of the Font Software may use the Reserved Font
Name(s) unless explicit written permission is granted by the corresponding
Copyright Holder. This restriction only applies to the primary font name as
presented to the users.

4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
Software shall not be used to promote, endorse or advertise any
Modified Version, except to acknowledge the contribution(s) of the
Copyright Holder(s) and the Author(s) or with their explicit written
permission.

5) The Font Software, modified or unmodified, in part or in whole,
must be distributed entirely under this license, and must not be
distributed under any other license. The requirement for fonts to
remain under this license does not apply to any document created
using the Font Software.

TERMINATION
This license becomes null and void if any of the above conditions are
not met.

DISCLAIMER
THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
OTHER DEALINGS IN THE FONT SOFTWARE.
```

## Vendored schemas

These are not compiled into the binary. They are copied verbatim so a check in
CI can validate against them without fetching anything.

| Path | Upstream | Version | License | SHA-256 |
| --- | --- | --- | --- | --- |
| `scripts/vendor/agent-plugins/1.0.0/plugin.schema.json` | [agentplugins/agent-plugins-spec](https://github.com/agentplugins/agent-plugins-spec) `schemas/1.0.0/plugin.schema.json`, commit `6395e8906b30e2f333b792bfaa981d790993d56f` (identical to <https://agent-plugins.org/schemas/1.0.0/plugin.schema.json>) | Agent Plugins 1.0.0 | Apache-2.0 | `0a4aad95ce337878ad38802ebf0daa3fde76abe3f65400c86bcbb1ec0b3ab883` |
| `scripts/vendor/agent-plugins/1.0.0/mcp.schema.json` | the same repository and commit, `schemas/1.0.0/mcp.schema.json` | Agent Plugins 1.0.0 | Apache-2.0 | `6539175bfcdf43085855183e86da40ea94b166547a72b47ae9a0a390516d3acb` |

- Copyright: Agent Plugins contributors. The upstream `LICENSE.md` puts
  schemas, source code and scripts under the Apache License, Version 2.0, and
  specification text under CC BY 4.0. Only the schemas were copied. No
  specification text was copied; it is linked.
- License: Apache License, Version 2.0. The upstream copy of the text is
  `scripts/vendor/agent-plugins/LICENSE`, the same text as this repository's
  `LICENSE`. The upstream repository ships no `NOTICE` file.
- The files are unmodified. `scripts/check_agent_plugin.py` checks the SHA-256
  above before it uses them. Source and hashes are also in
  `scripts/vendor/agent-plugins/SOURCE`. Register entry:
  `AGENT-PLUGINS-SCHEMAS-1.0.0` in
  `knowledgebase/declarative-saas/reference-porting-register.md`.

## Source-level ports

### WrenAI (Apache-2.0)

Parts of `crates/metadata/src/knowledge.rs`, `crates/metadata/src/cubes.rs`,
`crates/schema/src/metrics.rs`, `crates/server/src/mcp/metrics.rs`, of
`crates/server/src/mcp/context/` (`mod.rs`, `search.rs`, `schema_text.rs`,
`tools.rs`, `cubes.rs`, `memory.rs`) and of `crates/server/src/memory_cli.rs`
are Rust translations of functions from WrenAI
(<https://github.com/Canner/WrenAI>, commit
`7ec42c34e26ae883d7a8dbed8423a936463b592d`), which is licensed under the
Apache License, Version 2.0. The engine-owned context tools that the `context:`
section of `mcp.yaml` publishes, `store_query` among them, and the metric
tools that its `metrics:` section publishes, take their names, arguments and
result keys from the same project's MCP server
(`core/wren/src/wren/mcp_server.py`), and the text the `initialize` result
carries follows the order of that file's workflow prompt. The commands that
list, forget and dump what `store_query` recorded (`donat memory`) follow the
same project's memory commands, and the file writer of the dump is a
translation of its.

- Copyright 2024 Canner, Inc.
- License: Apache License, Version 2.0 — the same text as this repository's
  `LICENSE`. The upstream repository ships no `NOTICE` file.
- What was taken, from which files and lines, each file's SHA-256, and what
  was changed: register entries `WRENAI-CONTEXT`, `WRENAI-CONTEXT-TOOLS`,
  `WRENAI-STORE-QUERY`, `WRENAI-STORE-SOURCE`, `WRENAI-METRICS`,
  `WRENAI-METRICS-SQL` and `PORT-2026-001` … `PORT-2026-020` in
  `knowledgebase/declarative-saas/reference-porting-register.md`. A record
  there marked "planned, not landed" names code that is not in this repository
  yet.
- These files were modified: every ported function was translated from
  Python or Rust into this engine's Rust, renamed, retyped to donat's
  metadata, and changed as the register records. Each Rust file that holds
  translated code says so in one line near its top.


### LiteLLM (MIT)

Parts of `crates/server/src/auth/password.rs`, `crates/server/src/auth/device.rs`
and of the login in `crates/server/src/auth/mod.rs` are Rust translations of functions from
LiteLLM (<https://github.com/BerriAI/litellm>, commit
`6d8c2e009e512c0932b6577f0fa4dcbaff4528be`), whose code outside its `enterprise/` directory is licensed
under the MIT License. Nothing under `enterprise/` was read. The engine's own
login follows the same project's sign-in behaviour, recorded as a behaviour
reference only.

Parts of `crates/server/src/journal/queue.rs` — the call journal's queue
budget, its drop of the oldest rows over budget, and the cutting of one flush
into bounded statements — are Rust translations of functions from the same
commit, from files outside `litellm/enterprise/`. The shape of the journal
table, its timed flush and its retention follow the same project's spend logs
as behaviour, with no code translated; what was taken and what was only read
is register entry `LITELLM-SPEND-LOGS`.

The request metrics in `crates/server/src/telemetry.rs` — the split between
every request and the failed ones, the end-to-end latency histogram and its
bucket bounds — follow the same commit's Prometheus integration, from files
outside `litellm/enterprise/`; register entry `PORT-2026-032`.

Reading a credential from HashiCorp Vault in `crates/server/src/secrets.rs` —
the KV v2 URL layout, the namespace header and the AppRole login — follows the
same commit's Vault secret manager, from a file outside `litellm/enterprise/`;
register entry `PORT-2026-033`.

The MCP gateway in `crates/server/src/mcp/gateway.rs` follows the same
commit's MCP gateway as behaviour only — a pinned tool catalog, the fault
classes and their wording — with no code translated; register entry
`LITELLM-MCP-GATEWAY`.

- Copyright (c) 2023 Berri AI
- License: MIT —

  Permission is hereby granted, free of charge, to any person obtaining a copy
  of this software and associated documentation files (the "Software"), to deal
  in the Software without restriction, including without limitation the rights
  to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
  copies of the Software, and to permit persons to whom the Software is
  furnished to do so, subject to the following conditions:

  The above copyright notice and this permission notice shall be included in all
  copies or substantial portions of the Software.

  THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
  IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
  FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
  AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
  LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
  OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
  SOFTWARE.
- What was taken, from which files and lines, each file's SHA-256, and what
  was changed: register entries `LITELLM-SSO`, `LITELLM-AUTH`,
  `LITELLM-SPEND-LOGS`, `PORT-2026-021`, `PORT-2026-022`, `PORT-2026-030`,
  `PORT-2026-031` and `PORT-2026-032` (the request metrics) in
  `knowledgebase/declarative-saas/reference-porting-register.md`.

The Helm chart in `deploy/helm/donat`, the Terraform module in
`deploy/terraform/donat` (its `versions.tf`, the example's `versions.tf` and
`providers.tf`, and the layout of its plan-only test) and the workflow
`.github/workflows/deploy.yml` are adapted from LiteLLM
(<https://github.com/BerriAI/litellm>, commit
`6d8c2e009e512c0932b6577f0fa4dcbaff4528be`): its Helm chart
`litellm/deploy/helm/litellm/`, its Terraform modules
`litellm/deploy/terraform/litellm/` and the workflow
`.github/workflows/test-terraform-modules.yml`. Everything under
`litellm/enterprise/` in that repository is under a commercial license; it was
not read and nothing from it is used. The chart carries a copy of this notice
in `deploy/helm/donat/THIRD_PARTY_NOTICES.md`, so that a packaged chart has it.

- Copyright (c) 2023 Berri AI; the MIT License text is above.
- What was taken, from which files, each file's SHA-256, and what was
  changed: register entries `LITELLM-HELM` and `PORT-2026-023` …
  `PORT-2026-029` in
  `knowledgebase/declarative-saas/reference-porting-register.md`.
- These files were modified: the chart was cut down to one Deployment and
  rewritten around donat's own behaviour (its `serve`, `migrate` and
  `validate` commands, `/readyz` and `/healthz`, the two-phase stop, Secrets
  by reference only). The model configuration, master key, admin UI, cache,
  metrics and autoscaler integrations were not carried over. Each adapted file
  says so in one line near its top.
