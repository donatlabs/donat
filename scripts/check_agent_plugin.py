#!/usr/bin/env python3
"""The builder plugin is a valid Agent Plugin, and its manifests agree.

    check_agent_plugin.py [--plugin plugins/donat] [--repo <repo-root>]
    check_agent_plugin.py --self-test

`plugins/donat` is packaged in the Agent Plugins 1.0.0 format
(https://agent-plugins.org/specification), beside the client-native manifests
that clients not yet reading that format still need. A client that reads the
portable format rejects a whole plugin over one manifest error, and skips any
skill whose `SKILL.md` front matter breaks the Agent Skills specification
(https://agentskills.io/specification) — silently, from the author's side. So
this check holds, mechanically:

1. **The schemas are the published ones.** The JSON Schemas in
   `scripts/vendor/agent-plugins/<version>/` are compared with the SHA-256
   recorded here before they are used: an edit to a vendored schema would
   quietly change what "valid" means.
2. **`plugin.json` at the plugin root validates** against the schema its own
   `$schema` names. The schema is closed, so an unknown top-level field is a
   failure here even though a client only reports it.
3. **Every skill under `skills/` is one a client will load.** Each immediate
   child directory has a `SKILL.md` that is a regular file inside the plugin,
   whose front matter carries only the fields the Agent Skills specification
   allows, with a `name` that follows its rules and matches the directory, a
   `description` of 1 to 1024 characters, and `metadata` mapping strings to
   strings. A directory without a `SKILL.md` is reported: no client sees it.
4. **Every skill directory a client-native manifest names exists** inside the
   plugin and is the portable `skills/`, so no client gets a skill another
   does not.
5. **`mcp.json`, when present, validates** against the MCP schema of the same
   Agent Plugins version, and against the rules JSON Schema cannot express:
   an absolute https URL (http only on loopback) without user information or
   a fragment, no header named twice, a `command` that is one bare name or a
   `./` path inside the plugin, and a `cwd` that stays inside it.
6. **Every manifest declares the same name and version** — the portable
   `plugin.json`, `.claude-plugin/plugin.json`, `.codex-plugin/plugin.json`,
   `gemini-extension.json`, and the marketplace entry whose `source` is this
   plugin. They are read by different clients and drift independently;
   a client that compares versions and not content keeps the stale copy.
7. **No symlink under the plugin root resolves outside it** (spec §4.1).

The front matter is read by a strict reader of the YAML subset the skills
use — `key: value` lines, quoted or plain scalars, and one level of nested
`metadata` — and anything else is reported rather than guessed at. Where
PyYAML is installed, its reading must agree.

Exits non-zero naming every problem.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import sys
import tempfile
from pathlib import Path
from urllib.parse import urlsplit

REPO = Path(__file__).resolve().parent.parent
VENDOR = REPO / "scripts" / "vendor" / "agent-plugins"

# The bytes of every vendored file, as published upstream. A new spec release
# is a new entry and a new directory; a published identifier is never
# reassigned to different contents (spec §10.1), so an entry never changes.
VENDORED_SHA256 = {
    "1.0.0/plugin.schema.json": "0a4aad95ce337878ad38802ebf0daa3fde76abe3f65400c86bcbb1ec0b3ab883",
    "1.0.0/mcp.schema.json": "6539175bfcdf43085855183e86da40ea94b166547a72b47ae9a0a390516d3acb",
    "LICENSE": "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30",
}

SCHEMA_ID = re.compile(r"^https://agent-plugins\.org/schemas/(?P<version>[0-9]+\.[0-9]+\.[0-9]+)/(?P<kind>plugin|mcp)\.schema\.json$")

# Agent Skills specification, front matter.
SKILL_FIELDS = {"name", "description", "license", "compatibility", "metadata", "allowed-tools"}
SKILL_NAME = re.compile(r"^(?!.*--)[a-z0-9](?:[a-z0-9-]*[a-z0-9])?$")

# The client-native manifests kept beside the portable one, and the field of
# each that names skill directories.
NATIVE_MANIFESTS = [".claude-plugin/plugin.json", ".codex-plugin/plugin.json", "gemini-extension.json"]
MARKETPLACES = [".claude-plugin/marketplace.json", ".agents/plugins/marketplace.json"]


# --------------------------------------------------------------------------
# JSON Schema: the keywords the vendored schemas use, and nothing else. An
# unknown keyword is an error, so a future schema that needs more fails here
# instead of passing everything.
# --------------------------------------------------------------------------

ANNOTATIONS = {"$schema", "$id", "title", "description", "$defs"}
KEYWORDS = {
    "type", "properties", "required", "additionalProperties", "const", "enum",
    "minLength", "maxLength", "pattern", "items", "$ref", "oneOf", "not",
    "propertyNames",
}


class SchemaUnsupported(Exception):
    pass


def _type_ok(value: object, name: str) -> bool:
    if name == "object":
        return isinstance(value, dict)
    if name == "array":
        return isinstance(value, list)
    if name == "string":
        return isinstance(value, str)
    if name == "boolean":
        return isinstance(value, bool)
    if name == "integer":
        return isinstance(value, int) and not isinstance(value, bool)
    if name == "number":
        return isinstance(value, (int, float)) and not isinstance(value, bool)
    if name == "null":
        return value is None
    raise SchemaUnsupported(f"type {name!r}")


def schema_errors(value: object, schema: dict, root: dict, where: str = "") -> list[str]:
    unknown = set(schema) - ANNOTATIONS - KEYWORDS
    if unknown:
        raise SchemaUnsupported(", ".join(sorted(unknown)))
    at = where or "(root)"
    errors: list[str] = []
    if "$ref" in schema:
        ref = schema["$ref"]
        if not ref.startswith("#/"):
            raise SchemaUnsupported(f"$ref {ref!r}")
        target: object = root
        for part in ref[2:].split("/"):
            target = target[part]  # type: ignore[index]
        errors.extend(schema_errors(value, target, root, where))  # type: ignore[arg-type]
    if "type" in schema and not _type_ok(value, schema["type"]):
        return errors + [f"{at}: must be of type {schema['type']}"]
    if "const" in schema and value != schema["const"]:
        errors.append(f"{at}: must be {json.dumps(schema['const'])}")
    if "enum" in schema and value not in schema["enum"]:
        errors.append(f"{at}: must be one of {json.dumps(schema['enum'])}")
    if isinstance(value, str):
        if "minLength" in schema and len(value) < schema["minLength"]:
            errors.append(f"{at}: shorter than {schema['minLength']} character(s)")
        if "maxLength" in schema and len(value) > schema["maxLength"]:
            errors.append(f"{at}: longer than {schema['maxLength']} characters")
        if "pattern" in schema and not re.search(schema["pattern"], value):
            errors.append(f"{at}: {value!r} does not match {schema['pattern']}")
    if isinstance(value, list) and "items" in schema:
        for i, item in enumerate(value):
            errors.extend(schema_errors(item, schema["items"], root, f"{where}[{i}]"))
    if isinstance(value, dict):
        props = schema.get("properties", {})
        for key in schema.get("required", []):
            if key not in value:
                errors.append(f"{at}: required field {key!r} is missing")
        for key, item in value.items():
            path = f"{where}.{key}" if where else key
            if "propertyNames" in schema:
                errors.extend(schema_errors(key, schema["propertyNames"], root, f"{path} (name)"))
            if key in props:
                errors.extend(schema_errors(item, props[key], root, path))
            elif schema.get("additionalProperties") is False:
                errors.append(f"{at}: field {key!r} is not allowed")
            elif isinstance(schema.get("additionalProperties"), dict):
                errors.extend(schema_errors(item, schema["additionalProperties"], root, path))
    if "not" in schema and not schema_errors(value, schema["not"], root, where):
        errors.append(f"{at}: must not match {json.dumps(schema['not'])}")
    if "oneOf" in schema:
        results = [schema_errors(value, s, root, where) for s in schema["oneOf"]]
        matched = sum(1 for r in results if not r)
        if matched != 1:
            closest = min(results, key=len) if matched == 0 else []
            detail = "; ".join(closest) if closest else f"matches {matched} variants"
            errors.append(f"{at}: must match exactly one variant ({detail})")
    return errors


def validate_with_schema(value: object, schema: dict, label: str) -> list[str]:
    try:
        errors = [f"{label}: {e}" for e in schema_errors(value, schema, schema)]
    except SchemaUnsupported as e:
        return [f"{label}: the vendored schema uses a keyword this check does not implement ({e}); extend check_agent_plugin.py"]
    try:  # A second opinion where the reference implementation is installed.
        import jsonschema  # type: ignore[import-not-found]

        reference = sorted(jsonschema.Draft202012Validator(schema).iter_errors(value), key=str)
        if bool(reference) != bool(errors):
            errors.append(f"{label}: this check and jsonschema disagree ({len(errors)} vs {len(reference)} error(s)); fix check_agent_plugin.py")
    except ImportError:
        pass
    return errors


# --------------------------------------------------------------------------
# SKILL.md front matter.
# --------------------------------------------------------------------------

PLAIN_FORBIDDEN_START = tuple("[]{}>|&*!%@`#,?\"'")


def _scalar(raw: str, where: str) -> str | list[str]:
    raw = raw.strip()
    # A one-line flow list of plain items is read, so that a list where the
    # specification wants a string is reported as that, not as unreadable.
    if raw.startswith("[") and raw.endswith("]") and not re.search(r"[\[\]{}\"']", raw[1:-1]):
        inner = raw[1:-1].strip()
        return [_scalar(item, where) for item in inner.split(",")] if inner else []  # type: ignore[misc]
    if raw.startswith('"'):
        if len(raw) < 2 or not raw.endswith('"'):
            raise ValueError(f"{where}: unterminated double-quoted value")
        try:
            return json.loads(raw)
        except json.JSONDecodeError as e:
            raise ValueError(f"{where}: double-quoted value this check cannot read ({e.msg})") from e
    if raw.startswith("'"):
        if len(raw) < 2 or not raw.endswith("'"):
            raise ValueError(f"{where}: unterminated single-quoted value")
        inner = raw[1:-1]
        if re.search(r"(?<!')'(?!')", inner):
            raise ValueError(f"{where}: single quote inside a single-quoted value must be doubled")
        return inner.replace("''", "'")
    if raw == "" or raw.startswith(PLAIN_FORBIDDEN_START) or raw.startswith(("- ", "-\t")):
        raise ValueError(
            f"{where}: value {raw!r} is not a plain scalar (a list, block scalar, or empty value); "
            "write it as a plain or quoted string"
        )
    if ": " in raw or " #" in raw or raw.endswith(":"):
        raise ValueError(f"{where}: plain value {raw!r} contains ': ' or ' #'; quote it")
    return raw


def parse_front_matter(text: str) -> dict:
    lines = text.split("\n")
    if not lines or lines[0].rstrip("\r") != "---":
        raise ValueError("does not start with a '---' front matter line")
    try:
        end = next(i for i in range(1, len(lines)) if lines[i].rstrip("\r") == "---")
    except StopIteration:
        raise ValueError("front matter is not closed by a '---' line") from None
    data: dict = {}
    current: dict | None = None
    for number, line in enumerate(lines[1:end], start=2):
        line = line.rstrip("\r")
        where = f"line {number}"
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if line.startswith((" ", "\t")):
            if current is None or not line.startswith("  ") or line.startswith("   "):
                raise ValueError(f"{where}: indentation this check does not read (only two-space keys under a mapping)")
            key, sep, rest = line[2:].partition(":")
            if not sep or not key or (rest and not rest.startswith(" ")):
                raise ValueError(f"{where}: expected '  key: value'")
            if key in current:
                raise ValueError(f"{where}: key {key!r} repeated")
            current[key] = _scalar(rest, where)
            continue
        key, sep, rest = line.partition(":")
        if not sep or not key or key != key.strip() or (rest and not rest.startswith(" ")):
            raise ValueError(f"{where}: expected 'key: value'")
        if key in data:
            raise ValueError(f"{where}: key {key!r} repeated")
        if rest.strip() == "":
            current = data[key] = {}
        else:
            current = None
            data[key] = _scalar(rest, where)
    try:  # A second opinion where PyYAML is installed.
        import yaml  # type: ignore[import-untyped]

        reference = yaml.safe_load("\n".join(lines[1:end]))
        if reference != data:
            raise ValueError(f"PyYAML reads this front matter differently: {reference!r}")
    except ImportError:
        pass
    return data


def skill_errors(skill_dir: Path, rel: str) -> list[str]:
    try:
        data = parse_front_matter((skill_dir / "SKILL.md").read_text(encoding="utf-8"))
    except (ValueError, UnicodeDecodeError) as e:
        return [f"{rel}/SKILL.md: {e}"]
    errors: list[str] = []
    extra = sorted(set(data) - SKILL_FIELDS)
    if extra:
        errors.append(
            f"{rel}/SKILL.md: front matter field(s) {', '.join(extra)} are not in the Agent Skills specification; "
            "a conforming client skips this skill (put client-only data under 'metadata')"
        )
    name = data.get("name")
    if not isinstance(name, str) or not name:
        errors.append(f"{rel}/SKILL.md: 'name' is required")
    else:
        if len(name) > 64 or not SKILL_NAME.match(name):
            errors.append(f"{rel}/SKILL.md: name {name!r} must be 1-64 of a-z, 0-9 and single hyphens, not at either end")
        if name != skill_dir.name:
            errors.append(f"{rel}/SKILL.md: name {name!r} must match its directory {skill_dir.name!r}")
    description = data.get("description")
    if not isinstance(description, str) or not description.strip():
        errors.append(f"{rel}/SKILL.md: 'description' is required and non-empty")
    elif len(description) > 1024:
        errors.append(f"{rel}/SKILL.md: description is {len(description)} characters; the limit is 1024")
    if "compatibility" in data:
        c = data["compatibility"]
        if not isinstance(c, str) or not 1 <= len(c) <= 500:
            errors.append(f"{rel}/SKILL.md: 'compatibility' must be 1-500 characters")
    for field in ("license", "allowed-tools"):
        if field in data and not isinstance(data[field], str):
            errors.append(f"{rel}/SKILL.md: {field!r} must be a string (allowed-tools is space-separated)")
    if "metadata" in data:
        m = data["metadata"]
        if not isinstance(m, dict) or not all(isinstance(k, str) and isinstance(v, str) for k, v in m.items()):
            errors.append(f"{rel}/SKILL.md: 'metadata' must map strings to strings")
    return errors


# --------------------------------------------------------------------------
# The plugin.
# --------------------------------------------------------------------------


def _inside(path: Path, root: Path) -> bool:
    try:
        path.resolve().relative_to(root.resolve())
        return True
    except ValueError:
        return False


def _load_json(path: Path, label: str, errors: list[str]) -> object | None:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as e:
        errors.append(f"{label}: not readable JSON ({e})")
        return None


def vendored_errors(vendor: Path) -> list[str]:
    errors = []
    for rel, expected in VENDORED_SHA256.items():
        path = vendor / rel
        if not path.is_file():
            errors.append(f"{path}: vendored file is missing")
            continue
        got = hashlib.sha256(path.read_bytes()).hexdigest()
        if got != expected:
            errors.append(f"{path}: SHA-256 {got} is not the published {expected}; vendored files are never edited")
    return errors


def _schema_for(schema_id: object, kind: str, vendor: Path, label: str, errors: list[str]) -> tuple[str, dict] | None:
    m = SCHEMA_ID.match(schema_id) if isinstance(schema_id, str) else None
    if m is None or m["kind"] != kind:
        errors.append(f"{label}: '$schema' must be https://agent-plugins.org/schemas/<version>/{kind}.schema.json, got {schema_id!r}")
        return None
    version = m["version"]
    if f"{version}/{kind}.schema.json" not in VENDORED_SHA256:
        errors.append(f"{label}: Agent Plugins {version} has no vendored schema here; vendor it before targeting it")
        return None
    return version, json.loads((vendor / version / f"{kind}.schema.json").read_text(encoding="utf-8"))


def _is_loopback(host: str) -> bool:
    if host == "localhost":
        return True
    import ipaddress

    try:
        return ipaddress.ip_address(host.strip("[]")).is_loopback
    except ValueError:
        return False


def mcp_errors(plugin: Path, version: str, vendor: Path) -> list[str]:
    path = plugin / "mcp.json"
    label = "mcp.json"
    errors: list[str] = []
    if not path.is_file():
        return [f"{label}: present but not a regular file"]
    doc = _load_json(path, label, errors)
    if doc is None:
        return errors
    if not isinstance(doc, dict):
        return [f"{label}: must be a JSON object"]
    selected = _schema_for(doc.get("$schema"), "mcp", vendor, label, errors)
    if selected is None:
        return errors
    if selected[0] != version:
        return [f"{label}: targets Agent Plugins {selected[0]} but plugin.json targets {version}; clients disable MCP for the plugin"]
    errors.extend(validate_with_schema(doc, selected[1], label))
    servers = doc.get("mcpServers") if isinstance(doc.get("mcpServers"), dict) else {}
    for name, server in servers.items():
        if not isinstance(server, dict):
            continue
        at = f"{label}: server {name!r}"
        if server.get("type") in ("streamable-http", "sse") and isinstance(server.get("url"), str):
            url = urlsplit(server["url"])
            if url.scheme not in ("http", "https") or not url.hostname:
                errors.append(f"{at}: url must be an absolute http(s) URL")
            elif url.scheme == "http" and not _is_loopback(url.hostname):
                errors.append(f"{at}: a non-loopback url must use https")
            if url.username is not None or url.password is not None or "@" in url.netloc:
                errors.append(f"{at}: url must not carry user information")
            if url.fragment or server["url"].endswith("#"):
                errors.append(f"{at}: url must not carry a fragment")
            if "${" in server["url"]:
                errors.append(f"{at}: url is never expanded by a client, so a placeholder in it is sent literally")
        headers = server.get("headers")
        if isinstance(headers, dict):
            lowered = [h.lower() for h in headers]
            if len(set(lowered)) != len(lowered):
                errors.append(f"{at}: a header is named twice under different casing")
        if server.get("type") == "stdio":
            command = server.get("command")
            if isinstance(command, str):
                if command.startswith("./"):
                    if not _inside(plugin / command, plugin):
                        errors.append(f"{at}: command resolves outside the plugin")
                elif "/" in command or "\\" in command or " " in command:
                    errors.append(f"{at}: command must be one bare executable name or a './' path, not {command!r}")
            cwd = server.get("cwd")
            if isinstance(cwd, str):
                if cwd.startswith("./") or cwd == "${PLUGIN_ROOT}" or cwd.startswith("${PLUGIN_ROOT}/"):
                    rel = cwd.replace("${PLUGIN_ROOT}", ".", 1)
                    if not _inside(plugin / rel, plugin):
                        errors.append(f"{at}: cwd resolves outside the plugin")
                elif (cwd == "${PLUGIN_DATA}" or cwd.startswith("${PLUGIN_DATA}/")) and ".." in Path(cwd).parts:
                    errors.append(f"{at}: cwd escapes the plugin data directory")
    return errors


def _skill_paths(value: object) -> list[str]:
    if isinstance(value, str):
        return [value]
    if isinstance(value, list):
        return [v for v in value if isinstance(v, str)]
    return []


def check_plugin(plugin: Path, repo: Path, vendor: Path = VENDOR) -> list[str]:
    errors = vendored_errors(vendor)
    if errors:
        return errors
    manifest_path = plugin / "plugin.json"
    if not manifest_path.is_file() or not _inside(manifest_path, plugin):
        return [f"{plugin}/plugin.json: the Agent Plugins manifest must be a regular file at the plugin root"]
    manifest = _load_json(manifest_path, "plugin.json", errors)
    if manifest is None:
        return errors
    if not isinstance(manifest, dict):
        return ["plugin.json: must be a JSON object"]
    selected = _schema_for(manifest.get("$schema"), "plugin", vendor, "plugin.json", errors)
    if selected is None:
        return errors
    version, schema = selected
    errors.extend(validate_with_schema(manifest, schema, "plugin.json"))

    # Skills: the fixed location, one level deep (spec §6.1, §7.1).
    skills = plugin / "skills"
    if skills.exists() or skills.is_symlink():
        if not skills.is_dir() or not _inside(skills, plugin):
            errors.append("skills: present but not a directory inside the plugin")
        else:
            for child in sorted(skills.iterdir()):
                rel = f"skills/{child.name}"
                if not child.is_dir():
                    continue
                skill_md = child / "SKILL.md"
                if not skill_md.is_file():
                    errors.append(f"{rel}: has no SKILL.md, so no client loads it")
                elif not _inside(skill_md, plugin):
                    errors.append(f"{rel}/SKILL.md: resolves outside the plugin")
                else:
                    errors.extend(skill_errors(child, rel))

    # The client-native manifests: same identity, and only the portable skills.
    identity = (manifest.get("name"), manifest.get("version"))
    if identity[1] is None:
        errors.append("plugin.json: 'version' is required here, so the manifests can be compared")
    for rel in NATIVE_MANIFESTS:
        path = plugin / rel
        if not path.exists():
            continue
        native = _load_json(path, rel, errors)
        if not isinstance(native, dict):
            continue
        for field, expected in zip(("name", "version"), identity):
            if native.get(field) != expected:
                errors.append(f"{rel}: {field} {native.get(field)!r} differs from plugin.json {expected!r}")
        for skill_path in _skill_paths(native.get("skills")):
            target = plugin / skill_path
            if not target.is_dir() or not _inside(target, plugin):
                errors.append(f"{rel}: skills path {skill_path!r} is not a directory inside the plugin")
            elif target.resolve() != skills.resolve():
                errors.append(f"{rel}: skills path {skill_path!r} is not skills/, so Agent Plugins clients do not see those skills")
    marketplace_entries = 0
    for rel in MARKETPLACES:
        path = repo / rel
        if not path.is_file():
            continue
        market = _load_json(path, rel, errors)
        entries = market.get("plugins", []) if isinstance(market, dict) else []
        for entry in entries:
            source = entry.get("source") if isinstance(entry, dict) else None
            if isinstance(source, dict):
                source = source.get("path")
            if not isinstance(source, str) or (repo / source).resolve() != plugin.resolve():
                continue
            marketplace_entries += 1
            for field, expected in zip(("name", "version"), identity):
                if field in entry and entry[field] != expected:
                    errors.append(f"{rel}: entry {field} {entry[field]!r} differs from plugin.json {expected!r}")

    if (plugin / "mcp.json").exists() or (plugin / "mcp.json").is_symlink():
        errors.extend(mcp_errors(plugin, version, vendor))

    for dirpath, dirnames, filenames in os.walk(plugin):
        for name in dirnames + filenames:
            path = Path(dirpath) / name
            if path.is_symlink() and not _inside(path, plugin):
                errors.append(f"{path.relative_to(plugin)}: symlink resolves outside the plugin")
    return errors


# --------------------------------------------------------------------------
# Self-test.
# --------------------------------------------------------------------------

GOOD_MANIFEST = {
    "$schema": "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json",
    "name": "donat",
    "version": "1.2.3",
}
GOOD_SKILL = "---\nname: {name}\ndescription: Use when testing.\n---\n\nBody.\n"


def _build(root: Path, files: dict[str, object]) -> tuple[Path, Path]:
    plugin = root / "plugins" / "donat"
    plugin.mkdir(parents=True)
    for rel, body in files.items():
        path = root / rel[1:] if rel.startswith("/") else plugin / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        if body is None:
            path.mkdir(exist_ok=True)
        elif isinstance(body, str):
            path.write_text(body, encoding="utf-8")
        else:
            path.write_text(json.dumps(body), encoding="utf-8")
    return plugin, root


def self_test() -> int:
    def with_(**changes: object) -> dict:
        return {**GOOD_MANIFEST, **changes}

    def without(field: str) -> dict:
        return {k: v for k, v in GOOD_MANIFEST.items() if k != field}

    skill = {"skills/greet/SKILL.md": GOOD_SKILL.format(name="greet")}
    mcp_id = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json"

    def mcp(server: dict, schema_id: str = mcp_id) -> dict:
        return {"plugin.json": GOOD_MANIFEST, **skill, "mcp.json": {"$schema": schema_id, "mcpServers": {"s": server}}}

    cases: list[tuple[str, dict[str, object], int]] = [
        ("valid plugin", {"plugin.json": GOOD_MANIFEST, **skill}, 0),
        ("no manifest", dict(skill), 1),
        ("unknown top-level field", {"plugin.json": with_(skills="./skills/"), **skill}, 1),
        ("name with uppercase", {"plugin.json": with_(name="Donat"), **skill}, 1),
        ("name with double hyphen", {"plugin.json": with_(name="a--b"), **skill}, 1),
        ("author with an extra field", {"plugin.json": with_(author={"name": "x", "org": "y"}), **skill}, 1),
        ("keywords not strings", {"plugin.json": with_(keywords=[1]), **skill}, 1),
        ("no $schema", {"plugin.json": without("$schema"), **skill}, 1),
        ("a version not vendored", {"plugin.json": with_(**{"$schema": "https://agent-plugins.org/schemas/9.0.0/plugin.schema.json"}), **skill}, 1),
        ("no version", {"plugin.json": without("version"), **skill}, 1),
        ("extensions keyed to an object", {"plugin.json": with_(extensions={"com.example.client": {"x": True}}), **skill}, 0),
        ("extension value not an object", {"plugin.json": with_(extensions={"com.example.client": True}), **skill}, 1),
        ("skill directory without SKILL.md", {"plugin.json": GOOD_MANIFEST, **skill, "skills/empty": None}, 1),
        ("skill with a client-only field", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": "---\nname: greet\ndescription: d\nargument-hint: <x>\n---\n"}, 1),
        ("client-only data under metadata", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": '---\nname: greet\ndescription: d\nallowed-tools: Read Grep\nmetadata:\n  argument-hint: "[x] <y>"\n---\n'}, 0),
        ("skill name differs from directory", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": GOOD_SKILL.format(name="hello")}, 1),
        ("skill name invalid", {"plugin.json": GOOD_MANIFEST, "skills/Greet/SKILL.md": GOOD_SKILL.format(name="Greet")}, 1),
        ("description too long", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": f"---\nname: greet\ndescription: {'x' * 1025}\n---\n"}, 1),
        ("no description", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": "---\nname: greet\n---\n"}, 1),
        ("allowed-tools as a list", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": "---\nname: greet\ndescription: d\nallowed-tools: [Read, Grep]\n---\n"}, 1),
        ("no front matter", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": "# greet\n"}, 1),
        ("plain value with ': '", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": "---\nname: greet\ndescription: a: b\n---\n"}, 1),
        ("quoted value with ': '", {"plugin.json": GOOD_MANIFEST, "skills/greet/SKILL.md": '---\nname: greet\ndescription: "a: b"\n---\n'}, 0),
        ("claude manifest version differs", {"plugin.json": GOOD_MANIFEST, **skill, ".claude-plugin/plugin.json": {"name": "donat", "version": "1.2.2"}}, 1),
        ("codex manifest agrees and points at skills/", {"plugin.json": GOOD_MANIFEST, **skill, ".codex-plugin/plugin.json": {"name": "donat", "version": "1.2.3", "skills": "./skills/"}}, 0),
        ("codex skills path missing", {"plugin.json": GOOD_MANIFEST, **skill, ".codex-plugin/plugin.json": {"name": "donat", "version": "1.2.3", "skills": "./gone/"}}, 1),
        ("claude skills path elsewhere", {"plugin.json": GOOD_MANIFEST, **skill, "extra/x/SKILL.md": GOOD_SKILL.format(name="x"), ".claude-plugin/plugin.json": {"name": "donat", "version": "1.2.3", "skills": ["./extra/"]}}, 1),
        ("gemini manifest name differs", {"plugin.json": GOOD_MANIFEST, **skill, "gemini-extension.json": {"name": "other", "version": "1.2.3"}}, 1),
        ("marketplace entry version differs", {"plugin.json": GOOD_MANIFEST, **skill, "/.claude-plugin/marketplace.json": {"plugins": [{"name": "donat", "version": "1.0.0", "source": "./plugins/donat"}]}}, 1),
        ("marketplace entry for another plugin", {"plugin.json": GOOD_MANIFEST, **skill, "/.claude-plugin/marketplace.json": {"plugins": [{"name": "x", "version": "0.1.0", "source": "./plugins/x"}]}}, 0),
        ("mcp https server", mcp({"type": "streamable-http", "url": "https://example.com/mcp"}), 0),
        ("mcp loopback http server", mcp({"type": "streamable-http", "url": "http://127.0.0.1:8080/mcp"}), 0),
        ("mcp non-loopback http", mcp({"type": "streamable-http", "url": "http://example.com/mcp"}), 1),
        ("mcp url placeholder", mcp({"type": "streamable-http", "url": "https://${DONAT_HOST}/mcp"}), 1),
        ("mcp url with user information", mcp({"type": "sse", "url": "https://u:p@example.com/sse"}), 1),
        ("mcp header twice", mcp({"type": "streamable-http", "url": "https://example.com/mcp", "headers": {"X-A": "1", "x-a": "2"}}), 1),
        ("mcp unknown server field", mcp({"type": "streamable-http", "url": "https://example.com/mcp", "oauth": {}}), 1),
        ("mcp stdio command with a path", mcp({"type": "stdio", "command": "bin/server"}), 1),
        ("mcp stdio command escaping", mcp({"type": "stdio", "command": "./../server"}), 1),
        ("mcp stdio reserved env", mcp({"type": "stdio", "command": "node", "env": {"PLUGIN_ROOT": "x"}}), 1),
        ("mcp stdio bad cwd", mcp({"type": "stdio", "command": "node", "cwd": "data"}), 1),
        ("mcp version mismatch", mcp({"type": "stdio", "command": "node"}, "https://agent-plugins.org/schemas/9.0.0/mcp.schema.json"), 1),
    ]
    failed = 0
    for name, files, expected in cases:
        with tempfile.TemporaryDirectory() as tmp:
            plugin, root = _build(Path(tmp), files)
            got = check_plugin(plugin, root)
        if len(got) != expected:
            failed += 1
            print(f"self-test FAILED: {name}: expected {expected} problem(s), got {len(got)}: {got}")

    # Filesystem cases the table cannot express.
    extra = 0
    with tempfile.TemporaryDirectory() as tmp:
        plugin, root = _build(Path(tmp), {"plugin.json": GOOD_MANIFEST, **skill})
        (root / "outside").mkdir()
        (plugin / "skills" / "linked").symlink_to(root / "outside")
        got = check_plugin(plugin, root)
        extra += 1
        # The link has no SKILL.md, and it leaves the plugin.
        if len(got) != 2:
            failed += 1
            print(f"self-test FAILED: symlink out of the plugin: expected 2 problem(s), got {len(got)}: {got}")
    with tempfile.TemporaryDirectory() as tmp:
        plugin, root = _build(Path(tmp), {"plugin.json": GOOD_MANIFEST, **skill})
        vendor = Path(tmp) / "vendor"
        shutil.copytree(VENDOR, vendor)
        path = vendor / "1.0.0" / "plugin.schema.json"
        path.write_text(path.read_text(encoding="utf-8").replace('"additionalProperties": false', '"additionalProperties": true'), encoding="utf-8")
        got = check_plugin(plugin, root, vendor)
        extra += 1
        if len(got) != 1:
            failed += 1
            print(f"self-test FAILED: edited vendored schema: expected 1 problem, got {len(got)}: {got}")
    if failed:
        return 1
    print(f"self-test ok ({len(cases) + extra} cases)")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--plugin", default="plugins/donat", help="plugin root, relative to --repo")
    parser.add_argument("--repo", default=str(REPO))
    args = parser.parse_args(argv[1:])
    if args.self_test:
        return self_test()
    repo = Path(args.repo)
    plugin = repo / args.plugin
    problems = check_plugin(plugin, repo)
    for problem in problems:
        print(problem)
    if problems:
        print(f"\n{len(problems)} problem(s)")
        return 1
    skills = sorted(p.name for p in (plugin / "skills").iterdir() if (p / "SKILL.md").is_file())
    print(f"agent plugin ok: {args.plugin} (Agent Plugins plugin.json, {len(skills)} skills, manifests agree)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
