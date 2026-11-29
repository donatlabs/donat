#!/usr/bin/env python3
"""The Helm chart renders, and still refuses what it is meant to refuse.

    check_helm_chart.py [--chart deploy/helm/donat] [--helm helm] [--kubeconform kubeconform]

1. `helm lint` with the default values and with `ci/full-values.yaml`.
2. `helm template` of both, piped through `kubeconform -strict`. A missing
   kubeconform is a failure, not a pass; `--skip-kubeconform` says so out loud.
3. Every refusal below: the render must fail, and its message must contain
   the expected words. A refusal is a rule about the engine's real behaviour
   (two probes on one path defeat the drain, a credential in values ends up
   in the release record); a chart edit that quietly drops one is the
   regression this exists to catch.
4. A few renders that must succeed and contain something, for the rules that
   are about what the chart emits rather than what it refuses.

Exits non-zero naming every case that did not hold.
"""

from __future__ import annotations

import argparse
import shutil
import subprocess
import sys

# (arguments, words the failure message must contain)
REFUSALS: list[tuple[list[str], str]] = [
    (["--set", "env.DONAT_AUTH_SESSION_KEY=x"], "looks like a credential"),
    (["--set", "env.DONAT_DATABASE_URL=postgresql://x"], "looks like a credential"),
    (["--set", "env.DONAT_GRAPHQL_JWT_SECRET=x"], "looks like a credential"),
    (["--set", "env.DONAT_PORT=9090"], "is set by the chart"),
    (["--set", "env.DONAT_METADATA_DIR=/x"], "is set by the chart"),
    (["--set", "env.DONAT_METRICS_PORT=9090"], "is set by the chart"),
    # The metrics are never served beside the API.
    (["--set", "metrics.enabled=true", "--set", "metrics.port=8080"], "'not' failed"),
    (["--set", "livenessProbe.httpGet.path=/readyz"], "livenessProbe points at /readyz"),
    (["--set", "readinessProbe.httpGet.path=/healthz"], "readinessProbe must be an httpGet on /readyz"),
    (
        ["--set", "readinessProbe.httpGet=null", "--set", "readinessProbe.tcpSocket.port=http"],
        "readinessProbe must be an httpGet on /readyz",
    ),
    (["--set", "shutdown.terminationGracePeriodSeconds=30"], "must exceed readinessDelaySeconds + graceSeconds"),
    (["--set", "login.enabled=true"], "login.enabled needs the origin"),
    (
        [
            "--set", "login.enabled=true",
            "--set", "login.publicUrl=https://a.example.com",
            "--set", "ingress.enabled=true",
            "--set", "ingress.hosts[0]=b.example.com",
        ],
        "two different origins",
    ),
    # A host with no TLS entry: the scheme is unknown, and guessing http would
    # drop the session cookies' Secure flag.
    (
        ["--set", "login.enabled=true", "--set", "ingress.enabled=true", "--set", "ingress.hosts[0]=d.example.com"],
        "cannot tell which scheme",
    ),
    (
        [
            "--set", "login.enabled=true",
            "--set", "login.publicUrl=http://d.example.com",
            "--set", "ingress.enabled=true",
            "--set", "ingress.hosts[0]=d.example.com",
            "--set", "ingress.tls[0].hosts[0]=d.example.com",
            "--set", "ingress.tls[0].secretName=t",
        ],
        "login.publicUrl is http",
    ),
    (["--set", "login.enabled=true", "--set", "login.publicUrl=https://a.example.com/app"], "without a path"),
    (["--set", "metadata.source=configMap"], "neither metadata.files nor metadata.existingConfigMap"),
    (
        ["--set", "metadata.source=configMap", "--set", "metadata.files.extends\\.yaml=x"],
        "extends.yaml",
    ),
    (["--set", "metadata.source=image", "--set", "migrations.enabled=false"], "migrations.enabled turns off"),
    (["--set", "podLabels.app\\.kubernetes\\.io/component=x"], "immutable selector"),
    (["--set", "secrets.existingSecret="], "no Secret is referenced"),
    (["--set", "metadata.source=bogus"], "configMap"),
    (["--set", "validate.where=sometimes"], "validate"),
    (["--set", "ingress.enabled=true"], "ingress.enabled needs at least one entry"),
]

