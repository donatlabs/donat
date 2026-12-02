#!/usr/bin/env python3
"""Every compose stand that serves the engine checks first, as the engine would.

A compose deployment changes by recreating the engine container. If the new
metadata is wrong, the new engine refuses to start — and the old one is
already gone. The Helm chart runs `donat validate` in a pre-upgrade Job, so a
failure stops the release while the old pods keep serving; a compose stand
gets the same only when the engine waits on a one-shot `validate` that sees
exactly what the engine will see.

For every docker-compose file in the repository that runs the engine (a
service of the donat image with no command, or `serve`), this checks:

* the engine `depends_on` a service running `validate`, with
  `condition: service_completed_successfully`;
* that service mounts every volume the engine mounts at the same path — the
  metadata it checks is the metadata the engine will read;
* that service's environment has every variable the engine's has, except the
  few that only say how to listen (`DONAT_PORT`, …) — `validate` resolves the
  credentials and session settings `serve` would, and checks nothing it is not
  given.

Usage:
    check_compose_gate.py [<compose file>...]    default: every stand in the repository
    check_compose_gate.py --self-test
"""

from __future__ import annotations

from pathlib import Path
import sys
import tempfile

import yaml

ROOT = Path(__file__).resolve().parent.parent
STANDS = [
    "docker-compose.yml",
    "examples/petshop/docker-compose.yml",
    "examples/petshop-mcp/docker-compose.yml",
    "examples/petshop-rest/docker-compose.yml",
]
# What says how the engine listens or what it serves, not what it would
# refuse: `validate` has no use for them.
LISTENING_ONLY = {"DONAT_PORT", "DONAT_METADATA_DIR", "DONAT_UI_DIR", "DONAT_GRAPHQL_ENABLED_APIS"}


def _command(service: dict) -> list[str]:
    command = service.get("command")
    if command is None:
        return []
    if isinstance(command, str):
        return command.split()
    return [str(part) for part in command]


def _is_donat(service: dict) -> bool:
    image = str(service.get("image") or "")
    return "donat" in image


def _environment(service: dict) -> dict[str, str]:
    env = service.get("environment") or {}
    if isinstance(env, list):
        return dict(item.split("=", 1) if "=" in item else (item, "") for item in env)
    return {str(k): str(v) for k, v in env.items()}


def _volumes(service: dict) -> set[str]:
    out = set()
    for volume in service.get("volumes") or []:
        if isinstance(volume, str):
            parts = volume.split(":")
            out.add(":".join(parts[:2]))
        else:
            out.add(f"{volume.get('source')}:{volume.get('target')}")
    return out


def problems(path: Path) -> list[str]:
    data = yaml.safe_load(path.read_text())
    services = data.get("services") or {}
    found = []
    engines = [
        name
        for name, service in services.items()
        if _is_donat(service) and not service.get("entrypoint") and _command(service)[:1] in ([], ["serve"])
    ]
    for name in engines:
        engine = services[name]
        depends = engine.get("depends_on") or {}
        if isinstance(depends, list):
            depends = {d: {} for d in depends}
        gates = [
            dep
            for dep, how in depends.items()
            if _command(services.get(dep, {}))[:1] == ["validate"]
            and (how or {}).get("condition") == "service_completed_successfully"
        ]
        if not gates:
            found.append(
                f"{path}: `{name}` serves the engine but waits on no `validate` one-shot "
                "(depends_on: {<service running validate>: {condition: service_completed_successfully}})"
            )
            continue
        gate = services[gates[0]]
        missing_volumes = _volumes(engine) - _volumes(gate)
        if missing_volumes:
            found.append(
                f"{path}: `{gates[0]}` does not mount what `{name}` serves: {', '.join(sorted(missing_volumes))}"
            )
        engine_env, gate_env = _environment(engine), _environment(gate)
        missing_env = sorted(k for k in engine_env if k not in gate_env and k not in LISTENING_ONLY)
        if missing_env:
            found.append(
                f"{path}: `{gates[0]}` is not given what `{name}` is, so it cannot refuse what serve would: "
                + ", ".join(missing_env)
            )
        differing = sorted(
            k for k in engine_env if k in gate_env and k not in LISTENING_ONLY and engine_env[k] != gate_env[k]
        )
        if differing:
            found.append(f"{path}: `{gates[0]}` and `{name}` disagree on {', '.join(differing)}")
    return found


def self_test() -> int:
    failures: list[str] = []
    good = """
x-env: &env
  DONAT_DATABASE_URL: postgresql://db/app
  DONAT_AUTH_SESSION_KEY: k
services:
  check:
    image: donat:local
    command: ["validate", "--metadata-dir", "/metadata"]
    environment: *env
    volumes: ["./metadata:/metadata:ro"]
  engine:
    image: donat:local
    depends_on:
      check: { condition: service_completed_successfully }
    environment:
      <<: *env
      DONAT_PORT: "8080"
    volumes: ["./metadata:/metadata:ro"]
"""
    cases = {
        "good": (good, 0),
        "no gate": (good.replace("      check: { condition: service_completed_successfully }\n", "      {}\n").replace("depends_on:\n      {}", "depends_on: {}"), 1),
        "started, not finished": (good.replace("service_completed_successfully", "service_started"), 1),
        "other metadata": (good.replace('volumes: ["./metadata:/metadata:ro"]\n  engine', 'volumes: ["./old:/metadata:ro"]\n  engine'), 1),
        "less environment": (good.replace("    environment: *env\n", "    environment: { DONAT_DATABASE_URL: postgresql://db/app }\n"), 1),
        "other value": (good.replace("    environment: *env\n", "    environment: { DONAT_DATABASE_URL: postgresql://db/app, DONAT_AUTH_SESSION_KEY: other }\n"), 1),
    }
    with tempfile.TemporaryDirectory() as tmp:
        for label, (text, expected) in cases.items():
            path = Path(tmp) / f"{label.replace(' ', '-')}.yml"
            path.write_text(text)
            got = problems(path)
            if len(got) != expected:
                failures.append(f"{label}: expected {expected} problem(s), got {got}")
        # An embedding program's stand (no engine service) is held to nothing.
        path = Path(tmp) / "embedded.yml"
        path.write_text("services:\n  app:\n    build: .\n")
        if problems(path):
            failures.append("a stand without the engine was held to the gate")
    if failures:
        for line in failures:
            print(f"self-test FAILED: {line}", file=sys.stderr)
        return 1
    print("self-test ok")
    return 0


def main(argv: list[str]) -> int:
    if argv == ["--self-test"]:
        return self_test()
    paths = [Path(p) for p in argv] or [ROOT / p for p in STANDS]
    found = [p for path in paths for p in problems(path)]
    for line in found:
        print(line, file=sys.stderr)
    if not found:
        print(f"compose gate ok: {len(paths)} stand(s) check before they serve")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
