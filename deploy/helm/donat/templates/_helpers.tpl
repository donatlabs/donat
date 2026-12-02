{{/*
Contains adapted third-party material; see THIRD_PARTY_NOTICES.md.

Naming, labels, and the pieces every container in the chart shares: the
image, the environment, the metadata and migration volumes.
*/}}

{{- define "donat.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" -}}
{{- end -}}

{{- define "donat.fullname" -}}
{{- if .Values.fullnameOverride -}}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- $name := default .Chart.Name .Values.nameOverride -}}
{{- if contains $name .Release.Name -}}
{{- .Release.Name | trunc 63 | trimSuffix "-" -}}
{{- else -}}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{/*
`repository:tag`, or `repository:tag@digest` when image.digest is set; the
tag falls back to the chart appVersion.
*/}}
{{- define "donat.image" -}}
{{- $tag := .Values.image.tag | default .Chart.AppVersion -}}
{{- if .Values.image.digest -}}
{{- printf "%s:%s@%s" .Values.image.repository $tag .Values.image.digest -}}
{{- else -}}
{{- printf "%s:%s" .Values.image.repository $tag -}}
{{- end -}}
{{- end -}}

{{- define "donat.commonLabels" -}}
app.kubernetes.io/name: {{ include "donat.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/version: {{ (.Values.image.tag | default .Chart.AppVersion) | trunc 63 | quote }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
helm.sh/chart: {{ printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" }}
{{- end -}}

{{/*
The Deployment's selector, and the Service's. Immutable once installed.
*/}}
{{- define "donat.selectorLabels" -}}
app.kubernetes.io/name: {{ include "donat.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
app.kubernetes.io/component: engine
{{- end -}}

{{/*
Extra pod labels, refused when they collide with the selector: a duplicate
key leaves the pod template no longer matching the immutable selector, and the
apiserver's complaint does not say which value did it.
*/}}
{{- define "donat.podLabels" -}}
{{- range $key, $value := .Values.podLabels }}
{{- if has $key (list "app.kubernetes.io/name" "app.kubernetes.io/instance" "app.kubernetes.io/component") }}
{{- fail (printf "podLabels cannot set %s: it is part of the Deployment's immutable selector" $key) }}
{{- end }}
{{- end }}
{{- with .Values.podLabels }}
{{- toYaml . }}
{{- end }}
{{- end -}}

{{- define "donat.serviceAccountName" -}}
{{- if .Values.serviceAccount.create -}}
{{ default (include "donat.fullname" .) .Values.serviceAccount.name }}
{{- else -}}
{{ default "default" .Values.serviceAccount.name }}
{{- end -}}
{{- end -}}

{{/*
The migration Job is a hook, created before the chart's ordinary resources,
so a ServiceAccount the chart creates does not exist yet when it runs. It
falls back to `default` in that case unless one is named.
*/}}
{{- define "donat.migrations.serviceAccountName" -}}
{{- if .Values.migrations.serviceAccountName -}}
{{ .Values.migrations.serviceAccountName }}
{{- else if .Values.serviceAccount.create -}}
default
{{- else -}}
{{ include "donat.serviceAccountName" . }}
{{- end -}}
{{- end -}}

{{/*
Whether the migration Job runs as a hook (Helm or Argo CD) rather than as an
ordinary resource. A hook runs before the release's ConfigMaps exist, so it
mounts hook-scoped copies of them.
*/}}
{{- define "donat.migrations.hooked" -}}
{{- if and .Values.migrations.enabled (or .Values.migrations.hooks.helm.enabled .Values.migrations.hooks.argocd.enabled) -}}true{{- end -}}
{{- end -}}

{{/*
A variable name that holds a credential ends in one of these. Anchored at the
end so that `…_TOKEN_ENDPOINT` and `…_PASSWORD_MIN_LENGTH` stay settings.
The Terraform module refuses the same names.
*/}}
{{- define "donat.credentialPattern" -}}
(?i)(SECRET|PASSWORD|TOKEN|_KEY|DATABASE_URL|CREDENTIALS?)$
{{- end -}}

{{/*
The hook ConfigMaps are created one weight before the Job that mounts them.
*/}}
{{- define "donat.configMapHookWeight" -}}
{{- sub (int .Values.migrations.hooks.helm.weight) 1 -}}
{{- end -}}

{{- define "donat.hookAnnotations" -}}
{{- $root := .root -}}
{{- if $root.Values.migrations.hooks.helm.enabled }}
helm.sh/hook: pre-install,pre-upgrade
helm.sh/hook-weight: {{ .weight | quote }}
helm.sh/hook-delete-policy: {{ .deletePolicy }}
{{- end }}
{{- if $root.Values.migrations.hooks.argocd.enabled }}
argocd.argoproj.io/hook: PreSync
argocd.argoproj.io/sync-wave: {{ .weight | quote }}
argocd.argoproj.io/hook-delete-policy: BeforeHookCreation
{{- end }}
{{- end -}}

{{/*
Validation of the values that have only one right shape. Included once, from
the Deployment, so a wrong value stops the render before anything is applied.
*/}}
{{- define "donat.checks" -}}
{{- $sources := list "none" "configMap" "image" "bundle" -}}
{{- if not (has .Values.metadata.source $sources) -}}
{{- fail (printf "metadata.source must be one of none, configMap, image, bundle (got %q)" .Values.metadata.source) -}}
{{- end -}}
{{- if not (has .Values.migrations.application.source $sources) -}}
{{- fail (printf "migrations.application.source must be one of none, configMap, image, bundle (got %q)" .Values.migrations.application.source) -}}
{{- end -}}
{{- include "donat.bundleCheck" . -}}
{{- if and (eq .Values.metadata.source "configMap") (not .Values.metadata.files) (not .Values.metadata.existingConfigMap) -}}
{{- fail "metadata.source is configMap but neither metadata.files nor metadata.existingConfigMap is set" -}}
{{- end -}}
{{- if and .Values.metadata.files .Values.metadata.existingConfigMap -}}
{{- fail "metadata.files and metadata.existingConfigMap are two answers to one question; set one" -}}
{{- end -}}
{{- $app := .Values.migrations.application -}}
{{- if and (eq $app.source "configMap") (not $app.files) (not $app.existingConfigMap) -}}
{{- fail "migrations.application.source is configMap but neither migrations.application.files nor migrations.application.existingConfigMap is set" -}}
{{- end -}}
{{- if and $app.files $app.existingConfigMap -}}
{{- fail "migrations.application.files and migrations.application.existingConfigMap are two answers to one question; set one" -}}
{{- end -}}
{{- include "donat.extraSourcesCheck" . -}}
{{- if .Values.configuration.fromDatabase -}}
{{- if eq .Values.metadata.source "image" -}}
{{- fail "configuration.fromDatabase seeds the first release from metadata.source configMap or bundle, or none for an empty one; image is not read by the migration Job" -}}
{{- end -}}
{{- if not .Values.configuration.firstEditor -}}
{{- fail "configuration.fromDatabase needs configuration.firstEditor: the role the first release lets edit" -}}
{{- end -}}
{{- if not .Values.migrations.enabled -}}
{{- fail "configuration.fromDatabase needs migrations.enabled: the migration Job creates the first release" -}}
{{- end -}}
{{- if eq .Values.validate.where "initContainer" -}}
{{- fail "configuration.fromDatabase validates the current release in the migration Job; set validate.where to job, both or none (each release after it is checked by the applier)" -}}
{{- end -}}
{{- end -}}
{{- if not (has .Values.validate.where (list "job" "initContainer" "both" "none")) -}}
{{- fail (printf "validate.where must be one of job, initContainer, both, none (got %q)" .Values.validate.where) -}}
{{- end -}}
{{- if and (has .Values.validate.where (list "job" "both")) (not .Values.migrations.enabled) (ne .Values.metadata.source "none") -}}
{{- fail "validate.where runs `donat validate` in the migration Job, which migrations.enabled turns off; set validate.where to initContainer or none" -}}
{{- end -}}
{{- if not (or .Values.secrets.existingSecret .Values.secrets.extraSecrets .Values.secrets.env) -}}
{{- fail "no Secret is referenced: the engine needs at least DONAT_DATABASE_URL, from secrets.existingSecret, secrets.extraSecrets or secrets.env" -}}
{{- end -}}
{{- if and .Values.database.sslRootCert.secretName .Values.database.sslRootCert.configMapName -}}
{{- fail "database.sslRootCert names both a Secret and a ConfigMap; name one" -}}
{{- end -}}
{{- $owned := list "DONAT_PORT" "DONAT_METRICS_PORT" "DONAT_METADATA_DIR" "DONAT_SHUTDOWN_READINESS_DELAY_SECONDS" "DONAT_SHUTDOWN_GRACE_SECONDS" "DONAT_AUTH_PUBLIC_URL" "DONAT_UI_DIR" "DONAT_LOG_FORMAT" "DONAT_PG_SSL_ROOT_CERT" "DONAT_OTLP_ENDPOINT" "DONAT_OTLP_HEADERS" "DONAT_OTLP_SERVICE_NAME" "DONAT_OTLP_INTERVAL_SECONDS" "DONAT_OTLP_PROPAGATE" "DONAT_SECRETS_REFRESH_SECONDS" -}}
{{- include "donat.otlpCheck" . -}}
{{- range $name, $value := .Values.env -}}
{{- if has $name $owned -}}
{{- fail (printf "env.%s is set by the chart; use its own value instead (see values.yaml)" $name) -}}
{{- end -}}
{{- /* DONAT_AUTH_PASSWORD is a true/false switch, not a password. */ -}}
{{- if and (regexMatch (include "donat.credentialPattern" .) $name) (not (has $name (list "DONAT_AUTH_PASSWORD"))) -}}
{{- fail (printf "env.%s looks like a credential, and values are not a place for one: put it in a Secret and reference it with secrets.existingSecret or secrets.env" $name) -}}
{{- end -}}
{{- end -}}
{{- if hasKey (.Values.metadata.files | default dict) "extends.yaml" -}}
{{- fail "metadata.files has an extends.yaml: the directories it extends are outside what a ConfigMap carries, so the engine would not find them. Bake the metadata into an image (metadata.source: image)" -}}
{{- end -}}
{{- $live := (.Values.livenessProbe | default dict).httpGet | default dict -}}
{{- $ready := (.Values.readinessProbe | default dict).httpGet | default dict -}}
{{- if ne ($ready.path | default "") "/readyz" -}}
{{- fail "readinessProbe must be an httpGet on /readyz: it is the one route that turns 503 when SIGTERM arrives, while the replica still serves, so the balancer takes it out before the listener closes" -}}
{{- end -}}
{{- if eq ($live.path | default "") "/readyz" -}}
{{- fail "livenessProbe points at /readyz, which answers 503 from the moment SIGTERM arrives: the kubelet would kill the replica in the middle of its drain. Use /healthz" -}}
{{- end -}}
{{- $grace := .Values.shutdown.terminationGracePeriodSeconds -}}
{{- if not (kindIs "invalid" $grace) -}}
{{- $needed := add (int .Values.shutdown.readinessDelaySeconds) (int .Values.shutdown.graceSeconds) -}}
{{- if le (int $grace) (int $needed) -}}
{{- fail (printf "shutdown.terminationGracePeriodSeconds (%d) must exceed readinessDelaySeconds + graceSeconds (%d), or SIGKILL lands before the drain ends" (int $grace) (int $needed)) -}}
{{- end -}}
{{- end -}}
{{- $_ := include "donat.publicUrl" . -}}
{{- end -}}

{{/*
`migrations.extraSources`: each entry is one more Postgres source whose schema
the Job applies with `donat migrate --schema-only --source <name>`. The engine
finds that source's database in the metadata, so there has to be metadata,
and the Job has to run. A source the Job migrates but neither deploys Process
revisions for nor validates would pass the gate unchecked, so its name has to
be in `metadata.sources` as well.
*/}}
{{- define "donat.extraSourcesCheck" -}}
{{- $extra := .Values.migrations.extraSources | default list -}}
{{- if $extra -}}
{{- if eq .Values.metadata.source "none" -}}
{{- fail "migrations.extraSources needs metadata: the engine finds each source's database in it (metadata.source is none)" -}}
{{- end -}}
{{- if not .Values.migrations.enabled -}}
{{- fail "migrations.extraSources is applied by the migration Job, which migrations.enabled turns off" -}}
{{- end -}}
{{- $seen := dict -}}
{{- range $index, $entry := $extra -}}
{{- if not (kindIs "map" $entry) -}}
{{- fail (printf "migrations.extraSources[%d] must be a map with a name and an optional path" $index) -}}
{{- end -}}
{{- $name := $entry.name | default "" | toString -}}
{{- if not $name -}}
{{- fail (printf "migrations.extraSources[%d] has no name: name the metadata source whose database it migrates" $index) -}}
{{- end -}}
{{- if not (regexMatch "^[A-Za-z0-9_.-]+$" $name) -}}
{{- fail (printf "migrations.extraSources[%d].name %q is not a source name (letters, digits, _ . -)" $index $name) -}}
{{- end -}}
{{- if hasKey $seen $name -}}
{{- fail (printf "migrations.extraSources names %s twice" $name) -}}
{{- end -}}
{{- $_ := set $seen $name true -}}
{{- if and $entry.path (not (regexMatch "^/[^'\\n\\r]*$" (toString $entry.path))) -}}
{{- fail (printf "migrations.extraSources[%d].path must be an absolute directory in the image (got %q)" $index (toString $entry.path)) -}}
{{- end -}}
{{- if not (has $name ($.Values.metadata.sources | default list)) -}}
{{- fail (printf "migrations.extraSources names %s, which metadata.sources does not list: the Job would migrate it without deploying its Process revisions or validating it" $name) -}}
{{- end -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{/*
`otlp`: the engine refuses an endpoint that is not an http(s) origin, and one
with a path (it adds `/v1/metrics` and `/v1/traces` itself); the chart refuses
the same before a release is made. Headers without an endpoint would be read
by nobody, which the engine refuses too.
*/}}
{{- define "donat.otlpCheck" -}}
{{- $otlp := .Values.otlp | default dict -}}
{{- $endpoint := $otlp.endpoint | default "" | trim -}}
{{- $headers := ($otlp.headersSecret | default dict).name | default "" -}}
{{- if $endpoint -}}
{{- /* Case-insensitive, as the engine's URL parser reads a scheme and a host. */ -}}
{{- if not (regexMatch "(?i)^https?://" $endpoint) -}}
{{- fail (printf "otlp.endpoint must be an http:// or https:// address, as http://otel-collector:4318 (got %q)" $endpoint) -}}
{{- end -}}
{{- if not (regexMatch "(?i)^https?://[^/?#@\\s]+/?$" $endpoint) -}}
{{- fail (printf "otlp.endpoint names the collector's address without a path, user or query, as http://otel-collector:4318: the engine adds /v1/metrics and /v1/traces itself (got %q)" $endpoint) -}}
{{- end -}}
{{- else if $headers -}}
{{- fail "otlp.headersSecret is set but otlp.endpoint is empty: name the collector, or remove the headers" -}}
{{- end -}}
{{- end -}}

{{- define "donat.terminationGracePeriodSeconds" -}}
{{- $grace := .Values.shutdown.terminationGracePeriodSeconds -}}
{{- if kindIs "invalid" $grace -}}
{{- add (int .Values.shutdown.readinessDelaySeconds) (int .Values.shutdown.graceSeconds) 10 -}}
{{- else -}}
{{- int $grace -}}
{{- end -}}
{{- end -}}

{{/*
`DONAT_AUTH_PUBLIC_URL`, named once. Either `login.publicUrl`, or
`https://<host>` for the single ingress host when `ingress.tls` lists that
host. A host that is not listed there has no scheme the chart can know: TLS
may end at a load balancer in front, or nowhere. Guessing `http` would issue
sessions in the wrong name and drop the cookies' `Secure` flag without an
error, so that case needs `login.publicUrl`. An explicit URL naming another
host than the ingress, or `http` for a host the ingress serves over TLS, is
refused: whichever one won, somebody would edit the other and watch nothing
happen.
*/}}
{{- define "donat.publicUrl" -}}
{{- if .Values.login.enabled -}}
{{- $explicit := .Values.login.publicUrl | trim | trimSuffix "/" -}}
{{- $host := "" -}}
{{- $tls := false -}}
{{- if and .Values.ingress.enabled (eq (len .Values.ingress.hosts) 1) -}}
{{- $host = first .Values.ingress.hosts -}}
{{- range .Values.ingress.tls -}}
{{- if has $host (.hosts | default list) -}}{{- $tls = true -}}{{- end -}}
{{- end -}}
{{- end -}}
{{- if $explicit -}}
{{- if not (regexMatch "^https?://[^/\\s]+$" $explicit) -}}
{{- fail (printf "login.publicUrl must be an origin like https://donat.example.com, without a path (got %q)" $explicit) -}}
{{- end -}}
{{- $explicitHost := regexReplaceAll "^https?://" $explicit "" -}}
{{- if and $host (ne $explicitHost $host) -}}
{{- fail (printf "login.publicUrl (%s) and the ingress host (%s) name two different origins for one engine; drop login.publicUrl or make them agree" $explicit $host) -}}
{{- end -}}
{{- if and $tls (hasPrefix "http://" $explicit) -}}
{{- fail (printf "login.publicUrl is http, but ingress.tls serves %s over TLS: sessions would be issued in the wrong name and cookies would lose Secure" $host) -}}
{{- end -}}
{{- $explicit -}}
{{- else if and $host $tls -}}
{{- printf "https://%s" $host -}}
{{- else if $host -}}
{{- fail (printf "login.enabled cannot tell which scheme browsers use for %s: it is not listed under ingress.tls (TLS may end at a load balancer in front). Set login.publicUrl" $host) -}}
{{- else -}}
{{- fail "login.enabled needs the origin a browser uses: set login.publicUrl, or enable the ingress with exactly one host listed under ingress.tls" -}}
{{- end -}}
{{- end -}}
{{- end -}}

{{/*
The environment shared by the engine, the validate init container and the
migration Job. Invoke with (dict "root" $ "serve" true|false): only the
serving process gets the port, the metadata directory and the shutdown pair.
`DONAT_METADATA_DIR` in particular stays out of the Job, because `donat
migrate` reads it and would then check the metadata against a schema it has
not finished applying.
*/}}
{{- define "donat.env" -}}
{{- $root := .root -}}
{{- $v := $root.Values -}}
- name: DONAT_LOG_FORMAT
  value: {{ $v.logFormat | quote }}
{{- if .serve }}
- name: DONAT_PORT
  value: "8080"
{{- if $v.metrics.enabled }}
- name: DONAT_METRICS_PORT
  value: {{ $v.metrics.port | int | quote }}
{{- end }}
- name: DONAT_SHUTDOWN_READINESS_DELAY_SECONDS
  value: {{ $v.shutdown.readinessDelaySeconds | int | quote }}
- name: DONAT_SHUTDOWN_GRACE_SECONDS
  value: {{ $v.shutdown.graceSeconds | int | quote }}
{{- if and (ne $v.metadata.source "none") (not $v.configuration.fromDatabase) }}
- name: DONAT_METADATA_DIR
  value: {{ $v.metadata.path | quote }}
{{- end }}
{{- if $v.configuration.fromDatabase }}
- name: DONAT_CONFIG_SOURCE
  value: database
{{- end }}
{{- if not $v.panel.enabled }}
- name: DONAT_UI_DIR
  value: ""
{{- end }}
{{- end }}
{{- if $v.login.enabled }}
- name: DONAT_AUTH_PUBLIC_URL
  value: {{ include "donat.publicUrl" $root | quote }}
{{- end }}
{{- if or $v.database.sslRootCert.secretName $v.database.sslRootCert.configMapName }}
- name: DONAT_PG_SSL_ROOT_CERT
  value: /etc/donat/pg-ca/{{ $v.database.sslRootCert.key }}
{{- end }}
{{- /* In every container, so `validate` refuses what `serve` would. */ -}}
{{- if not (kindIs "invalid" $v.secrets.refreshSeconds) }}
- name: DONAT_SECRETS_REFRESH_SECONDS
  value: {{ $v.secrets.refreshSeconds | int | quote }}
{{- end }}
{{- /* In every container, so `validate` checks what `serve` will read. */ -}}
{{- with $v.otlp }}
{{- /* Blank is off, exactly as the engine reads an empty variable. */ -}}
{{- if trim (.endpoint | default "") }}
{{- $headersSecret := .headersSecret | default dict }}
- name: DONAT_OTLP_ENDPOINT
  value: {{ .endpoint | trim | quote }}
- name: DONAT_OTLP_SERVICE_NAME
  value: {{ .serviceName | default "donat" | quote }}
- name: DONAT_OTLP_INTERVAL_SECONDS
  value: {{ .intervalSeconds | default 30 | int | quote }}
{{- /* Not `default true`: that would turn an explicit false back on. */}}
- name: DONAT_OTLP_PROPAGATE
  value: {{ ternary "true" (toString .propagate) (kindIs "invalid" .propagate) | quote }}
{{- if $headersSecret.name }}
- name: DONAT_OTLP_HEADERS
  valueFrom:
    secretKeyRef:
      name: {{ $headersSecret.name | quote }}
      key: {{ $headersSecret.key | default "headers" | quote }}
{{- end }}
{{- end }}
{{- end }}
{{- range $name := keys $v.env | sortAlpha }}
- name: {{ $name }}
  value: {{ get $v.env $name | toString | quote }}
{{- end }}
{{- range $name := keys $v.secrets.env | sortAlpha }}
{{- $ref := get $v.secrets.env $name }}
- name: {{ $name }}
  valueFrom:
    secretKeyRef:
      name: {{ required (printf "secrets.env.%s.secretName is required" $name) $ref.secretName | quote }}
      key: {{ required (printf "secrets.env.%s.key is required" $name) $ref.key | quote }}
{{- end }}
{{- end -}}

{{- define "donat.envFrom" -}}
{{- $v := .Values -}}
{{- if or $v.secrets.existingSecret $v.secrets.extraSecrets $v.envConfigMaps }}
envFrom:
{{- range $v.envConfigMaps }}
  - configMapRef:
      name: {{ . | quote }}
{{- end }}
{{- with $v.secrets.existingSecret }}
  - secretRef:
      name: {{ . | quote }}
{{- end }}
{{- range $v.secrets.extraSecrets }}
  - secretRef:
      name: {{ . | quote }}
{{- end }}
{{- end }}
{{- end -}}

{{/*
A ConfigMap key cannot hold `/`, so each metadata file is stored under a key
derived from its path and projected back to that path by the volume.
*/}}
{{- define "donat.fileKey" -}}
{{- printf "f-%s" (sha256sum . | trunc 20) -}}
{{- end -}}

{{- define "donat.metadataConfigMapName" -}}
{{- if .Values.metadata.existingConfigMap -}}
{{- .Values.metadata.existingConfigMap -}}
{{- else -}}
{{- printf "%s-metadata" (include "donat.fullname" .) -}}
{{- end -}}
{{- end -}}

{{- define "donat.migrationsConfigMapName" -}}
{{- if .Values.migrations.application.existingConfigMap -}}
{{- .Values.migrations.application.existingConfigMap -}}
{{- else -}}
{{- printf "%s-migrations" (include "donat.fullname" .) -}}
{{- end -}}
{{- end -}}

{{/*
The metadata volume. Invoke with (dict "root" $ "hook" true|false); a hook
mounts the hook-scoped copy of a ConfigMap the chart renders.
*/}}
{{- define "donat.metadataVolume" -}}
{{- $v := .root.Values -}}
{{- if eq $v.metadata.source "bundle" }}
- name: bundle
  emptyDir:
    sizeLimit: {{ $v.metadata.bundle.sizeLimit }}
{{- else if eq $v.metadata.source "configMap" }}
- name: metadata
  configMap:
    {{- if $v.metadata.existingConfigMap }}
    name: {{ $v.metadata.existingConfigMap | quote }}
    {{- with $v.metadata.existingConfigMapItems }}
    items:
      {{- toYaml . | nindent 6 }}
    {{- end }}
    {{- else }}
    name: {{ include "donat.metadataConfigMapName" .root }}{{ if .hook }}-hook{{ end }}
    items:
      {{- range $path := keys $v.metadata.files | sortAlpha }}
      - key: {{ include "donat.fileKey" $path }}
        path: {{ $path | quote }}
      {{- end }}
    {{- end }}
{{- end }}
{{- end -}}

{{- define "donat.metadataMount" -}}
{{- if eq .Values.metadata.source "bundle" }}
- name: bundle
  mountPath: /etc/donat/bundle
  readOnly: true
{{- else if eq .Values.metadata.source "configMap" }}
- name: metadata
  mountPath: {{ .Values.metadata.path | quote }}
  readOnly: true
{{- end }}
{{- end -}}

{{/*
bundle mode: what has only one right shape. The digest is the whole point;
the URL is a plain value or a Secret key, never both; and the paths the
engine and the Job read are inside the emptyDir the archive is unpacked
into.
*/}}
{{- define "donat.bundleCheck" -}}
{{- $m := .Values.metadata -}}
{{- $app := .Values.migrations.application -}}
{{- if eq $m.source "bundle" -}}
{{- if not (regexMatch "^sha256:[0-9a-f]{64}$" $m.bundle.digest) -}}
{{- fail (printf "metadata.bundle.digest must be sha256:<64 hex> of the archive (got %q): a bundle is pinned, or it is not a release" $m.bundle.digest) -}}
{{- end -}}
{{- if and $m.bundle.url $m.bundle.urlSecretKeyRef.name -}}
{{- fail "metadata.bundle.url and metadata.bundle.urlSecretKeyRef are two answers to one question; set one" -}}
{{- end -}}
{{- if and (not $m.bundle.url) (not $m.bundle.urlSecretKeyRef.name) -}}
{{- fail "metadata.source is bundle but neither metadata.bundle.url nor metadata.bundle.urlSecretKeyRef.name says where the archive is" -}}
{{- end -}}
{{- if and $m.bundle.urlSecretKeyRef.name (not $m.bundle.urlSecretKeyRef.key) -}}
{{- fail "metadata.bundle.urlSecretKeyRef names a Secret but no key" -}}
{{- end -}}
{{- if contains "?" $m.bundle.url -}}
{{- fail "metadata.bundle.url carries a query, which is how a presigned URL looks: a presigned URL is a credential, so give it through metadata.bundle.urlSecretKeyRef, never in values" -}}
{{- end -}}
{{- if contains ".." $m.path -}}
{{- fail (printf "metadata.path must not climb out with .. (got %q)" $m.path) -}}
{{- end -}}
{{- if not (hasPrefix "/etc/donat/bundle/" $m.path) -}}
{{- fail (printf "metadata.source is bundle, so metadata.path must be under /etc/donat/bundle/ (got %q): the archive is unpacked there and nowhere else" $m.path) -}}
{{- end -}}
{{- if and (eq $app.source "bundle") (not (hasPrefix "/etc/donat/bundle/" $app.path)) -}}
{{- fail (printf "migrations.application.source is bundle, so migrations.application.path must be under /etc/donat/bundle/ (got %q)" $app.path) -}}
{{- end -}}
{{- else if eq $app.source "bundle" -}}
{{- fail "migrations.application.source is bundle but metadata.source is not: the migrations travel in the metadata bundle" -}}
{{- end -}}
{{- end -}}

{{/*
The init container that fetches the bundle, in the Deployment and in the
migration Job alike. It writes the one directory the engine reads; whatever
answers at the URL, only the archive the release names is unpacked.
*/}}
{{- define "donat.bundleInitContainer" -}}
{{- $b := .Values.metadata.bundle -}}
- name: bundle
  image: {{ $b.image | quote }}
  imagePullPolicy: IfNotPresent
  {{- with .Values.securityContext }}
  securityContext:
    {{- toYaml . | nindent 4 }}
  {{- end }}
  command: ["/bin/sh", "-ec"]
  args:
    - |
      wget -q -O /tmp/bundle.tgz "$DONAT_BUNDLE_URL"
      echo "{{ trimPrefix "sha256:" $b.digest }}  /tmp/bundle.tgz" | sha256sum -c -
      # Regular files and directories only: a symbolic or hard link would
      # let the engine read what it points at as metadata.
      if tar -tvzf /tmp/bundle.tgz | grep -q '^[lhbcp]'; then
        echo "the bundle holds a link or a special file; refused" >&2
        exit 1
      fi
      tar -xzof /tmp/bundle.tgz -C /etc/donat/bundle
      rm -f /tmp/bundle.tgz
      test -f {{ .Values.metadata.path | quote }}/version.yaml
  env:
    - name: DONAT_BUNDLE_URL
      {{- if $b.url }}
      value: {{ $b.url | quote }}
      {{- else }}
      valueFrom:
        secretKeyRef:
          name: {{ $b.urlSecretKeyRef.name | quote }}
          key: {{ $b.urlSecretKeyRef.key | quote }}
      {{- end }}
  volumeMounts:
    - name: tmp
      mountPath: /tmp
    - name: bundle
      mountPath: /etc/donat/bundle
  resources:
    {{- toYaml .Values.migrations.resources | nindent 4 }}
{{- end -}}

{{- define "donat.caVolume" -}}
{{- $ca := .Values.database.sslRootCert -}}
{{- if $ca.secretName }}
- name: pg-ca
  secret:
    secretName: {{ $ca.secretName | quote }}
    items:
      - key: {{ $ca.key | quote }}
        path: {{ $ca.key | quote }}
{{- else if $ca.configMapName }}
- name: pg-ca
  configMap:
    name: {{ $ca.configMapName | quote }}
    items:
      - key: {{ $ca.key | quote }}
        path: {{ $ca.key | quote }}
{{- end }}
{{- end -}}

{{- define "donat.caMount" -}}
{{- if or .Values.database.sslRootCert.secretName .Values.database.sslRootCert.configMapName }}
- name: pg-ca
  mountPath: /etc/donat/pg-ca
  readOnly: true
{{- end }}
{{- end -}}

{{/*
The migration Job's name. As a hook it is replaced on every run
(`before-hook-creation`), so one name serves. As an ordinary resource its pod
template is immutable once created, so the name carries a hash of what the
Job runs: a changed image or set of files is a new Job rather than an
upgrade the apiserver refuses.
*/}}
{{- define "donat.migrations.jobName" -}}
{{- $base := printf "%s-migrate" (include "donat.fullname" .) | trunc 54 | trimSuffix "-" -}}
{{- if include "donat.migrations.hooked" . -}}
{{- $base -}}
{{- else -}}
{{- $inputs := dict "image" (include "donat.image" .) "metadata" .Values.metadata "migrations" .Values.migrations "env" .Values.env "secrets" .Values.secrets "validate" .Values.validate -}}
{{- printf "%s-%s" $base (toJson $inputs | sha256sum | trunc 8) -}}
{{- end -}}
{{- end -}}

{{- define "donat.validateWanted" -}}
{{- if and (ne .Values.metadata.source "none") (not .Values.configuration.fromDatabase) -}}
{{- if has .Values.validate.where (list "job" "both") -}}job {{ end -}}
{{- if has .Values.validate.where (list "initContainer" "both") -}}init{{- end -}}
{{- end -}}
{{- end -}}