# (arguments, text the rendered output must contain)
RENDERS: list[tuple[list[str], str]] = [
    # What the engine counts is on its own port, and only when asked for.
    (["--set", "metrics.enabled=true"], "name: DONAT_METRICS_PORT"),
    (["--set", "metrics.enabled=true", "--set", "metrics.serviceMonitor.enabled=true"], "kind: ServiceMonitor"),
    # The drain finishes before SIGKILL: delay + grace + 10.
    ([], "terminationGracePeriodSeconds: 40"),
    ([], "path: /readyz"),
    ([], "readOnlyRootFilesystem: true"),
    # The Job never gets DONAT_METADATA_DIR, or `donat migrate` would check the
    # metadata before the schema is applied; with metadata the engine does.
    (["-f", "{chart}/ci/full-values.yaml", "--show-only", "templates/deployment.yaml"], "DONAT_METADATA_DIR"),
    (["--set", "login.enabled=true", "--set", "ingress.enabled=true",
      "--set", "ingress.hosts[0]=d.example.com", "--set", "ingress.tls[0].hosts[0]=d.example.com",
      "--set", "ingress.tls[0].secretName=t"], "https://d.example.com"),
    # TLS ended in front of the ingress: the explicit URL is the answer.
    (["--set", "login.enabled=true", "--set", "login.publicUrl=https://d.example.com",
      "--set", "ingress.enabled=true", "--set", "ingress.hosts[0]=d.example.com"], "https://d.example.com"),
    # Settings whose names only contain a credential word are settings.
    (["--set", "env.DONAT_AUTH_PASSWORD=true", "--set", "env.DONAT_AUTH_PASSWORD_MIN_LENGTH=12",
      "--set", "env.DONAT_SSO_GOOGLE_TOKEN_ENDPOINT=https://idp.example.com/token"],
     "DONAT_SSO_GOOGLE_TOKEN_ENDPOINT"),
    # Whatever a whole Secret carries, the Job clears DONAT_METADATA_DIR first.
    (["--show-only", "templates/migrations-job.yaml"], "unset DONAT_METADATA_DIR"),
    # The hook ConfigMaps are created one weight before the Job that mounts them.
    (["-f", "{chart}/ci/full-values.yaml", "--set", "migrations.hooks.helm.weight=-20",
      "--show-only", "templates/configmaps.yaml"], 'helm.sh/hook-weight: "-21"'),
    # Not a hook: the Job's name carries a hash, because its pod template is
    # immutable and a changed image must be a new Job.
    (["--set", "migrations.hooks.helm.enabled=false", "--show-only", "templates/migrations-job.yaml"],
     "name: donat-migrate-"),
]

# Text a render must NOT contain.
ABSENT: list[tuple[list[str], str]] = [
    # Off unless asked for: no metrics port by default.
    ([], "DONAT_METRICS_PORT"),
    (["-f", "{chart}/ci/full-values.yaml", "--show-only", "templates/migrations-job.yaml"],
     "- name: DONAT_METADATA_DIR"),
]


def run(cmd: list[str], stdin: str | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(cmd, input=stdin, capture_output=True, text=True, check=False)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--chart", default="deploy/helm/donat")
    parser.add_argument("--helm", default="helm")
    parser.add_argument("--kubeconform", default="kubeconform")
    parser.add_argument("--kubernetes-version", default="1.30.0")
    parser.add_argument(
        "--skip-kubeconform",
        action="store_true",
        help="run without schema validation (a missing kubeconform is otherwise a failure)",
    )
    args = parser.parse_args()

    chart, helm = args.chart, args.helm
    full = f"{chart}/ci/full-values.yaml"
    failures: list[str] = []

    for label, extra in (("default values", []), ("full values", ["-f", full])):
        lint = run([helm, "lint", chart, *extra])
        if lint.returncode != 0:
            failures.append(f"helm lint ({label}) failed:\n{lint.stdout}{lint.stderr}")
            continue
        rendered = run([helm, "template", "donat", chart, *extra])
        if rendered.returncode != 0:
            failures.append(f"helm template ({label}) failed:\n{rendered.stderr}")
            continue
        if args.skip_kubeconform:
            print(f"--skip-kubeconform: schema validation of {label} skipped")
            continue
        kubeconform = shutil.which(args.kubeconform)
        if kubeconform is None:
            failures.append(
                f"kubeconform not found ({args.kubeconform!r}): install it, or pass --skip-kubeconform"
            )
            continue
        checked = run(
            [kubeconform, "-strict", "-summary", "-kubernetes-version", args.kubernetes_version],
            stdin=rendered.stdout,
        )
        print(f"kubeconform ({label}): {checked.stdout.strip()}")
        if checked.returncode != 0:
            failures.append(f"kubeconform ({label}) failed:\n{checked.stdout}{checked.stderr}")

    for extra, words in REFUSALS:
        rendered = run([helm, "template", "donat", chart, *extra])
        if rendered.returncode == 0:
            failures.append(f"rendered, but should refuse: {' '.join(extra)}")
        elif words not in rendered.stderr:
            failures.append(
                f"refused, but not for the expected reason ({words!r}): {' '.join(extra)}\n{rendered.stderr}"
            )

    for cases, want_present in ((RENDERS, True), (ABSENT, False)):
        for extra, text in cases:
            extra = [part.format(chart=chart) for part in extra]
            rendered = run([helm, "template", "donat", chart, *extra])
            if rendered.returncode != 0:
                failures.append(f"failed to render: {' '.join(extra)}\n{rendered.stderr}")
            elif (text in rendered.stdout) != want_present:
                verb = "lacks" if want_present else "contains"
                failures.append(f"render {verb} {text!r}: {' '.join(extra) or '(defaults)'}")

    total = len(REFUSALS) + len(RENDERS) + len(ABSENT)
    if failures:
        print(f"{len(failures)} chart check(s) did not hold:\n", file=sys.stderr)
        for failure in failures:
            print(f"- {failure}\n", file=sys.stderr)
        return 1
    print(f"chart: lint and render clean; {total} refusal and render cases hold")
    return 0


if __name__ == "__main__":
    sys.exit(main())
