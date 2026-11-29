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
{{- $sources := list "none" "configMap" "image" -}}
{{- if not (has .Values.metadata.source $sources) -}}
{{- fail (printf "metadata.source must be one of none, configMap, image (got %q)" .Values.metadata.source) -}}
{{- end -}}
{{- if not (has .Values.migrations.application.source $sources) -}}
{{- fail (printf "migrations.application.source must be one of none, configMap, image (got %q)" .Values.migrations.application.source) -}}
{{- end -}}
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
{{- $owned := list "DONAT_PORT" "DONAT_METADATA_DIR" "DONAT_SHUTDOWN_READINESS_DELAY_SECONDS" "DONAT_SHUTDOWN_GRACE_SECONDS" "DONAT_AUTH_PUBLIC_URL" "DONAT_UI_DIR" "DONAT_LOG_FORMAT" "DONAT_PG_SSL_ROOT_CERT" -}}
{{- range $name, $value := .Values.env -}}
{{- if has $name $owned -}}
{{- fail (printf "env.%s is set by the chart; use its own value instead (see values.yaml)" $name) -}}
{{- end -}}
{{- if regexMatch "(?i)(SECRET|PASSWORD|TOKEN|_KEY$|_KEY_|DATABASE_URL|CREDENTIAL|JWT)" $name -}}
{{- fail (printf "env.%s looks like a credential, and values are not a place for one: put it in a Secret and reference it with secrets.existingSecret or secrets.env" $name) -}}
{{- end -}}
{{- end -}}
{{- $live := .Values.livenessProbe.httpGet | default dict -}}
{{- $ready := .Values.readinessProbe.httpGet | default dict -}}
{{- if eq ($live.path | default "") "/readyz" -}}
{{- fail "livenessProbe points at /readyz, which answers 503 from the moment SIGTERM arrives: the kubelet would kill the replica in the middle of its drain. Use /healthz" -}}
{{- end -}}
{{- if and $live.path $ready.path (eq $live.path $ready.path) -}}
{{- fail (printf "livenessProbe and readinessProbe both point at %s: readiness has to fail during the drain while liveness keeps passing, so they need /readyz and /healthz" $live.path) -}}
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

{{- define "donat.terminationGracePeriodSeconds" -}}
{{- $grace := .Values.shutdown.terminationGracePeriodSeconds -}}
{{- if kindIs "invalid" $grace -}}
{{- add (int .Values.shutdown.readinessDelaySeconds) (int .Values.shutdown.graceSeconds) 10 -}}
{{- else -}}
{{- int $grace -}}
{{- end -}}
{{- end -}}

{{/*
`DONAT_AUTH_PUBLIC_URL`, named once. Either `login.publicUrl`, or the single
ingress host with the scheme its TLS entry implies; both set and different is
refused, because whichever one won, somebody would edit the other and watch
nothing happen.
*/}}
{{- define "donat.publicUrl" -}}
{{- if .Values.login.enabled -}}
{{- $explicit := .Values.login.publicUrl | trim | trimSuffix "/" -}}
{{- $derived := "" -}}
{{- if and .Values.ingress.enabled (eq (len .Values.ingress.hosts) 1) -}}
{{- $host := first .Values.ingress.hosts -}}
{{- $scheme := "http" -}}
{{- range .Values.ingress.tls -}}
{{- if has $host .hosts -}}{{- $scheme = "https" -}}{{- end -}}
{{- end -}}
{{- $derived = printf "%s://%s" $scheme $host -}}
{{- end -}}
{{- if and $explicit $derived (ne $explicit $derived) -}}
{{- fail (printf "login.publicUrl (%s) and the ingress host (%s) name two different origins for one engine; drop login.publicUrl or make them agree" $explicit $derived) -}}
{{- end -}}
{{- $url := $explicit | default $derived -}}
{{- if not $url -}}
{{- fail "login.enabled needs the origin a browser uses: set login.publicUrl, or enable the ingress with exactly one host" -}}
{{- end -}}
{{- if not (regexMatch "^https?://[^/\\s]+$" $url) -}}
{{- fail (printf "login.publicUrl must be an origin like https://donat.example.com, without a path (got %q)" $url) -}}
{{- end -}}
{{- $url -}}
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
- name: DONAT_SHUTDOWN_READINESS_DELAY_SECONDS
  value: {{ $v.shutdown.readinessDelaySeconds | int | quote }}
- name: DONAT_SHUTDOWN_GRACE_SECONDS
  value: {{ $v.shutdown.graceSeconds | int | quote }}
{{- if ne $v.metadata.source "none" }}
- name: DONAT_METADATA_DIR
  value: {{ $v.metadata.path | quote }}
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
{{- if eq $v.metadata.source "configMap" }}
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
{{- if eq .Values.metadata.source "configMap" }}
- name: metadata
  mountPath: {{ .Values.metadata.path | quote }}
  readOnly: true
{{- end }}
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
`--source` flags for `donat validate` and the Process-revision migrate: one
command per named source, or one without the flag for the only source.
*/}}
{{- define "donat.sourceFlags" -}}
{{- if .Values.metadata.sources -}}
{{- range .Values.metadata.sources }}{{ printf "--source %s\n" (squote .) }}{{ end -}}
{{- else -}}
{{- printf "\n" -}}
{{- end -}}
{{- end -}}

{{- define "donat.validateWanted" -}}
{{- if ne .Values.metadata.source "none" -}}
{{- if has .Values.validate.where (list "job" "both") -}}job {{ end -}}
{{- if has .Values.validate.where (list "initContainer" "both") -}}init{{- end -}}
{{- end -}}
{{- end -}}
