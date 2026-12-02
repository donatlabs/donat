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

# Metadata in the operator's image, declaring a second source to migrate.
EXTRA_SOURCE_BASE = [
    "--set", "metadata.source=image",
    "--set", "metadata.sources[0]=default",
    "--set", "metadata.sources[1]=billing",
]

# A release served from a bundle: the digest and the URL that go with it.
BUNDLE = [
    "--set", "metadata.source=bundle",
    "--set", "metadata.path=/etc/donat/bundle/metadata",
    "--set", "metadata.bundle.url=https://b.example/r1.tgz",
    "--set", "metadata.bundle.digest=sha256:" + "0" * 64,
]
# (arguments, words the failure message must contain)
REFUSALS: list[tuple[list[str], str]] = [
    # Configuration kept in the database (spec 022): the database is the
    # metadata, the first release names an editor, the Job creates it.
    (["--set", "configuration.fromDatabase=true"], "needs configuration.firstEditor"),
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--set", "metadata.source=image"], "image is not read by the migration Job"),
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--set", "migrations.enabled=false"], "needs migrations.enabled"),
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--set", "validate.where=initContainer"], "validates the current release in the migration Job"),
    (["--set", "env.DONAT_AUTH_SESSION_KEY=x"], "looks like a credential"),
    (["--set", "env.DONAT_DATABASE_URL=postgresql://x"], "looks like a credential"),
    (["--set", "env.DONAT_GRAPHQL_JWT_SECRET=x"], "looks like a credential"),
    (["--set", "env.DONAT_PORT=9090"], "is set by the chart"),
    (["--set", "env.DONAT_METADATA_DIR=/x"], "is set by the chart"),
    (["--set", "env.DONAT_METRICS_PORT=9090"], "is set by the chart"),
    # The metrics are never served beside the API.
    (["--set", "metrics.enabled=true", "--set", "metrics.port=8080"], "'not' failed"),
    # The OTLP push is configured through `otlp`, and refused where the
    # engine would refuse it: not http(s), or a path the engine adds itself.
    (["--set", "env.DONAT_OTLP_ENDPOINT=http://c:4318"], "is set by the chart"),
    (["--set", "env.DONAT_OTLP_HEADERS=a=b"], "is set by the chart"),
    (["--set", "env.DONAT_OTLP_PROPAGATE=false"], "is set by the chart"),
    # Propagation is true or false, as the engine reads it, and nothing else.
    (["--set", "otlp.endpoint=http://c:4318", "--set-string", "otlp.propagate=maybe"], "propagate"),
    (["--set", "otlp.endpoint=grpc://otel-collector:4317"], "otlp.endpoint must be an http:// or https:// address"),
    (["--set", "otlp.endpoint=http://otel-collector:4318/v1/traces"], "without a path"),
    (["--set", "otlp.headersSecret.name=otlp"], "otlp.headersSecret is set but otlp.endpoint is empty"),
    (["--set", "otlp.endpoint=http://c:4318", "--set", "otlp.intervalSeconds=0"], "intervalSeconds"),
    # Secret references read again: an interval of seconds, 1 or more, as the
    # engine refuses anything else (ADR operations/014); set by its own value.
    (["--set", "secrets.refreshSeconds=0"], "refreshSeconds"),
    (["--set-string", "secrets.refreshSeconds=5m"], "refreshSeconds"),
    (["--set", "env.DONAT_SECRETS_REFRESH_SECONDS=60"], "is set by the chart"),
    # A blank endpoint is off, so headers beside it are read by nobody.
    (["--set-string", "otlp.endpoint=  ", "--set", "otlp.headersSecret.name=otlp"],
     "otlp.headersSecret is set but otlp.endpoint is empty"),
    (["--set", "livenessProbe.httpGet.path=/readyz"], "livenessProbe points at /readyz"),
    (["--set", "readinessProbe.httpGet.path=/healthz"], "readinessProbe must be an httpGet on /readyz"),
    (
        ["--set", "readinessProbe.httpGet=null", "--set", "readinessProbe.tcpSocket.port=http"],
        "readinessProbe must be an httpGet on /readyz",
    ),
    (["--set", "shutdown.terminationGracePeriodSeconds=20"], "must exceed readinessDelaySeconds + graceSeconds"),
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
    # A bundle is pinned by digest, told where it is exactly once, and read
    # only from the directory it is unpacked into.
    (["--set", "metadata.source=bundle", "--set", "metadata.path=/etc/donat/bundle/metadata",
      "--set", "metadata.bundle.url=https://b.example/r1.tgz"], "metadata.bundle.digest must be sha256"),
    (["--set", "metadata.source=bundle", "--set", "metadata.path=/etc/donat/bundle/metadata",
      "--set", "metadata.bundle.url=https://b.example/r1.tgz", "--set", "metadata.bundle.digest=latest"],
     "metadata.bundle.digest must be sha256"),
    ([*BUNDLE, "--set", "metadata.bundle.urlSecretKeyRef.name=release", "--set", "metadata.bundle.urlSecretKeyRef.key=url"],
     "two answers to one question"),
    ([*BUNDLE, "--set", "metadata.bundle.url="], "neither metadata.bundle.url nor"),
    ([*BUNDLE, "--set", "metadata.path=/etc/donat/metadata"], "must be under /etc/donat/bundle/"),
    ([*BUNDLE, "--set", "metadata.path=/etc/donat/bundle/../../etc"], "must not climb out"),
    # A presigned URL is a credential: never a value in the release.
    ([*BUNDLE, "--set-string", "metadata.bundle.url=https://b.example/r1.tgz?X-Amz-Signature=abc"], "presigned URL is a credential"),
    ([*BUNDLE, "--set", "migrations.application.source=bundle"], "migrations.application.path must be under /etc/donat/bundle/"),
    (["--set", "migrations.application.source=bundle", "--set", "migrations.application.path=/etc/donat/bundle/migrations"],
     "the migrations travel in the metadata bundle"),
    (["--set", "validate.where=sometimes"], "validate"),
    (["--set", "ingress.enabled=true"], "ingress.enabled needs at least one entry"),
    # A second source's schema: the engine finds its database in the metadata,
    # the Job applies it, and a source migrated but never validated would pass
    # the gate unchecked.
    (["--set", "migrations.extraSources[0].name=billing"], "migrations.extraSources needs metadata"),
    (
        [*EXTRA_SOURCE_BASE, "--set", "migrations.enabled=false", "--set", "validate.where=none",
         "--set", "migrations.extraSources[0].name=billing"],
        "migrations.enabled turns off",
    ),
    ([*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].path=/x"], "migrations.extraSources[0] has no name"),
    (
        [*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=bill'ing"],
        "is not a source name",
    ),
    (
        [*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=billing",
         "--set", "migrations.extraSources[1].name=billing"],
        "names billing twice",
    ),
    (
        [*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=billing",
         "--set", "migrations.extraSources[0].path=migrations/billing"],
        "must be an absolute directory",
    ),
    # A line break would end the Job's script block and start YAML of its own.
    (
        [*EXTRA_SOURCE_BASE, "--set-json", 'migrations.extraSources=[{"name":"billing","path":"/x\\nkind: y"}]'],
        "must be an absolute directory",
    ),
    (
        [*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=ledger"],
        "which metadata.sources does not list",
    ),
    (
        [*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=billing",
         "--set", "migrations.extraSources[0].paths=/x"],
        "paths",
    ),
]

# (arguments, text the rendered output must contain)
RENDERS: list[tuple[list[str], str]] = [
    # Kept in the database: the engine reads its current release, the Job
    # creates the first one, and an applier runs beside the engine.
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--show-only", "templates/deployment.yaml"],
     "name: DONAT_CONFIG_SOURCE\n              value: database"),
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--show-only", "templates/migrations-job.yaml"],
     "donat config init --editor 'owner'"),
    # Seeded from metadata, once: imported only while no release is current,
    # and the engine is never also pointed at the directory.
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--set", "metadata.source=configMap", "--set", "metadata.files.version\\.yaml=version: 3",
      "--show-only", "templates/migrations-job.yaml"],
     "donat config import --first-only --metadata-dir"),
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--show-only", "templates/applier.yaml"],
     "args:\n            - apply"),
    # What the engine counts is on its own port, and only when asked for.
    (["--set", "metrics.enabled=true"], "name: DONAT_METRICS_PORT"),
    (["--set", "metrics.enabled=true", "--set", "metrics.serviceMonitor.enabled=true"], "kind: ServiceMonitor"),
    # The OTLP push, in the engine and in the validate step alike; its headers
    # from a Secret, never from values.
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--show-only", "templates/deployment.yaml"],
     'name: DONAT_OTLP_ENDPOINT\n              value: "http://otel-collector:4318"'),
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--show-only", "templates/migrations-job.yaml"],
     "name: DONAT_OTLP_ENDPOINT"),
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--set", "otlp.headersSecret.name=otlp",
      "--show-only", "templates/deployment.yaml"],
     'name: DONAT_OTLP_HEADERS\n              valueFrom:\n                secretKeyRef:\n                  name: "otlp"\n                  key: "headers"'),
    # Trace context goes on to the callees by default; false switches it off,
    # and `default` must not turn an explicit false back on.
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--show-only", "templates/deployment.yaml"],
     'name: DONAT_OTLP_PROPAGATE\n              value: "true"'),
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--set", "otlp.propagate=false",
      "--show-only", "templates/deployment.yaml"],
     'name: DONAT_OTLP_PROPAGATE\n              value: "false"'),
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--set", "otlp.propagate=null",
      "--show-only", "templates/deployment.yaml"],
     'name: DONAT_OTLP_PROPAGATE\n              value: "true"'),
    # The engine reads a scheme in any case; so does the chart.
    (["--set", "otlp.endpoint=HTTP://otel-collector:4318", "--show-only", "templates/deployment.yaml"],
     'value: "HTTP://otel-collector:4318"'),
    # Headers removed with null are no headers, not a template error.
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--set", "otlp.headersSecret=null",
      "--show-only", "templates/deployment.yaml"], "name: DONAT_OTLP_ENDPOINT"),
    # Secret references read again, in the engine and in the validate step.
    (["--set", "secrets.refreshSeconds=300", "--show-only", "templates/deployment.yaml"],
     'name: DONAT_SECRETS_REFRESH_SECONDS\n              value: "300"'),
    (["--set", "secrets.refreshSeconds=300", "--show-only", "templates/migrations-job.yaml"],
     "name: DONAT_SECRETS_REFRESH_SECONDS"),
    # The drain finishes before SIGKILL: delay + grace + 10, which with the
    # engine's own defaults (5 + 15) is Kubernetes' default 30.
    ([], "terminationGracePeriodSeconds: 30"),
    (["--show-only", "templates/deployment.yaml"], 'name: DONAT_SHUTDOWN_GRACE_SECONDS\n              value: "15"'),
    # A second source gets the engine's schema and its own, in its database.
    ([*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=billing",
      "--set", "migrations.extraSources[0].path=/etc/donat/migrations-billing",
      "--show-only", "templates/migrations-job.yaml"],
     "donat migrate --schema-only --metadata-dir '/etc/donat/metadata' --source 'billing' "
     "--migrations-dir '/etc/donat/migrations-billing'"),
    ([*EXTRA_SOURCE_BASE, "--set", "migrations.extraSources[0].name=billing",
      "--show-only", "templates/migrations-job.yaml"],
     "donat migrate --schema-only --metadata-dir '/etc/donat/metadata' --source 'billing' "
     "--migrations-dir '/usr/share/donat/migrations'"),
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
    # A bundle: fetched and verified by an init container in the Deployment
    # and in the Job, read from the emptyDir it is unpacked into, never from
    # a ConfigMap.
    ([*BUNDLE, "--show-only", "templates/deployment.yaml"],
     'sha256sum -c -'),
    # Links are refused before anything is unpacked.
    ([*BUNDLE, "--show-only", "templates/deployment.yaml"], "grep -q '^[lhbcp]'"),
    # The policy covers the migration Job's pods too: no component in the selector.
    (["--set", "networkPolicy.enabled=true", "--show-only", "templates/networkpolicy.yaml"],
     "      app.kubernetes.io/instance: donat\n  policyTypes"),
    ([*BUNDLE, "--show-only", "templates/deployment.yaml"],
     'mountPath: /etc/donat/bundle\n              readOnly: true'),
    ([*BUNDLE, "--show-only", "templates/migrations-job.yaml"], "- name: bundle"),
    ([*BUNDLE, "--set", "migrations.application.source=bundle",
      "--set", "migrations.application.path=/etc/donat/bundle/migrations",
      "--show-only", "templates/migrations-job.yaml"],
     "donat migrate --migrations-dir '/etc/donat/bundle/migrations'"),
    # A presigned URL is a credential: from a Secret, never a value in the pod spec.
    (["--set", "metadata.source=bundle", "--set", "metadata.path=/etc/donat/bundle/metadata",
      "--set", "metadata.bundle.digest=sha256:" + "0" * 64,
      "--set", "metadata.bundle.urlSecretKeyRef.name=release", "--set", "metadata.bundle.urlSecretKeyRef.key=url",
      "--show-only", "templates/deployment.yaml"],
     'secretKeyRef:\n                  name: "release"\n                  key: "url"'),
    # A namespace isolated by policy: default deny, what is listed, DNS, the
    # Internet less private ranges.
    (["--set", "networkPolicy.enabled=true", "--show-only", "templates/networkpolicy.yaml"], "kind: NetworkPolicy"),
    (["--set", "networkPolicy.enabled=true", "--show-only", "templates/networkpolicy.yaml"], "cidr: 0.0.0.0/0"),
    (["--set", "networkPolicy.enabled=true", "--show-only", "templates/networkpolicy.yaml"], "- 10.0.0.0/8"),
    (["--set", "networkPolicy.enabled=true", "--set", "networkPolicy.egress.internet.except[0]=100.64.0.0/10",
      "--show-only", "templates/networkpolicy.yaml"], "- 100.64.0.0/10"),
    (["--set", "resourceQuota.enabled=true", "--set", "resourceQuota.hard.pods=4",
      "--show-only", "templates/resourcequota.yaml"], 'pods: 4'),
    (["--set", "limitRange.enabled=true", "--set-json", 'limitRange.limits=[{{"type":"Container","default":{{"cpu":"500m"}}}}]',
      "--show-only", "templates/limitrange.yaml"], "kind: LimitRange"),
    # A Service named `donat` gives every pod in its namespace `DONAT_PORT=
    # tcp://…` and friends, which the engine reads as its own settings: no
    # pod the chart makes takes service links.
    (["--show-only", "templates/deployment.yaml"], "enableServiceLinks: false"),
    (["--show-only", "templates/migrations-job.yaml"], "enableServiceLinks: false"),
    (["--show-only", "templates/tests/test-readyz.yaml"], "enableServiceLinks: false"),
]
# Text a render must NOT contain.
ABSENT: list[tuple[list[str], str]] = [
    # Kept in the database and seeded from metadata: the engine is never
    # also given the directory (it would refuse both), and no applier
    # without it.
    (["--set", "configuration.fromDatabase=true", "--set", "configuration.firstEditor=owner",
      "--set", "metadata.source=configMap", "--set", "metadata.files.version\\.yaml=version: 3",
      "--show-only", "templates/deployment.yaml"], "DONAT_METADATA_DIR"),
    ([], "component: applier"),
    # No policy, quota or limit range unless asked for: a self-hosted network is its own.
    ([], "kind: NetworkPolicy"),
    ([], "kind: ResourceQuota"),
    ([], "kind: LimitRange"),
    # A bundle is not a ConfigMap, and its URL is not in the pod spec when it came from a Secret.
    ([*BUNDLE], "kind: ConfigMap"),
    # Off unless asked for: no metrics port by default.
    ([], "DONAT_METRICS_PORT"),
    # And no push.
    ([], "DONAT_OTLP_"),
    # References are read at start-up only unless asked otherwise.
    ([], "DONAT_SECRETS_REFRESH_SECONDS"),
    # A blank endpoint is off: none of the OTLP variables, so the engine does
    # not refuse to boot on a service name without a collector.
    (["--set-string", "otlp.endpoint=  "], "DONAT_OTLP_"),
    (["--set", "otlp.endpoint=http://otel-collector:4318", "--set", "otlp.headersSecret=null"],
     "DONAT_OTLP_HEADERS"),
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
