---
type: research
status: reference
date: 2026-11-28
features:
  - "[[api-surfaces]]"
---

# Reference behaviour: browser single sign-on in the LiteLLM proxy

> A reading of somebody else's source, kept because
> [[decisions/014-the-engine-keeps-its-own-users-and-a-role-is-still-only-a-verified-token]]
> takes its behaviour as the reference for this engine's sign-in. It is a
> **behaviour reference** (register entry `LITELLM-SSO` in
> `knowledgebase/declarative-saas/reference-porting-register.md`): the engine's
> implementation is written against the behaviour described here, not copied
> or translated from the files it cites. The short excerpts quoted below are
> from LiteLLM, Copyright (c) 2023 Berri AI, MIT License; nothing under
> `litellm/enterprise/` (commercial license) was read. Paths under
> `litellm-src/` refer to a scratch checkout that is not part of this
> repository.
>
> Section 12.2 lists where the reference is weak. Those are not ported; the
> ADR records what this engine does instead.

Extracted from BerriAI/litellm at commit `ccb97776b12b23392c77c0837d471b6dbcb3f5bd` (2026-11-28). Everything below was read
from source; nothing is from memory unless marked **UNVERIFIED**.

Scope: browser SSO login for Google, Microsoft/Entra and generic OIDC (incl. Okta).

## 0. Conventions, sources, licences

| Short name | Path (under `litellm-src/`) |
|---|---|
| `ui_sso.py` | `litellm/proxy/management_endpoints/ui_sso.py` (5321 lines) |
| `http_sso.py` | `litellm/proxy/management_endpoints/sso/litellm_http_client_sso.py` |
| `ms_sso.py` | `litellm/proxy/management_endpoints/sso/custom_microsoft_sso.py` |
| `types.py` | `litellm/proxy/management_endpoints/types.py` |
| `login_utils.py` | `litellm/proxy/auth/login_utils.py` |
| `auth_checks.py` | `litellm/proxy/auth/auth_checks.py` |
| `user_repository.py` | `litellm/repositories/user_repository.py` |
| `utils.py` | `litellm/proxy/utils.py` |
| `proxy_server.py` | `litellm/proxy/proxy_server.py` |
| `kme.py` | `litellm/proxy/management_endpoints/key_management_endpoints.py` |
| `iue.py` | `litellm/proxy/management_endpoints/internal_user_endpoints.py` |
| `pse.py` | `litellm/proxy/ui_crud_endpoints/proxy_setting_endpoints.py` |
| `rust:` | `litellm/rust/crates/…` |
| `fsso:` | `../fastapi-sso-src/{base,google,microsoft,generic}.py` — fastapi-sso **0.19.0**, the version pinned in LiteLLM's `uv.lock` (`pyproject.toml:88` allows `>=0.19.0,<1.0`). Third-party library, not LiteLLM code. Its licence was not checked — **UNVERIFIED**. |

Licence notes:
- Nothing under `litellm/enterprise/` was read. The MIT code calls into it in exactly one place in this flow:
  `ui_sso.py:1219-1231` imports `litellm_enterprise.proxy.auth.custom_sso_handler.EnterpriseCustomSSOHandler`
  when `general_settings.custom_ui_sso_sign_in_handler` is configured.
- The licence *gate* (`premium_user`, `_license_check`) lives in MIT files (`proxy_server.py:1296`,
  `litellm/proxy/auth/litellm_license.py` — not read) and is described in §6 only.
- The Rust workspace declares `license = "MIT"` (`rust:../Cargo.toml`, `[workspace.package]`).

Out of scope (one line each):
- **SAML** — `/sso/saml/login`, `/sso/saml/metadata`, `/sso/saml/callback` (`ui_sso.py:2457-2527`); reuses `get_redirect_response_from_openid`.
- **CLI SSO** — `/sso/cli/start|complete|poll` and the `litellm-session-token:` state prefix (`ui_sso.py:330-900`, `2426-2440`, `2530-2920`).
- **ID-JAG assertion capture** — `sso_assertion`, `retain_sso_identity_assertion_for_ema`, refresh-token scope requests (`ui_sso.py:1852-1899`, `3409-3411`, `3431-3435`, `4141-4143`).
- **SCIM** — only visible here as `metadata.scim_active` in the billable-user count (`user_repository.py:119-124`).
- **Debug endpoints** — `/sso/debug/login`, `/sso/debug/callback`, gated by `ENABLE_SSO_DEBUG` (`ui_sso.py:5171-5321`).

---

## 1. Endpoints

### 1.1 `GET /sso/key/generate` — login start

Handler `google_login` (`ui_sso.py:1167-1287`). No authentication, no rate limit.

Query parameters (`ui_sso.py:1168-1175`):

| Param | Use |
|---|---|
| `return_to` | Post-login destination, stored sealed in a cookie (§3.4) |
| `source`, `key`, `user_code` | CLI SSO only (out of scope). For a browser login `cli_state` is `None` (`get_cli_state`, `3898-3923`) |
| `existing_key` | Declared, never used |

Steps, in order:

1. `DISABLE_ADMIN_UI` truthy and not a CLI login → **200** HTML page "Admin UI is Disabled" (`1192-1195`; `admin_ui_utils.py:7-8, 106-176`).
2. `show_missing_vars_in_env()` — DB client or master key missing → **200** HTML page listing `DATABASE_URL` / `LITELLM_MASTER_KEY` (`1198-1200`; `admin_ui_utils.py:11-29`).
3. `redirect_url = get_redirect_url_for_sso(request, "sso/callback")` (`1203-1206`, `3684-3704`): `get_custom_url(str(request.base_url))` + `/sso/callback`. `get_custom_url` (`utils.py:10515-10544`) uses `PROXY_BASE_URL` when set, otherwise the request base URL, then appends the server root path.
4. Enterprise custom UI sign-in handler, if configured, takes over entirely (`1219-1231`; `ImportError` → `ValueError`).
5. If none of the three client ids is set and SAML is configured → SAML redirect (`1233-1244`).
6. If any client id is set (`should_use_sso_handler`, `3674-3682`) → `get_sso_login_redirect(...)` (§2.1), then `_persist_return_to_cookie` on that response (`1247-1266`).
7. Otherwise (no SSO): 303 to `{base}/ui/login`, or `{base}/login/resume` when a live browser session exists and `return_to` was given; `return_to` cookie persisted the same way; a stale `token` cookie is deleted when `return_to` is set and there is no session (`1268-1287`).

Success response: **303** to the IdP authorization endpoint (fastapi-sso `RedirectResponse(login_uri, 303)`, `fsso:base.py:341`).

Cookies set on the login-start response:

| Cookie | When | Value | Attributes | Source |
|---|---|---|---|---|
| `litellm_cp_return_to` | `return_to` present and safe (§3.4) | AES-256-GCM sealed `return_to`, prefix `return_to.v1.` | `Max-Age=600`, `HttpOnly`, `SameSite=Lax`, `Secure` = `is_request_https` | `ui_sso.py:3248-3271` |
| `sso_state` | a `state` is sent: always for generic; never for a Google/Microsoft *browser* login | the state value | library defaults: session cookie, no `HttpOnly`, no `Secure` (Starlette `set_cookie` defaults — **UNVERIFIED** against the pinned Starlette) | `fsso:base.py:344-345` |
| `litellm_oauth_state` | generic provider **and** `GENERIC_CLIENT_USE_PKCE=true` | the state value | `Max-Age=600`, `HttpOnly`, `SameSite=Lax`, `Secure` = `request is None or is_request_https(request)` | `ui_sso.py:3599-3618` |

Errors at login start (all JSON, shown raw in the browser):

| Condition | Status | Body |
|---|---|---|
| `GOOGLE_CLIENT_SECRET` / `MICROSOFT_CLIENT_SECRET` / `GENERIC_CLIENT_SECRET` / `GENERIC_AUTHORIZATION_ENDPOINT` / `GENERIC_TOKEN_ENDPOINT` / `GENERIC_USERINFO_ENDPOINT` unset | 500 | `ProxyException(type="auth_error", param=<ENV NAME>)`, message `"<NAME> not set. Set it in .env file"` (`3392-3398`, `3418-3424`, `3448-3475`) |
| `return_to` unsafe | — | never an error at login start: silently not stored (`3256-3261`) |

Error body shapes used throughout:
- `ProxyException` → `{"error": {"message": str, "type": str, "param": str|null, "code": "<status as string>"}}`, HTTP status = `code` (`_types.py:4210-4250`; handler `proxy_server.py:2571-2591`).
- `fastapi.HTTPException` and fastapi-sso `SSOLoginError` (a Starlette `HTTPException`, `fsso:base.py:57`) → `{"detail": <str or object>}`.

### 1.2 `GET /sso/callback`

Handler `auth_callback` (`ui_sso.py:2355-2454`). Query parameters: `code`, `state`, `error`, `error_description`.

Order of operations:

1. `error` present → **401** `{"detail": "OAuth error: <error>, error_description: <desc>"}` (`2360-2370`).
2. DB client missing → **500** `{"detail": <CommonProxyErrors.db_not_connected_error>}` (`2384-2385`).
3. `sso_jwt_handler` built only when `general_settings.ui_access_mode` is a dict: a `ClaimReading` whose `team_ids_jwt_field` is `ui_access_mode.sso_group_jwt_field` (`2387-2394`).
4. Master key missing → **500** `ProxyException(param="master_key")` (`2400-2406`).
5. `redirect_url` recomputed exactly as at login start (`2407`).
6. `_sso_provider_callback` (`2311-2352`) dispatches Google → Microsoft → generic, the same order as the redirect. Returns `(result, received_response, access_token_payload, sso_assertion)`; only the generic branch fills the middle two.
7. `result is None` → **401** `{"detail": "Result not returned by SSO provider."}` (`2420-2424`).
8. State starting with `litellm-session-token:` → CLI branch (out of scope).
9. `cp_return_to = read_return_to_cookie(request)` (`2442`, `3304-3310`).
10. `SSOAuthenticationHandler.get_redirect_response_from_openid(...)` (`3987-4197`) — admission, user upsert, role, team sync, session (§6–§10).

Note: `/sso/callback` does **not** check `DISABLE_ADMIN_UI`; only login start does.

Success: **303** redirect (§10.5) with the `token` cookie set and `litellm_cp_return_to` cleared.

Callback errors (beyond the above):

| Condition | Status | Body | Source |
|---|---|---|---|
| no `code` (non-PKCE path) | 400 | `{"detail": "'code' parameter was not found in callback request"}` | `fsso:base.py:397-405` |
| `sso_state` cookie present and ≠ `state` | 401 | `{"detail": "Invalid state"}` | `fsso:base.py:413-414` |
| PKCE: `state` missing, cookie missing or mismatch | 400 | `ProxyException(param="state")`, "Invalid OAuth state parameter — does not match the browser-bound state cookie." | `ui_sso.py:1757-1765` |
| PKCE: no `code` | 400 | `ProxyException(param="code")`, "Missing authorization code in callback" | `1766-1772` |
| PKCE: token endpoint unreachable / non-200 / bad JSON / no `access_token` | 401 | `ProxyException(param="token_exchange")`; the non-200 message embeds the first 500 chars of the IdP body | `4549-4571`, `4434-4483` |
| PKCE: no userinfo and no usable id_token | 401 | `ProxyException(param="userinfo")`, "SSO user info unavailable: …" | `4693-4718` |
| PKCE strict cache miss (`PKCE_STRICT_CACHE_MISS=true`) | 401 | `ProxyException(param="PKCE_CACHE_MISS")`; message contains the state | `4314-4367` |
| IdP rejects for missing PKCE while PKCE is off | 401 | `ProxyException(param="GENERIC_CLIENT_USE_PKCE")` with a configuration hint | `1601-1630` |
| non-PKCE: token/userinfo HTTP transport error | 401 | `ProxyException(param="token_exchange"|"userinfo"|"discovery_document")` | `http_sso.py:62-72` |
| non-PKCE: userinfo not JSON and no decodable id_token | 401 | `ProxyException(param="userinfo")` | `ui_sso.py:1093-1106` |
| Google account email not verified | 401 | `{"detail": "User <email> is not verified with Google"}` | `fsso:google.py:19-29` |
| Microsoft Graph `/me` returned an `error` | 401 | `{"detail": "SSO login failed: Microsoft Graph returned an error instead of the user profile"}` | `ui_sso.py:4812-4817` |
| `MICROSOFT_TENANT` unset (callback only) | 500 | `ProxyException(param="MICROSOFT_TENANT")` | `4789-4795` |
| email domain not allowed | 401 | `{"detail": {"message": "The email domain=<d>, is not an allowed email domain=<list>. Contact your admin to change this."}}` | `3939-3948` |
| not in restricted SSO group | 403 | `ProxyException(param="restricted_sso_group")`; message includes the user's groups **and the received SSO response** | `3801-3809` |
| sign-in resolved to no user id | 401 | `{"detail": "SSO login failed: this sign-in did not resolve to a user id"}` | `3317-3322` |
| free-tier user cap | 403 | `ProxyException`, "SSO for more than 5 users requires a LiteLLM Enterprise license. Existing users can still sign in." | `utils.py:7142-7146` → §6.4 |
| DB outage while resolving (custom-handler path only) | 500 | `{"detail": "Failed to retrieve user information from SSO"}` | `ui_sso.py:2123-2125` |
| `ui_access_mode == "admin_only"` and role not admin | 401 | `{"detail": {"error": "User not allowed to access proxy. User role=<r>, proxy mode=<m>"}}` | `4123-4132` |
| key creation failure | 500 | `{"detail": {"error": "Internal Server Error."}}` | `kme.py:5963-5971` |

Any other exception re-raised by `_handle_generic_sso_error` (`1632-1644`), e.g. an oauthlib token error, is not a
`ProxyException`/`HTTPException`; how the app renders it was not traced — **UNVERIFIED** (expected: generic 500).

---

## 2. Provider selection and configuration

### 2.1 Selection

One provider only, chosen by which client id env var is set, in a fixed order:

```python
# ui_sso.py:3390, 3415, 3439 (redirect) and 2328, 2336, 2344 (callback)
if google_client_id is not None: ...
elif microsoft_client_id is not None: ...
elif generic_client_id is not None: ...
```

`is not None` — an empty string still selects the provider. Precedence overall: enterprise custom UI
handler → (SAML, only if no client id) → Google → Microsoft → generic.

### 2.2 Environment variables read by the browser flow

All are read with `os.getenv` at request time (not cached), so §2.4 matters.

**Common**

| Variable | Default | Effect | Source |
|---|---|---|---|
| `PROXY_BASE_URL` | request base URL | base for `redirect_uri` and the final dashboard redirect; also decides `Secure` on cookies | `utils.py:10515-10551`; `ip_address_utils.py:218-220` |
| `SERVER_ROOT_PATH` | `""` | appended to the base URL; emitted in the session JWT as `server_root_path` | `utils.py:10535-10561` |
| `DISABLE_ADMIN_UI` | false | blocks login start | `admin_ui_utils.py:7-8` |
| `ALLOWED_EMAIL_DOMAINS` | unset | comma-separated allow list (§6.1) | `ui_sso.py:3939-3948` |
| `PROXY_ADMIN_ID` | unset | user id forced to `proxy_admin` (§8) | `2290-2308` |
| `LITELLM_UI_SESSION_DURATION` | `24h` | key expiry and JWT `exp` | `constants.py:1969` |
| `LITELLM_EMAIL_FALLBACK_LINKS_ANY_USER` | false | loosens email linking (§7.2) | `auth_checks.py:3115-3116` |
| `LITELLM_SALT_KEY` | master key | key for sealing `return_to` | `encrypt_decrypt_utils.py:36-44` |
| `EXPERIMENTAL_UI_LOGIN` | false | replaces the `key` claim (§10.3) | `ui_sso.py:4148-4163` |
| `LITELLM_EXPIRED_UI_SESSION_KEY_CLEANUP_ENABLED` / `_INTERVAL_SECONDS` / `_BATCH_SIZE` | `false` / `86400` / `1000` | session key cleanup (§10.4) | `constants.py:1933-1939` |

**Google**

| Variable | Default | Source |
|---|---|---|
| `GOOGLE_CLIENT_ID` | — (selects provider) | `ui_sso.py:1188`, `2397` |
| `GOOGLE_CLIENT_SECRET` | — required, else 500 | `3391-3398`, `5147-5154` |

No other `GOOGLE_*` variable is read by this flow. Scopes are the library's `["openid", "email", "profile"]` (`fsso:google.py:15`).

**Microsoft / Entra**

| Variable | Default | Source |
|---|---|---|
| `MICROSOFT_CLIENT_ID` | — (selects provider) | `ui_sso.py:1187`, `2396` |
| `MICROSOFT_CLIENT_SECRET` | — required, else 500 | `3416-3424`, `4780-4788` |
| `MICROSOFT_TENANT` | login start: `None` → library falls back to `"common"` (`fsso:microsoft.py:55,75`); callback: required, else 500 | `3417`, `4781-4795` |
| `MICROSOFT_AUTHORIZATION_ENDPOINT` | `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize` | `ms_sso.py:60-67` |
| `MICROSOFT_TOKEN_ENDPOINT` | `https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token` | `ms_sso.py:61-68` |
| `MICROSOFT_USERINFO_ENDPOINT` | `https://graph.microsoft.com/v1.0/me` | `ms_sso.py:62-69` |
| `MICROSOFT_GRAPH_ENDPOINT` | `https://graph.microsoft.com/v1.0` (read via `get_secret_str`) | `ui_sso.py:4743`, `4753-4760` |
| `MICROSOFT_SERVICE_PRINCIPAL_ID` | unset | `4953` |
| `MICROSOFT_USER_EMAIL_ATTRIBUTE` | `userPrincipalName` | `constants.py:2280` |
| `MICROSOFT_USER_DISPLAY_NAME_ATTRIBUTE` | `displayName` | `constants.py:2281` |
| `MICROSOFT_USER_ID_ATTRIBUTE` | `id` | `constants.py:2282` |
| `MICROSOFT_USER_FIRST_NAME_ATTRIBUTE` | `givenName` | `constants.py:2283` |
| `MICROSOFT_USER_LAST_NAME_ATTRIBUTE` | `surname` | `constants.py:2284` |

The five `MICROSOFT_USER_*` values are module constants evaluated at import, unlike everything else.
Scopes: library default `["openid", "User.Read", "email"]` (`fsso:microsoft.py:53`).

**Generic OIDC / Okta**

| Variable | Default | Effect | Source |
|---|---|---|---|
| `GENERIC_CLIENT_ID` | — (selects provider) | | `ui_sso.py:1189`, `2398` |
| `GENERIC_CLIENT_SECRET` | — required, else 500 | | `1427`, `1435-1441`, `3443-3454` |
| `GENERIC_AUTHORIZATION_ENDPOINT` | — required | | `1429`, `3445` |
| `GENERIC_TOKEN_ENDPOINT` | — required | | `1430`, `3446` |
| `GENERIC_USERINFO_ENDPOINT` | — required | | `1431`, `3447` |
| `GENERIC_SCOPE` | `openid email profile` | `.split(" ")` | `1428`, `3444` |
| `GENERIC_INCLUDE_CLIENT_ID` | `false` | `== "true"` (case-insensitive); client credentials placement (§4) | `1432` |
| `GENERIC_CLIENT_STATE` | unset | fixed `state` value (§3.1) | `3653-3655` |
| `GENERIC_CLIENT_USE_PKCE` | `false` | enables PKCE S256 | `3661`, `4224`, `1604` |
| `PKCE_STRICT_CACHE_MISS` | `false` | fail instead of continuing without a verifier | `4313` |
| `GENERIC_SSO_HEADERS` | unset | `k=v,k2=v2`, sent on token **and** userinfo requests; an entry without exactly one `=` raises | `1578-1589` |
| `GENERIC_INCLUDE_TOKEN_CLAIMS` | `false` | merge id_token and access-token claims under userinfo | `1682`, `1696-1704` |
| `GENERIC_USER_ID_ATTRIBUTE` | `preferred_username` | → `id` | `1298` |
| `GENERIC_USER_DISPLAY_NAME_ATTRIBUTE` | `sub` | → `display_name` | `1299` |
| `GENERIC_USER_EMAIL_ATTRIBUTE` | `email` | → `email` | `1300` |
| `GENERIC_USER_FIRST_NAME_ATTRIBUTE` | `first_name` | → `first_name` | `1302` |
| `GENERIC_USER_LAST_NAME_ATTRIBUTE` | `last_name` | → `last_name` | `1303` |
| `GENERIC_USER_PROVIDER_ATTRIBUTE` | `provider` | → `provider` | `1305` |
| `GENERIC_USER_ROLE_ATTRIBUTE` | `role` | role claim path (§8) | `1307`, `1049`, `3960` |
| `GENERIC_USER_EXTRA_ATTRIBUTES` | unset | comma list → `extra_fields` (for custom handlers) | `1309`, `1400-1406` |
| `GENERIC_ROLE_MAPPINGS_ROLES` | unset | Python-literal dict `{role: [groups]}`, parsed with `ast.literal_eval` | `1547-1557` |
| `GENERIC_ROLE_MAPPINGS_GROUP_CLAIM` | unset | group claim path | `1548` |
| `GENERIC_ROLE_MAPPINGS_DEFAULT_ROLE` | unset | default role | `1549` |

All attribute names above are dot-paths (§4.4).

### 2.3 Config-file keys (`general_settings` / `litellm_settings`)

| Key | Effect | Source |
|---|---|---|
| `general_settings.ui_access_mode` | `"admin_only"` string, or `{type: "restricted_sso_group", restricted_sso_group, sso_group_jwt_field}` | `ui_sso.py:2388-2394`, `3793-3809`; `sso_helper_utils.py:10-15` |
| `general_settings.control_plane_url` | allows a cross-origin `return_to` | `3339-3359` |
| `general_settings.custom_sso` | async handler replacing identity mapping | `proxy_server.py:7351-7353`; `ui_sso.py:4033-4038` |
| `general_settings.custom_ui_sso_sign_in_handler` | enterprise hand-off | `proxy_server.py:7355-7357` |
| `general_settings.enable_jwt_auth` + `litellm_jwtauth.{team_ids_jwt_field, team_id_jwt_field, team_id_upsert, roles_jwt_field, jwt_litellm_role_map, sync_user_role_and_teams}` | team claims and role map (§8, §9) | `ui_sso.py:1337-1347`, `1712`, `2227-2232` |
| `general_settings.litellm_key_header_name` | → JWT `auth_header_name`, default `Authorization` | `4172` |
| `general_settings.use_x_forwarded_for` + `mcp_trusted_proxy_ranges` | whether `X-Forwarded-Proto` is trusted for `Secure` | `ip_address_utils.py:144-197` |
| `litellm.default_internal_user_params` | defaults for new users, incl. `teams` (§7.4) | `ui_sso.py:2949-2962`; `iue.py:286-298`, `478-499` |
| `litellm.max_internal_user_budget`, `litellm.internal_user_budget_duration` | default `None` | `litellm/__init__.py:454, 458` |
| `litellm.max_ui_session_budget` | `1.0` USD per session key | `litellm/__init__.py:455-457` |
| `litellm.default_team_params` | defaults for auto-created teams | `ui_sso.py:3852-3858` |
| `litellm.key_generation_settings.personal_key_generation.allowed_user_roles` | → JWT `disabled_non_admin_personal_key_creation` | `1989-1995` |

### 2.4 DB-stored SSO config (`LiteLLM_SSOConfig`) and env-vs-DB precedence

One row, `id = "sso_config"`, column `sso_settings` (JSON). Shape = `SSOConfig`
(`litellm/types/proxy/management_endpoints/ui_sso.py:109-208`): `google_client_id`, `google_client_secret`,
`microsoft_client_id`, `microsoft_client_secret`, `microsoft_tenant`, `generic_client_id`, `generic_client_secret`,
`generic_authorization_endpoint`, `generic_token_endpoint`, `generic_userinfo_endpoint`, `generic_scope`,
four `saml_*` fields, `proxy_base_url`, `user_email`, `ui_access_mode`, `role_mappings`, `team_mappings`.
Scalar values are stored encrypted (`pse.py:1439-1452`).

The field → env-var table is `SSO_DESCRIPTORS` (`config_resolvers/sso.py:26-45`): each lowercase field maps
to its uppercase env var (`google_client_id` → `GOOGLE_CLIENT_ID`, … `proxy_base_url` → `PROXY_BASE_URL`).

**How precedence actually works.** The login code never reads the table for scalars; it reads `os.environ`.
The DB row is *copied into* `os.environ`:

1. At startup and on every periodic DB reload: `_init_sso_settings_in_db` (`proxy_server.py:9205-9233`, called at `9039-9042`):
   ```python
   sso_settings.sso_settings.pop("role_mappings", None)
   sso_settings.sso_settings.pop("team_mappings", None)
   sso_settings.sso_settings.pop("ui_access_mode", None)
   uppercase_sso_settings = {key.upper(): value for key, value in sso_settings.sso_settings.items()}
   self.decrypt_and_set_db_env_variables(environment_variables=uppercase_sso_settings)
   ```
   `decrypt_and_set_db_env_variables` sets `os.environ[k]` for every value that decrypts to non-`None` (`proxy_server.py:8172-8199`).
2. Immediately on `PATCH /update/sso_settings`: a truthy submitted value sets the env var, a null/empty one pops it (`pse.py:1430-1437`).

3. A second, legacy DB source exists: the generic `environment_variables` config row is also written into
   `os.environ` (`_apply_db_environment_variables`, `proxy_server.py:8716-8743`), and SSO variables may still
   live there (`pse.py:1413-1424` carries them over on save). When an SSO variable disappears from that row,
   its pre-DB process value is restored unless the SSO row still stores it
   (`proxy_server.py:8736-8739`, `8768-8772`, `9225-9229`).

Net effect: **a stored DB value overrides the process environment** by overwriting it in-process; a field
the row does not carry leaves the env var as it was. Clearing a field through the PATCH endpoint removes the
env var for the running process even if the deployment had set it (`pse.py:1435-1437`). `resolve_sso_config`
(`config_resolvers/sso.py:81-99`, precedence "stored non-blank → non-blank env → default → unset",
`_descriptors.py:38-52`) is used by the read-back endpoint `GET` SSO settings (`pse.py:1256-1277`), not by login.

Structured keys:
- `role_mappings` — read straight from the row at callback (`_setup_role_mappings`, `ui_sso.py:1518-1545`). **`GENERIC_ROLE_MAPPINGS_ROLES` in env overrides the DB row** (`1547-1575`); the env form always has `provider="generic"`.
- `team_mappings` — row only (`_setup_team_mappings`, `1482-1515`). Takes precedence over `litellm_jwtauth` team fields (§9.1).
- `ui_access_mode` — the callback reads `general_settings["ui_access_mode"]` (`2388`); the row's copy is popped before env application. Whether any other path merges the row's value into `general_settings` — **UNVERIFIED** (`proxy_server.py:7376` shows only the config-file source).
- `user_email` ("Email of the proxy admin user") — not referenced by the login flow.

Failures loading either mapping are swallowed at debug level and login proceeds without them (`1510-1513`, `1542-1545`).

---

## 3. State, CSRF, PKCE, `return_to`

### 3.1 How `state` is generated

| Provider | State sent | Source |
|---|---|---|
| Google (browser) | **none** — `state=cli_state` is `None`; fastapi-sso 0.19.0 has `requires_state = False`, so no `state` param and no `sso_state` cookie | `ui_sso.py:1212-1216`, `3413`; `fsso:base.py:106, 338-346` |
| Microsoft (browser) | **none** — same | `ui_sso.py:3438` |
| Generic | priority: CLI state → `GENERIC_CLIENT_STATE` → `uuid.uuid4().hex` | `3648-3657` |

```python
# ui_sso.py:3648-3657
if state:
    redirect_params["state"] = state
else:
    generic_client_state = os.getenv("GENERIC_CLIENT_STATE", None)
    if generic_client_state:
        redirect_params["state"] = generic_client_state
    else:
        redirect_params["state"] = uuid.uuid4().hex
```

That oauthlib omits `state` from the authorization URL when it is `None` — **UNVERIFIED** (oauthlib not read).

### 3.2 How `state` is verified

Two different mechanisms, chosen by whether a PKCE verifier was found in the cache.

**Non-PKCE (Google, Microsoft, generic without PKCE)** — fastapi-sso `verify_and_process` (`fsso:base.py:406-414`):

```python
self._state = request.query_params.get("state")
if self._state is None and self.requires_state:      # requires_state is False
    raise SSOLoginError(400, "'state' parameter was not found in callback request")
if self._state is not None:
    sso_state = request.cookies.get("sso_state")
    if sso_state is None and self.requires_state:
        raise SSOLoginError(401, "State cookie not found")
    if sso_state is not None and sso_state != self._state:
        raise SSOLoginError(401, "Invalid state")
```

So the check only fires when the browser *has* an `sso_state` cookie and it differs. No cookie, or no
`state` at all → accepted. No server-side record of issued states. Comparison is `!=`, not constant-time.

**Generic with PKCE** — LiteLLM's own check, before the token exchange (`ui_sso.py:1757-1765`):

```python
url_state = request.query_params.get("state")
cookie_state = request.cookies.get("litellm_oauth_state")
if not url_state or not cookie_state or not secrets.compare_digest(url_state, cookie_state):
    raise ProxyException(... param="state", code=400)
```

### 3.3 PKCE

- Enabled only for the generic provider by `GENERIC_CLIENT_USE_PKCE=true` (`3661-3670`).
- `generate_pkce_params` (`4404-4424`): verifier = base64url(32 random bytes) without padding (43 chars); challenge = base64url(SHA-256(verifier)) without padding; method `S256`.
- The verifier is stored **server-side**, never in a cookie: key `pkce_verifier:{state}`, value `{"code_verifier": "<v>"}`, TTL **600 s**, in Redis (`redis_usage_cache`) when configured, otherwise the in-process `sso_flow_cache` (`3548-3565`).
- `code_challenge` and `code_challenge_method` are appended to the `Location` URL after fastapi-sso built it (`3567-3590`).
- Callback retrieval: `prepare_token_exchange_parameters` (`4199-4296`) reads `pkce_verifier:{state}`; accepts the dict form or a legacy plain string.
- Verifier absent (`_handle_missing_pkce_verifier`, `4298-4378`): with `PKCE_STRICT_CACHE_MISS=true` → 401; otherwise a warning and **the flow continues down the non-PKCE branch** (no `code_verifier`, and the weaker `sso_state` check of §3.2).
- Deletion: only after `response_convertor` and `process_sso_jwt_access_token` succeeded (`1831-1836`); best-effort (`4380-4400`). A failed exchange leaves the verifier for a retry.
- fastapi-sso's own PKCE (`pkce_code_verifier` cookie) is unused: `uses_pkce` stays `False`.

### 3.4 `return_to`

Accepted forms, checked at login start by `_persist_return_to_cookie` (`3248-3271`) and again at use by
`sso_return_to_redirect` (`3179-3224`):

1. **Same-origin relative path** — `_is_same_origin_return_path` (`3163-3176`):
   ```python
   if not return_to.startswith("/") or return_to.startswith("//") or "\\" in return_to:
       return False
   return not any(ord(ch) < 0x20 or ch in (" ", "\x7f") for ch in return_to)
   ```
2. **Absolute URL on the control plane origin** — `validate_return_to` (`3330-3359`): returns `False` when `general_settings.control_plane_url` is unset; otherwise compares `(scheme.lower(), hostname.lower(), port or 443/80 default)` of both URLs and **raises 400** `{"detail": "return_to does not match the configured control_plane_url"}` on mismatch. At login start that 400 is swallowed (the value is just not stored, `3258-3261`); at callback it propagates (`3208`).

Storage: sealed with `encrypt_bearer_token(return_to, prefix="return_to.v1.")` (`3274-3284`):
AES-256-GCM, key = SHA-256(`LITELLM_SALT_KEY` or master key), 12-byte random nonce, AAD = the prefix,
wire format `prefix + base64url(nonce || ciphertext || tag)` unpadded
(`encrypt_decrypt_utils.py:240-262`, `296-314`). No salt/master key → not stored.

Reading: `read_return_to_cookie` returns `None` for a missing, plaintext, tampered or foreign-key cookie
(`3304-3310`). A rejected cookie is expired on the dashboard redirect (`3287-3301`).

Use after login (`3199-3224`):
- relative path → 303 to it, `token` cookie set, `litellm_cp_return_to` deleted;
- control-plane URL → a single-use code `secrets.token_urlsafe(32)` is stored under `login_code:{code}` → `{"token": jwt, "redirect_url": return_to}` with TTL **60 s** (Redis or in-process); 303 to `return_to` + `?login=success&code=…` (`&` if it already has a query); **no** `token` cookie on this response. The control plane redeems it at `POST /v3/login/exchange`, which deletes the code on first read (`proxy_server.py:20529-20581`).

---

## 4. Token exchange and userinfo

### 4.1 Non-PKCE path (all three providers)

`LiteLLMHttpClientSSO.process_login` (`http_sso.py:104-176`) replaces fastapi-sso's exchange so requests go
through LiteLLM's shared httpx client (`httpxSpecialProvider.SSO_HANDLER`), timeout **30 s** each.

Token request (`http_sso.py:131-151`):
- `POST <token_endpoint>`, body built by oauthlib `prepare_token_request(token_endpoint, authorization_response=<callback URL>, redirect_url=<configured redirect_uri>, code=<code>, **params)`.
- `auth=httpx.BasicAuth(client_id, client_secret)` — **always** HTTP Basic, for every provider.
- Headers: oauthlib's + extra headers (generic: `GENERIC_SSO_HEADERS`).
- Generic passes `params={"include_client_id": <GENERIC_INCLUDE_CLIENT_ID>}` (`ui_sso.py:4216`, `1818-1825`); Google and Microsoft pass no params.
- Exact body fields produced by oauthlib (`grant_type`, `code`, `redirect_uri`, optional `client_id`) — **UNVERIFIED** (oauthlib not read).
- The response HTTP status is not checked; the JSON is handed to oauthlib `parse_request_body_response` (`http_sso.py:152-155`), which is where an IdP error surfaces.

Userinfo request (`http_sso.py:156-166`): `GET <userinfo_endpoint>` with the bearer header from oauthlib `add_token` + extra headers. Response must be a JSON object.

Result: `convert_response=False` (Microsoft) returns the raw dict; otherwise the provider's `openid_from_response`.
`use_id_token_for_user_info` is `False` for all three, so the id_token branch at `http_sso.py:169-176` is not taken.

### 4.2 id_token fallback when userinfo is unreadable (generic, non-PKCE)

`_verify_generic_sso_or_fall_back_to_id_token` (`ui_sso.py:1136-1156`):

```python
try:
    return await generic_sso.verify_and_process(request, params=..., headers=...)
except json.JSONDecodeError as userinfo_error:
    if generic_sso.access_token is None:
        raise
    return response_convertor(
        _id_token_claims_for_unreadable_userinfo(generic_sso.id_token, userinfo_endpoint, userinfo_error),
        generic_sso,
    )
```

Only a JSON decode failure triggers it, and only after a token was obtained. The id_token is decoded with
`jwt.decode(token, options={"verify_signature": False})` (`1069-1078`); empty claims → 401 (`1093-1106`).

### 4.3 PKCE path (generic only)

`pkce_token_exchange` (`ui_sso.py:4487-4612`):

- `POST <GENERIC_TOKEN_ENDPOINT>`, form body `grant_type=authorization_code`, `code`, `code_verifier`, `redirect_uri` (if set).
- Headers: `GENERIC_SSO_HEADERS`, then `Content-Type: application/x-www-form-urlencoded` and `Accept: application/json` (cannot be overridden). Timeout 30 s.
- Client authentication (`4529-4539`):
  ```python
  if not include_client_id:
      if client_secret:  Authorization: Basic base64(client_id:client_secret)
      else:              token_data["client_id"] = client_id
  else:
      token_data["client_id"] = client_id
      if client_secret: token_data["client_secret"] = client_secret
  ```
- Non-200 → 401. Then `_validate_token_response` (`4426-4485`): JSON object with a non-empty string `access_token`, else 401 (uses the IdP's `error` / `error_description` when present).

`_get_pkce_userinfo` (`4616-4720`): `GET <userinfo_endpoint>` with `Authorization: Bearer <access_token>`
(+ extra headers; no explicit timeout). Accepted only if 200 and a non-empty JSON object. Any failure —
non-200, non-JSON, `null`, `{}`, network error — falls back to
`jwt.decode(id_token, options={"verify_signature": False})`. Nothing usable → 401.

Merge (`4603-4612`): `{**token_response, **userinfo}`, then for `access_token`, `id_token`, `refresh_token`:
a non-null value from the token response wins; an explicit null removes the key; an absent key keeps
whatever userinfo supplied. The merged dict is passed to `response_convertor`.

### 4.4 `generic_response_convertor` field mapping

`ui_sso.py:1290-1420`. Input `response` is the userinfo dict, or with `GENERIC_INCLUDE_TOKEN_CLAIMS=true`
the merge `userinfo → id_token claims → access-token claims`, first non-`None` per key
(`_merge_sso_token_claims`, `1081-1090`; both tokens decoded unverified).

| `GenericOpenID` field | Source |
|---|---|
| `id` | path `GENERIC_USER_ID_ATTRIBUTE` (default `preferred_username`) |
| `display_name` | path `GENERIC_USER_DISPLAY_NAME_ATTRIBUTE` (default `sub`) |
| `email` | `normalize_email(path GENERIC_USER_EMAIL_ATTRIBUTE)` — lower-cased |
| `first_name` / `last_name` | paths `GENERIC_USER_FIRST_NAME_ATTRIBUTE` / `GENERIC_USER_LAST_NAME_ATTRIBUTE` |
| `provider` | path `GENERIC_USER_PROVIDER_ATTRIBUTE` |
| `team_ids` | §9.1 |
| `team_id_to_upsert` | §9.1 |
| `user_role` | §8 |
| `extra_fields` | `{name: path value}` for each name in `GENERIC_USER_EXTRA_ATTRIBUTES` |
| `email_verified` | `read_email_verified(token.get("email_verified"))` — top-level key only; bool as is, string via `str_to_bool`, anything else `None` (`auth_checks.py:3103-3107`) |

`received_response` (kept for error messages and the role map) = the claims minus `access_token`, `id_token`, `refresh_token` (`1705`, `189`).

`GenericOpenID` is a pydantic model: `email` is validated as an email address, with a special case that
accepts special-use domains such as `.local` (`types.py:112-140`). A value that fails validation raises.

**Nested claim paths** — `get_nested_value` (`litellm_core_utils/dot_notation_indexing.py:33-80`):
- `a.b.c` walks nested dicts; `\.` escapes a literal dot (`kubernetes\.io.namespace`).
- A leading `metadata.` is stripped.
- A missing key or a non-dict on the way returns the default.
- With a non-`None` default the value must be of the default's type, else the default is returned (this is why `team_ids_jwt_field` must resolve to a list, `1324-1328`).
- No array indexing in this function.

### 4.5 `process_sso_jwt_access_token`

`ui_sso.py:970-1066`, called for the generic provider after the convertor (`1828-1830`), with the access
token from the exchange.

1. `jwt.decode(access_token, options={"verify_signature": False})`; a `DecodeError` (opaque token) → return `None`, nothing changes.
2. Teams: if `sso_jwt_handler` exists and the result's `team_ids` is empty → `team_ids = sso_jwt_handler.get_team_ids_from_jwt(payload)` (the `sso_group_jwt_field` claim).
3. Role, only if the result has no `user_role` yet:
   - if `role_mappings` has non-empty `roles`: read `group_claim` from the payload (list → strings; comma-separated string → trimmed parts; other scalar → one string); groups found → `determine_role_from_groups`; none found → `default_role`. Note: no `provider` check here, unlike the userinfo pass.
   - else/if still `None`: `get_litellm_user_role(payload[GENERIC_USER_ROLE_ATTRIBUTE])`.
4. Returns the decoded payload, later fed to `_sync_user_role_from_jwt_role_map`.

---

## 5. Provider specifics

### 5.1 Microsoft / Entra

`MicrosoftSSOHandler.get_microsoft_callback_response` (`ui_sso.py:4766-4859`):

1. `CustomMicrosoftSSO(..., allow_insecure_http=True)`; `verify_and_process(request, convert_response=False)` → raw Graph `/me` JSON.
2. Truthy `error` key in that JSON → 401 (`4812-4817`).
3. Groups: `get_user_groups_from_graph_api(access_token)` (§5.1.2).
4. App roles: `get_app_roles_from_id_token(id_token)` (§5.1.1) → `get_user_role_from_app_roles`.
5. Sets `request.scope["litellm_microsoft_interactive_subject"]` (agent identity enrolment, consumed at `4134-4138`; adjacent feature, not needed for login).
6. `openid_from_response` (`4861-4880`):

| Field | Source |
|---|---|
| `email` | `normalize_email(response[MICROSOFT_USER_EMAIL_ATTRIBUTE] or response["mail"])` |
| `display_name` | `response[MICROSOFT_USER_DISPLAY_NAME_ATTRIBUTE]` |
| `id` | `response[MICROSOFT_USER_ID_ATTRIBUTE]` (Graph object id by default) |
| `first_name` / `last_name` | `givenName` / `surname` attributes |
| `provider` | `"microsoft"` |
| `team_ids` | Graph group ids |
| `user_role` | from app roles |

`email_verified` is never set for Microsoft (stays `None`).

#### 5.1.1 App roles from the id_token

`get_app_roles_from_id_token` (`4896-4934`):

```python
decoded_token = decoded_json_object(jwt.decode(id_token, options={"verify_signature": False}))
roles = decoded_token.get("app_roles", []) or decoded_token.get("roles", [])
if roles and isinstance(roles, list): return roles
```

Any exception → `[]`. The in-code comment "signature is already verified by fastapi_sso" is not true of the
code read: fastapi-sso's helper defaults to `verify=False` (`fsso:base.py:37-38`) and LiteLLM's override
never verifies.

`get_user_role_from_app_roles` (`4882-4894`) = `get_litellm_user_role(tuple(app_roles))`: each entry that
is a valid role name (case-insensitive) is kept and the highest-privilege one wins (`types.py:25-45, 73-93`).

#### 5.1.2 Graph group fetch

`get_user_groups_from_graph_api` (`4936-4998`):

- `GET {graph_base}/me/memberOf` with `Authorization: Bearer <access_token>`.
- Pagination: follow `@odata.nextLink` until absent, at most `MAX_GRAPH_API_PAGES = 200` pages (`4748`, `4977-4988`); a warning if truncated.
- From each page, the `id` of every object in `value` (no filter on `@odata.type`, so directory roles count too) (`5014-5022`).
- No HTTP status check on a page.
- **Any exception → `[]`** and login continues (`4996-4998`).

#### 5.1.3 Service-principal teams

When `MICROSOFT_SERVICE_PRINCIPAL_ID` is set (`4953-4969`, `5046-5124`):

1. `GET {graph_base}/servicePrincipals/{id}/appRoleAssignedTo` (headers `Authorization: Bearer`, `Content-Type: application/json`), same pagination and page cap.
2. For entries with `principalType == "Group"`: collect `principalId` and `principalDisplayName`.
3. If any were found, **create a LiteLLM team per group** before anything else: `create_litellm_team_from_sso_group(team_id=principalId, team_alias=principalDisplayName)` (`3812-3870`) — skipped if the team exists; `litellm.default_team_params` applied; created through `new_team` with a synthetic caller (`token=""`, `key_alias="litellm.MicrosoftSSOHandler"`); errors logged and swallowed.
4. The user's `/me/memberOf` ids are then **filtered to those groups** (`4990-4992`).

This runs on every Microsoft login with the *user's* access token.

### 5.2 Google

`GoogleSSOHandler.get_google_callback_response` (`5132-5168`), `LiteLLMGoogleSSO` (`http_sso.py:191-203`):

- Discovery document fetched from `https://accounts.google.com/.well-known/openid-configuration` on each use; only the three endpoints are taken.
- Mapping (`fsso:google.py:17-29`): `id = sub`, `email`, `first_name = given_name`, `last_name = family_name`, `display_name = name`, `picture`, `provider = "google"`.
- Requires a truthy `email_verified` in userinfo, else 401.
- The result is a plain `OpenID`, not `CustomOpenID`: **no `team_ids`, no `user_role`, no `email_verified` field**. Consequences: no team sync, no IdP role, a `restricted_sso_group` setting rejects every Google user (`3799-3803` reads `team_ids` as `[]`), and existing users never get their role updated from SSO.
- No hosted-domain (`hd`) check; domain restriction is `ALLOWED_EMAIL_DOMAINS` only.

---

## 6. Admission

Order inside `get_redirect_response_from_openid` (`3987-4197`): email-domain check → (custom handler or
default values) → restricted group → non-blank user id → user lookup/upsert (incl. user cap) → role sync →
**session key created** → `PROXY_ADMIN_ID` → `admin_only` check.

### 6.1 Allowed email domains

`get_user_email_and_id_from_result` (`3927-3983`):

```python
if user_email is not None and os.getenv("ALLOWED_EMAIL_DOMAINS") is not None:
    email_domain = user_email.split("@")[1]
    allowed_domains = os.getenv("ALLOWED_EMAIL_DOMAINS").split(",")
    if email_domain not in allowed_domains:
        raise HTTPException(status_code=401, detail={"message": ...})
```

Exact string membership; the email is already lower-cased, the configured entries are neither trimmed nor
lower-cased. **Skipped when the IdP returns no email.**

### 6.2 Restricted SSO group

`verify_user_in_restricted_sso_group` (`3776-3810`): only when `ui_access_mode` is a dict with
`type == "restricted_sso_group"`; requires `restricted_sso_group in result.team_ids`, else 403.
`team_ids` comes from §9.1 (generic) or Graph (Microsoft). A string `ui_access_mode` skips this check.

### 6.3 Non-blank user id

`_require_sso_user_id` (`3317-3322`), applied when no custom handler is configured (`4056-4057`) and again
before key creation (`4104`).

### 6.4 Free-tier 5-user limit and the licence gate (described, not for porting)

Applies only when a **new** user row must be inserted. Two separate checks, both inside the insert path:

1. `new_user` (`iue.py:661-667`): `billable_users = count_billable_users()`; `_license_check.is_over_limit(total_users=billable_users)` → 403 "License is over limit. Please contact support@berri.ai to upgrade your license." (licence seat limit; `litellm_license.py` not read).
2. The 5-user cap. `insert_sso_user` wraps the insert in `free_sso_user_creation(user_id, enabled=premium_user is not True)` (`ui_sso.py:2986-2999`), a context variable that makes `UserRepository.upsert_user` (`user_repository.py:291-318`) run:
   ```python
   async with client.tx() as transaction:
       await transaction.execute_raw("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
       await transaction.query_raw("SELECT 1 AS locked FROM pg_advisory_xact_lock(468530001)")
       existing = await transaction.litellm_usertable.find_unique(where={"user_id": data["user_id"]})
       if existing is not None: return existing
       if await _count_billable_users(transaction.litellm_usertable) >= 5: return None
       return await transaction.litellm_usertable.upsert(...)
   ```
   `None` → 403 (`utils.py:7142-7146`). Billable = all users minus those with `metadata.scim_active == false` (`user_repository.py:119-124`).

`premium_user = _license_check.is_premium()` (`proxy_server.py:1296`). Existing users always sign in; the
cap is on creation only.

The same flag changes failure handling: without a licence any `ProxyException` from the insert becomes
`_SSOUserAdmissionError` and **blocks the login** (`ui_sso.py:2994-2999`, re-raised at `3743-3744`,
`2120-2121`); with a licence it is logged and the login continues without a user row (§7.6).

### 6.5 `admin_only` UI access

`check_is_admin_only_access` is true only for the string `"admin_only"` (`sso_helper_utils.py:10-15`);
then the role must be `proxy_admin` or `proxy_admin_viewer` (`18-28`), else 401 (`ui_sso.py:4123-4132`).
This runs **after** the user upsert and after the session key row was written.

---

## 7. User resolution and upsert

Entry: `get_user_info_from_db` (`2049-2128`).

### 7.1 Identity derivation

`get_user_email_and_id_from_result` (`3927-3983`):

- `user_email = normalize_email(result.email)`; `user_id = result.id`.
- If `user_id is None`: `user_id = (first_name or "") + (last_name or "")` — concatenated with no separator (`3971-3974`).
- If still blank and there is an email: `user_id = user_email` (`3976-3977`).
- `user_role` = the result's `user_role` (enum → its string value); for generic, a fallback attribute lookup on the result object named by `GENERIC_USER_ROLE_ATTRIBUTE` (`3958-3969`).

With a `custom_sso` handler, `user_defined_values` is whatever the handler returns (`4033-4038`); otherwise
(`4039-4047`):

```python
SSOUserDefinedValues(models=[], user_id=user_id, user_email=user_email,
    max_budget=litellm.max_internal_user_budget, user_role=user_role,
    budget_duration=litellm.internal_user_budget_duration)
```

### 7.2 Lookup order

Candidate ids (`sso_lookup_user_ids`, `2028-2034`): `(alternate_user_id, provider_id)` = (the derived
`user_id` above, `result.id`), non-blank only, **not de-duplicated**. For each, until one hits (`2077-2088`):

```python
get_user_object(user_id=X, user_email=email, email_verified=..., user_id_upsert=False, sso_user_id=X)
```

Note the same value is passed as both `user_id` and `sso_user_id`. `get_user_object` (`auth_checks.py:3159-3301`):

0. **Cache** by `user_id` (`3181-3192`); a hit returns without touching the DB (apart from the email backfill). A negative cache (`DEFAULT_IN_MEMORY_TTL`, default 5 s, `constants.py:623`) suppresses repeat DB lookups for an id just found missing (`3074-3085`, `486`).
1. `UserRepository.resolve_for_auth` → Rust `UserRepository::resolve` (`user_repository.py:157-176`; `rust:repositories/src/user/repository.rs:118-133, 352-383`).

The Rust resolve, exactly:

1. **By id or SSO id, id preferred** (`rust:repositories/src/user/queries/find_user.sql:37-40`):
   ```sql
   WHERE u.user_id = $1 OR u.sso_user_id = $2
   ORDER BY (u.user_id = $1) DESC NULLS LAST
   LIMIT 1
   ```
   So the effective order is **`user_id`, then `sso_user_id`, then email** — not SSO id first.
2. If the row matched by `user_id`, has no `sso_user_id`, and the sign-in's SSO id equals that `user_id` (always true here) and `links_any_user` is off → link it (`repository.rs:363-377`):
   ```sql
   -- link_null_sso_user_id.sql
   UPDATE "LiteLLM_UserTable" SET sso_user_id = $2, updated_at = CURRENT_TIMESTAMP
   WHERE user_id = $1 AND sso_user_id IS NULL
   ```
   A unique violation is treated as "not linked", not an error (`queries.rs:137-141`).
3. If nothing matched → **email** (`resolve_by_email`, `repository.rs:418-463`; `email_match`, `408-414`):
   - only if an email is present and `links_any_user || email_verified != Some(false)` — i.e. **an absent `email_verified` allows the match; only an explicit `false` blocks it**;
   - query (`find_user_by_email.sql:37-40`): `lower(user_email) = lower($1) AND (NOT $2 OR sso_user_id IS NULL) ORDER BY user_id LIMIT 1`, with `$2` (unlinked-only) = `!links_any_user && sso_user_id.is_some()` → here: only rows **never linked** to an SSO id;
   - found → `link_null_sso_user_id(row.user_id, sso_user_id)`; if the link lost a race, re-read by SSO id (`find_user(None, sso_user_id)`);
   - `links_any_user` on: any row with that email matches and the SSO id is overwritten in the background (`set_sso_user_id.sql`, unconditional).
4. No match → Python raises `UserNotFoundError`, caught → `None` (`ui_sso.py:2019-2023`).

After a hit, `_backfill_null_user_email` (`auth_checks.py:3128-3154`) stores the sign-in email on a row with
no email, unless another user holds it (`backfill_user_email.sql`).

### 7.3 Email normalisation and conflicts

- `normalize_email` = `str.lower()` (`ui_sso.py:904-921`). SQL comparisons use `lower()` on both sides; there is **no unique index on `user_email`** (§11).
- Email-taken guard (`_sso_email_taken`, `2037-2046`; `2094-2102`): owner = the resolved user's id, or the new user's id. If the IdP email differs (casefold) from the stored one and `email_belongs_to_another_user` (`lower(user_email) = lower($1) AND user_id <> $2`) is true, then:
  - new user → inserted with `user_email = None`;
  - existing user → its stored email is kept.
  A failed check counts as taken. `LITELLM_EMAIL_FALLBACK_LINKS_ANY_USER=true` makes it never taken.
- The session JWT still carries the IdP email (`4168`), even when it was not stored.

### 7.4 Existing user — columns written on update

`upsert_sso_user` (`3706-3753`) → `update_many(where={"user_id": id}, data=_build_sso_user_update_data(...))` (`2170-2205`):

| Column | Written when |
|---|---|
| `user_email` | **always** — the normalised IdP email (or the stored one if taken). If the IdP sent no email this is `None`; whether Prisma then nulls the column — **UNVERIFIED** |
| `user_alias` | only if the stored alias is empty and the IdP gives one: `display_name` unless it equals the id, else `"first last"` (`_get_sso_user_alias`, `2152-2167`) |
| `user_role` | only if the result is a `CustomOpenID` with a valid role (so never for Google) |
| `sso_user_id` | not here — only by the resolve step (§7.2) |

Nothing else (budgets, models, teams, metadata) is touched on update. A cached user row is not refreshed by this write.

### 7.5 New user — insert

`insert_sso_user` (`2923-2999`):

1. `default_internal_user_params` (if set) is merged with `dict.update` — it **overwrites** the SSO-derived values, except that a valid SSO role is restored afterwards (`2949-2962`).
2. If the role is `internal_user` and `max_budget` / `budget_duration` are unset → `litellm.max_internal_user_budget` / `litellm.internal_user_budget_duration` (`2965-2969`).
3. Role still `None` → `internal_user_viewer` (`2971-2972`).
4. Calls `new_user` as a synthetic `proxy_admin` with:
   ```python
   SSONewUserRequest(user_id=<id>, user_email=normalize_email(<email>), user_alias=_get_sso_user_alias(result),
       user_role=<role>, max_budget=<...>, budget_duration=<...>, sso_user_id=<id>, auto_create_key=False,
       metadata={"auth_provider": result.provider})
   ```
   `user_id == sso_user_id` for every SSO-created user.

`new_user` (`iue.py:576-793`): duplicate id → 409, duplicate email (case-insensitive) → 409
(`316-356`, `658-659`); licence check (§6.4); `_update_internal_new_user_params` applies
`default_internal_user_params` again for keys that are missing/`None` or an empty `models` list, unless the
role is `proxy_admin` (`280-307`); then `generate_key_helper_fn(request_type="user", table_name="user", …)`,
which writes only the user row.

Columns in the insert (`user_data`, `kme.py:5785-5814`): `user_id`, `user_email`, `user_alias`, `user_role`,
`max_budget`, `budget_duration`, `budget_reset_at` (derived from the duration), `sso_user_id`, `metadata`,
`spend = 0.0`, `models`, plus `team_id`, `organization_id`, `max_parallel_requests`, `tpm_limit`, `rpm_limit`,
`allowed_cache_controls`, `object_permission_id` (from defaults or `None`). Written with
`allow_existing_user=False` → `table.create` (unique conflict → 409, `utils.py:6356-6362`), or the capped
transaction of §6.4.

**Default teams**: `check_if_default_team_set()` (`iue.py:478-499`) reads `default_internal_user_params["teams"]`
— a list of team ids, or of `{team_id, max_budget_in_team, user_role}`. Each is joined through
`team_member_add` as `proxy_admin`; every error is suppressed (`502-523`).

### 7.6 Concurrent inserts and failure modes

`_insert_sso_user_or_find_concurrent_insert` (`3028-3045`): on **any** exception from the insert, read the
user by `user_id` on the writer connection; if it now exists (another request won), join any default teams
it is missing (`_default_teams_not_joined`, `3019-3025`) and return it; otherwise re-raise.

What happens to a re-raised error:
- `_SSOUserAdmissionError` (no licence) → login fails with the error's status.
- Anything else → `upsert_sso_user` logs and returns `None` (`3745-3753`); `get_user_info_from_db` likewise logs "[Non-Blocking]" and returns `None` (`2122-2128`). **The login then continues with no user row**: role falls back to the SSO role or `internal_user_viewer`, and a session key is still issued for that `user_id`.
- Exception: with a custom handler that returned no usable `user_id` (`resolved_by_database_only`, `2058-2061`), a DB-unavailable error is fatal (500).

DB-level races are covered by the conditional link update, the `sso_user_id` unique constraint, and the
Rust insert's `ON CONFLICT DO NOTHING` + re-read (`insert_user.sql:58`; `repository.rs:300-330` — used by
the JWT path, not by this insert).

---

## 8. Role determination

### 8.1 Valid values

`LitellmUserRoles` (`litellm/types/proxy/auth/user_roles.py:5-41`): `proxy_admin`, `proxy_admin_viewer`,
`org_admin`, `internal_user`, `internal_user_viewer`, `team`, `customer`.

- `is_valid_litellm_user_role` (`types.py:48-62`) accepts **any of the seven**, case-insensitively.
- Hierarchy used for "highest privilege" (`types.py:17-22`): `proxy_admin` > `proxy_admin_viewer` > `internal_user` > `internal_user_viewer`. Unranked roles resolve alphabetically (`25-45`).
- `get_litellm_user_role` (`73-93`): a string → that role or `None`; a list/tuple → highest-privilege valid entry.
- `_should_use_role_from_sso_response(role)` (`ui_sso.py:2131-2142`): `role is not None and is_valid_litellm_user_role(role)`.

### 8.2 Where an IdP role comes from

| Provider | Source | Lines |
|---|---|---|
| Generic, step A | `role_mappings` (if `provider.lower() in ["generic", "okta"]`): groups at `group_claim` in userinfo → `determine_role_from_groups`; no groups → `default_role` | `1353-1385` |
| Generic, step B (only if A gave `None`) | `get_litellm_user_role(userinfo[GENERIC_USER_ROLE_ATTRIBUTE])` | `1388-1398` |
| Generic, step C (only if still `None`) | the access-token JWT, §4.5 | `1020-1062` |
| Microsoft | id_token app roles, §5.1.1 | `4824-4828` |
| Google | none | — |
| Custom handler | `user_defined_values["user_role"]` it returns | `4036` |

`determine_role_from_groups` (`924-967`):

```python
if not role_mappings.roles:
    return role_mappings.default_role
for role in LITELLM_USER_ROLE_HIERARCHY:            # highest first
    if role in role_mappings.roles:
        role_groups = role_mappings.roles[role]
        if isinstance(role_groups, list) and user_groups_set.intersection(set(role_groups)):
            return role
return role_mappings.default_role
```

Only the four hierarchy roles can be mapped. `RoleMappings` = `{provider, group_claim, default_role?, roles: {role: [group, …]}}`
(`types/…/ui_sso.py:73-92`). Group claim parsing: list → strings; comma-separated string → trimmed parts;
other scalar → single string.

### 8.3 Precedence, end to end

1. IdP role per §8.2 → `user_defined_values["user_role"]`.
2. Upsert (§7.4/§7.5): existing user's DB role is overwritten only by a valid role on a `CustomOpenID`; a new user gets the valid SSO role, else `default_internal_user_params.user_role`, else `internal_user_viewer`.
3. `_sync_user_role_from_jwt_role_map` (`2208-2254`) — only when `litellm_jwtauth.sync_user_role_and_teams` and `jwt_litellm_role_map` are set. Claims = `access_token_payload or received_response` (`4076`). The first map entry whose glob matches any string in the `roles_jwt_field` list wins (`rust:gateway-auth-core/src/identity/jwt/claims.rs`, `litellm_role`). A match **overrides** `user_defined_values["user_role"]`, updates the DB row if different, and refreshes the cache.
4. `apply_user_info_values_to_sso_user_defined_values` (`2257-2287`):
   ```python
   if _should_use_role_from_sso_response(sso_role):   # keep SSO role
       ...
   elif user_info is None or user_info.user_role is None:
       user_defined_values["user_role"] = "internal_user_viewer"
   else:
       user_defined_values["user_role"] = user_info.user_role      # DB role
   ```
   Also sets `user_id` to the DB row's id and copies the DB row's `models`.
5. `PROXY_ADMIN_ID` (`check_and_update_if_proxy_admin_id`, `2290-2308`, called at `4116-4119`): if the env value equals the session's `user_id`, the role becomes `proxy_admin` and the DB row is updated (`update where user_id`).

Summary: **`PROXY_ADMIN_ID` > `jwt_litellm_role_map` > valid IdP role (role mappings / role claim / app roles / custom handler) > DB role > `internal_user_viewer`.**

The role is not stored on the session key row; it lives on the user row and in the session JWT.

---

## 9. Team sync

### 9.1 Which team ids a login claims

Generic (`generic_response_convertor`, `1317-1347`), accumulated in this order:

1. If `sso_jwt_handler` exists: `get_all_jwt_team_ids` with `team_ids_jwt_field = ui_access_mode.sso_group_jwt_field`.
2. If DB `team_mappings.team_ids_jwt_field` is set: the list at that path. **Else**: `jwt_handler.get_all_jwt_team_ids` using `litellm_jwtauth.team_ids_jwt_field` (plural) then `team_id_jwt_field` (singular, de-duplicated).
3. If the list is still empty after the convertor: the `sso_group_jwt_field` claim of the access token (§4.5).

`TeamMappings` = `{team_ids_jwt_field?: str}` (`types/…/ui_sso.py:95-106`) — it names a claim; there is no
group-name → team-id translation table. A group value *is* the team id.

Claim reading (`rust:gateway-auth-core/src/identity/jwt/claims.rs`, `team_ids` / `all_team_ids`): a
non-empty string → one id; an array → its id-like items; anything else → none.

`team_id_to_upsert` (`1339-1347`): the non-blank string at `team_id_jwt_field`, only when
`general_settings.enable_jwt_auth is True` and `litellm_jwtauth.team_id_upsert`. Kept out of `team_ids` so
the restricted-group check sees only claimed groups.

Microsoft: `team_ids` = Graph group object ids (§5.1.2). Google: none.

### 9.2 Applying memberships

`add_user_to_teams_from_sso_response` (`3755-3774`) → `add_missing_team_member` (`1954-1986`); skipped when
there is no user row or the result is not a `CustomOpenID`.

```python
held_teams = frozenset(user_info.teams or ())
claimed_teams = sso_teams if team_id_to_upsert is None else (*sso_teams, team_id_to_upsert)
missing_teams = tuple(t for t in dict.fromkeys(claimed_teams) if t not in held_teams)
existing = await existing_team_ids(missing_teams)       # one IN query, writer; None on error
teams_to_add = missing_teams if existing is None else tuple(
    t for t in missing_teams if t in existing or t == team_id_to_upsert)
for team_id in teams_to_add:
    if team_id == team_id_to_upsert and (existing is None or team_id not in existing):
        await _create_sso_team_or_warn(team_id, create_team)
    await add_team_member(team_id, user_info)
```

- Additive only — **memberships are never removed** when a group disappears from the claim.
- Claimed ids that are not existing teams are dropped silently.
- Joins are sequential, in claim order, as `Member(user_id, role="user")` through `team_member_add` called as a synthetic `proxy_admin`; each failure is swallowed (`1902-1915`).
- If the existence lookup itself fails, every claimed id is attempted.

What a join writes (shape taken from the Rust repository that mirrors it,
`rust:repositories/src/team_membership/`; the Python `team_member_add` in `team_endpoints.py` was not read —
**UNVERIFIED** that it is identical): append `{user_id, user_email, role}` to
`LiteLLM_TeamTable.members_with_roles`, append the team id to `LiteLLM_UserTable.teams`, and insert a
`LiteLLM_TeamMembership (user_id, team_id, budget_id)` row.

### 9.3 Auto-create rules

| Trigger | Team created | Source |
|---|---|---|
| `team_id_to_upsert` names a missing team | `get_team_object(team_id, check_db_only=True, team_id_upsert=True)`; a failure is a warning and the join is still attempted | `1931-1951` |
| Microsoft with `MICROSOFT_SERVICE_PRINCIPAL_ID` | one team per group assigned to the enterprise app, id = group object id, alias = display name, `default_team_params` applied | §5.1.3 |
| Any other claimed group | never created | `1977-1982` |

---

## 10. Session issuance

### 10.1 The UI session key row

Created on **every** successful login by `generate_key_helper_fn` (`ui_sso.py:4094-4110`; `kme.py:5648-5980`):

```python
generate_key_helper_fn(request_type="key", duration=LITELLM_UI_SESSION_DURATION,
    key_max_budget=litellm.max_ui_session_budget, aliases={}, config={}, spend=0,
    team_id="litellm-dashboard", models=user_defined_values["models"],
    user_id=_require_sso_user_id(user_defined_values["user_id"]),
    user_email=..., user_role=..., max_budget=..., budget_duration=..., table_name="key")
```

- Plaintext key: `"sk-" + secrets.token_urlsafe(LENGTH_OF_LITELLM_GENERATED_KEY)` (`kme.py:5730`; default 16 bytes, `constants.py:2117`).
- Stored in `LiteLLM_VerificationToken` with `token = sha256_hex(plaintext)` (`utils.py:7108-7131`, `9040-9046`), via upsert-create.
- `expires = now(UTC) + duration` (`kme.py:5736-5737`); default 24 h.
- `team_id = "litellm-dashboard"` — the marker for UI session keys (`constants.py:1932`).
- `max_budget = 1.0` USD by default; `user_id`; `models` = the DB user's models or `[]`; `spend = 0`; `key_name` = abbreviated key; JSON columns `{}`.
- `table_name="key"` means **no user row is written here**; the `user_email`, `user_role`, `max_budget`, `budget_duration` arguments are unused in this call.

### 10.2 The session JWT

`ReturnedUITokenObject` (`litellm/types/proxy/ui_sso.py:6-20`; built at `ui_sso.py:4165-4176`) plus `exp`:

| Claim | Value |
|---|---|
| `user_id` | the key's `user_id` |
| `key` | **the plaintext `sk-…` session key** |
| `user_email` | the IdP email (lower-cased), may be `null` |
| `user_role` | final role, default `internal_user_viewer` |
| `login_method` | `"sso"` |
| `premium_user` | bool |
| `auth_header_name` | `general_settings.litellm_key_header_name` or `"Authorization"` |
| `disabled_non_admin_personal_key_creation` | bool |
| `server_root_path` | `SERVER_ROOT_PATH` or `""` |
| `password_reset_required` | `false` |
| `exp` | now + `LITELLM_UI_SESSION_DURATION`, unix seconds |

Signing (`login_utils.py:495-515`):

```python
claims = {**returned_ui_token_object, "exp": _ui_session_exp_timestamp()}
return jwt.encode(claims, master_key, algorithm="HS256")
```

Key = the proxy **master key**; algorithm **HS256**; no `iat`, `iss`, `aud`, `jti`. The payload is signed,
not encrypted.

How it is consumed:
- Per the comment at `ui_sso.py:3233-3236` the dashboard reads the cookie from JavaScript and uses the
  embedded key as its bearer credential; the dashboard source was not read — **UNVERIFIED**. Ordinary API
  authorisation therefore rests on the `sk-…` key row, not on the JWT.
- One server-side reader of the cookie exists, `session_identity_from_cookie`
  (`litellm/proxy/mcp_server/byok_oauth_endpoints.py:108-148`): `jwt.decode(token, master_key,
  algorithms=["HS256"], options={"require": ["exp"]})`, rejects `type == "byok_session"`, requires
  `login_method in ("sso", "username_password")` and a non-empty string `user_id`, returns
  `(user_id, key)`. `_session_key_is_live` / `live_browser_session` (`154-215`) then re-resolve the embedded
  key against the DB, because the JWT alone stays valid until `exp` after a logout. This is what
  `/sso/key/generate` uses for its "already signed in" check (`ui_sso.py:1274-1278`).
- The docstring there names `POST /session/logout` and password change as what revokes the session key;
  those handlers were not read — **UNVERIFIED**.

### 10.3 `EXPERIMENTAL_UI_LOGIN`

When truthy (`4148-4163`), the `key` claim is replaced by an encrypted bearer token carrying a
`UserAPIKeyAuth` (`token="ui-token"`, `team_id="litellm-dashboard"`, role, `rpm_limit=100`, fixed
**10-minute** expiry), sealed with `encrypt_bearer_token` (`auth_checks.py:4275-4307`). The DB key row of
§10.1 has already been created.

### 10.4 Expiry and cleanup of session keys

- Expiry is enforced by the key's `expires` column at request time (normal key auth; not traced here).
- Deletion is a separate, **opt-in** job: `LITELLM_EXPIRED_UI_SESSION_KEY_CLEANUP_ENABLED=true` schedules `ExpiredUISessionKeyCleanupManager.cleanup_expired_keys` every `…_INTERVAL_SECONDS` (default 86400) (`proxy_server.py:12237-12267`).
- It selects `team_id = "litellm-dashboard" AND expires < now`, at most `…_BATCH_SIZE` (default 1000) per run, deletes them through the normal key-deletion path, and uses a Redis pod lock so one pod runs it (`expired_ui_session_key_cleanup_manager.py:54-120, 154-165`).
- Default off → expired session rows accumulate, one per login.
- A new login does not revoke earlier session keys.

### 10.5 Cookie and final redirect

`set_session_token_cookie` (`ui_sso.py:3230-3245`):

```python
response.set_cookie(key="token", value=jwt_token,
    secure=IPAddressUtils.is_request_https(request), httponly=False, samesite="lax")
```

- Name `token`; **not HttpOnly**; `SameSite=Lax`; no `Max-Age`/`Expires` (session cookie); default path.
- `Secure` (`ip_address_utils.py:200-227`): `PROXY_BASE_URL` scheme if set → else `X-Forwarded-Proto` only when the direct peer is a configured trusted proxy → else the request scheme.

Redirect, all **303**:

| Case | Location | Cookies |
|---|---|---|
| no honoured `return_to` | `get_custom_url(base, "ui/")` + `?login=success` | set `token`; expire a rejected `litellm_cp_return_to` (`4195-4197`, `3294-3301`) |
| relative `return_to` | the path | set `token`; delete `litellm_cp_return_to` (`3202-3206`) |
| control-plane `return_to` | `return_to?login=success&code=<one-time>` | delete `litellm_cp_return_to`; no `token` (`3208-3222`) |

`sso_state` and `litellm_oauth_state` are never cleared; they expire on their own.

---

## 11. Tables (`litellm/proxy/schema.prisma`)

### `LiteLLM_UserTable` (`499-539`)

| Column | Type | SSO use |
|---|---|---|
| `user_id` | `String @id` | = IdP subject for SSO-created users |
| `sso_user_id` | `String? @unique` | link target; the only uniqueness guard besides the PK |
| `user_email` | `String?` | **no unique constraint, no index**; compared with `lower()` |
| `user_alias` | `String?` | filled once from the IdP display name |
| `user_role` | `String?` | role |
| `teams` | `String[] @default([])` | team ids, appended on join |
| `models` | `String[]` | copied to the session key |
| `metadata` | `Json @default("{}")` | `{"auth_provider": …}` on insert; `scim_active` read by the seat count |
| `max_budget`, `budget_duration`, `budget_reset_at`, `spend` | | set on insert from defaults |
| `team_id`, `organization_id`, `object_permission_id`, `max_parallel_requests`, `tpm_limit`, `rpm_limit`, `allowed_cache_controls`, `policies`, `model_spend`, `model_max_budget`, `budget_limits`, `rollover_*` | | defaults only |
| `password`, `password_reset_required`, `last_breach_check_at` | | untouched by SSO |
| `created_at`, `updated_at` | `DateTime?` | |

### `LiteLLM_SSOConfig` (`1756-1761`)

`id String @id @default("sso_config")`, `sso_settings Json`, `created_at`, `updated_at`. Single row; see §2.4.

### `LiteLLM_InvitationLink` (`1044-1060`)

`id`, `user_id`, `is_accepted`, `accepted_at`, `expires_at`, `created_at`, `created_by`, `updated_at`,
`updated_by` (three FKs to the user table). **Not touched by the SSO flow** — `ui_sso.py` contains no
reference to invitations; they belong to the password/onboarding path.

### `LiteLLM_VerificationToken` (`709-774`) — session key

Columns written for a session: `token` (PK, SHA-256 hex), `key_name`, `expires`, `models`, `aliases`,
`config`, `spend`, `max_budget`, `user_id`, `team_id` (`"litellm-dashboard"`), `metadata`, `permissions`,
`model_max_budget`, `budget_fallbacks`, `allowed_routes`, `access_group_ids`, `router_settings`.
Indexes used by cleanup: `@@index([team_id])`.

### Team tables, as far as SSO touches them

- `LiteLLM_TeamTable` (`381-421`): `team_id` (PK), `team_alias`, `members_with_roles Json`, `models`, budget/limit columns from `default_team_params`. SSO reads `team_id` (existence) and, when it creates a team, writes id + alias + defaults.
- `LiteLLM_TeamMembership` (`1011-1021`): `user_id`, `team_id` (composite PK), `spend`, `total_spend`, `budget_id`.

---

## 12. Security: what a port must keep, and where the original is weak

### 12.1 Checks to carry over

1. **Open-redirect protection for `return_to`** — the relative-path rule (single leading `/`, no `//`, no backslash, no control chars/space/DEL) and the exact-origin match against `control_plane_url` (§3.4), validated at both ends.
2. **`return_to` integrity** — AEAD-sealed in an `HttpOnly` cookie with the purpose prefix as AAD, 10-minute lifetime, cleared after use, rejected values expired.
3. **Cross-origin hand-off without a token in the URL** — one-time 32-byte code, 60 s TTL, deleted on first redemption.
4. **State bound to the browser, constant-time compare** — the PKCE branch's `litellm_oauth_state` check (`1757-1765`).
5. **PKCE verifier kept server-side**, keyed by state, 10-minute TTL, removed after a successful login.
6. **IdP error handling** — `error` on the callback → 401 before anything else.
7. **Token response validation** (PKCE path) — 200, JSON object, non-empty string `access_token`.
8. **Bearer fields never taken from userinfo over the token response**, and stripped from anything echoed back (`_OAUTH_TOKEN_FIELDS`).
9. **Google `email_verified` required.**
10. **Microsoft Graph error body rejected** rather than mapped to an empty identity.
11. **Non-blank user id required** twice (before lookup, before key issue).
12. **Email linking guards** — an explicit `email_verified=false` blocks it; only never-linked rows match; the link is a conditional `UPDATE … WHERE sso_user_id IS NULL`; `sso_user_id` is unique; a lost race re-reads instead of overwriting.
13. **Email-taken guard** — never store an email another user holds.
14. **Admission gates** — allowed domains, restricted SSO group, `admin_only`.
15. **`Secure` cookie decision that cannot be spoofed** — declared public URL, then forwarded proto only from a trusted peer, then the wire scheme.
16. **SSO secrets encrypted at rest** in `LiteLLM_SSOConfig`.
17. **Bounded session** — JWT `exp` and key `expires` from one duration; session key stored hashed.
18. **Required-config failures are explicit 500s** naming the missing variable, at both endpoints.

### 12.2 Weak spots — exactly what the code does

1. **Google and Microsoft browser logins send no `state` at all.** `cli_state` is `None`, fastapi-sso 0.19.0 does not require state, no cookie is set, nothing is checked (`ui_sso.py:3413, 3438`; `fsso:base.py:338-346, 406-414`). No login-CSRF protection on those two providers.
2. **Generic non-PKCE state is only checked if the browser happens to send the `sso_state` cookie.** Missing cookie → accepted. The cookie has no `HttpOnly`, no `Secure`, and the compare is not constant-time (`fsso:base.py:409-414`).
3. **`GENERIC_CLIENT_STATE` makes the state a fixed, public value**, and under PKCE all concurrent logins then share one cache key `pkce_verifier:<state>` (`3653-3655`, `3552`).
4. **PKCE cache miss silently downgrades** to the non-PKCE branch unless `PKCE_STRICT_CACHE_MISS=true`, dropping the strict state check (`4368-4378`, `1748` vs `1817`).
5. **No token is ever cryptographically validated.** Every decode is `jwt.decode(..., options={"verify_signature": False})`: `ui_sso.py:1000` (access token → roles/teams), `1074` (id/access token claims), `4677` (id_token as identity), `4919` (Microsoft app roles), `http_sso.py:174`. No JWKS, no `iss`/`aud`/`exp` check, and **no `nonce`** is sent or checked. Trust rests solely on having received the tokens over the back-channel from the configured token endpoint.
6. **Plain-HTTP IdP endpoints are permitted**: `allow_insecure_http=True` for Microsoft and generic (`3430`, `3495`, `1724`, `4801`), which sets `OAUTHLIB_INSECURE_TRANSPORT=1` process-wide (`fsso:base.py` `__init__`). Combined with (5), an `http://` token endpoint removes the only trust anchor.
7. **Identity falls back to unverified id_token claims** whenever userinfo is unreadable (`1136-1156`, `4675-4691`).
8. **Roles and teams are taken from an unverified access-token JWT** (`970-1066`), including `proxy_admin`.
9. **Account linking by email when `email_verified` is absent.** Only an explicit `false` blocks it (`repository.rs:408-414`). Microsoft never sets the flag and uses `userPrincipalName`/`mail`; generic reads only a top-level `email_verified`. Anyone the IdP reports with an email equal to a pre-created, never-linked user row — including an admin row — is bound to that row.
10. **User id fallbacks**: `first_name + last_name` with no separator, then the email (`3971-3977`); the generic default id attribute is the mutable `preferred_username` (`1298`). Collisions and renames map to the wrong or a new account.
11. **`PROXY_ADMIN_ID` promotion is a string match on `user_id`** (`2295-2306`), and that id can come from an IdP-controlled, mutable attribute (10).
12. **`ALLOWED_EMAIL_DOMAINS` is skipped when the IdP returns no email**, and entries are compared verbatim (no trim, no lower-casing) (`3939-3948`).
13. **User provisioning fails open.** Lookup/insert errors are logged as "[Non-Blocking]" and a session is still issued for an id with no user row (`2122-2128`, `3745-3753`) — except on the unlicensed path, where they block.
14. **Authorisation after side effects**: the `admin_only` rejection happens after the user row was written and a session key created (`4094-4132`).
15. **The session cookie is readable by JavaScript and contains the plaintext API key** (`httponly=False`, `key` claim, signed not encrypted) (`3239-3245`, `4165-4180`). Any XSS on the origin yields a working key.
16. **The JWT is signed with the master key**, i.e. the same secret that is the root API credential (`4180`; `login_utils.py:515`).
17. **Expired session keys are not deleted by default, and a new login does not revoke earlier ones** (§10.4); each login adds a row. The signed JWT itself cannot be revoked before `exp`, which is why the one server-side cookie reader re-checks the embedded key (§10.2).
18. **Error bodies leak**: the restricted-group 403 includes the user's groups and the received IdP claims (`3805`); token-exchange errors include up to 500 chars of the IdP response (`4567`); PKCE errors include the state.
19. **Any of the seven role names is accepted from the IdP**, including `org_admin`, `team`, `customer` (`types.py:48-62`).
20. **Team sync never removes** memberships, and Microsoft group fetch failure returns `[]` rather than failing (`4996-4998`): fail-open for de-provisioning.
21. **`/sso/callback` ignores `DISABLE_ADMIN_UI`**, and neither endpoint is rate-limited.
22. **`GENERIC_SSO_HEADERS` go to both the token and userinfo endpoints** (`1728`, `1805`, `4585`).
23. **Cached user rows** can make the lookup return a stale row and skip the DB, and the update of §7.4 does not refresh the cache (`auth_checks.py:3181-3192`).

---

## 13. LiteLLM's own Rust rewrite (`litellm/rust/crates/`)

Searched `tree.txt` under `litellm/rust/` for `sso|oidc|oauth|cookie|ui_session|login|pkce|invitation`.
Only these matched: `repositories/src/user/queries/link_null_sso_user_id.sql`, `…/set_sso_user_id.sql`,
`secrets/src/oidc.rs` (+ its test) and `secrets-hashicorp/src/cert_login.rs` (the last two are upstream
secret/credential fetching by name; not read — **UNVERIFIED**).

**There is no Rust implementation of the browser SSO flow.** No crate has `/sso/key/generate` or
`/sso/callback`, an OAuth authorization-code/PKCE client, state or `return_to` handling, any Google /
Microsoft / generic provider code, group → role mapping, the UI session JWT or cookie, session key
creation or cleanup, `LiteLLM_SSOConfig` reading, or the 5-user cap. The `gateway` crate serves the
inference path (`src/admit`, `src/callbacks`, `src/middleware`).

What does exist and is reusable — the **user-resolution data layer**, which the Python SSO flow already
calls in production through the PyO3 bridge:

| File(s) | Covers | Completeness |
|---|---|---|
| `repositories/src/user/repository.rs` (463 lines) | `SignIn {user_id, sso_user_id, user_email, email_verified, links_any_user}`; `resolve` / `resolve_sign_in` / `find` (id → SSO id → email, with linking); `email_belongs_to_another_user`; `backfill_email[_returning]`; `set_role`; `insert` with `NewUserDefaults` and `Inserted::{Created, Conflict}` | Complete for lookup, linking, email backfill, role set, race-safe insert. This **is** the lookup of §7.2. The `insert` here is the JWT-path (`user_id_upsert`) insert; the SSO path inserts through Python/Prisma (§7.5) |
| `repositories/src/user/queries.rs` (1297 lines) + `queries/*.sql` (10 files) | the SQL quoted in §7; `User` row type (no password hash; includes organisation memberships) | Complete; ~22 database tests inline (e.g. `sso_link_only_fills_an_empty_slot`, `sso_link_to_a_held_id_is_refused`, `user_by_email_takes_the_lowest_id_of_a_shared_email`, `a_sign_in_that_loses_the_link_race_gets_the_user_that_won`, `insert_stores_an_email_only_while_no_other_user_holds_it`) |
| `python-bridge/src/db_repository/user.rs` | `RustUserRepository` pyclass: `resolve`, `email_belongs_to_another_user`, `backfill_email`, `set_role`, `insert` | Thin bridge; how Python reaches the above (`user_repository.py:157-232`) |
| `auth-store/src/user.rs` (225 lines) | `UserDatabase`: `user`, `sign_in` (returns `SsoLink` + `owes_email`), `found`, `insert`, `backfill_email`, `set_role`, mapped to the auth-cache `UserEntry` | Complete wrapper for the gateway's auth cache |
| `gateway-auth-core/src/identity/jwt/user.rs` | `resolve_user` for **bearer-JWT API auth** (lookup with `sso_user_id = user_id`, optional upsert) | API-request JWT path, not browser login |
| `gateway-auth-core/src/identity/jwt/claims.rs` (815 lines) | claim mapping: `team_ids`, `all_team_ids`, `team_id`, `litellm_role` (`jwt_litellm_role_map` with glob match), `rbac_role`, trusted-issuer normalised claims | Complete; used by `ui_sso.py` via `ClaimReading` (`litellm/proxy/auth/jwt.py:230-252` → `python-bridge/src/auth/jwt.rs`) for §8.3 step 3 and §9.1 |
| `gateway-auth-core/src/authn/jwt/userinfo.rs` | `oidc_userinfo`: cached userinfo fetch for JWT auth | Not the SSO callback's userinfo call |
| `repositories/src/team/` | team read; insert under `team_id_upsert` (`insert_team.sql`) | Covers the auto-create of §9.3 row 1 |
| `repositories/src/team_membership/` (457-line repository) | `add_member` / `add_member_as` / `remove_member`: advisory lock `pg_advisory_xact_lock(hashtext(team_id))`, roster JSON append, `user.teams` append, membership row | Covers the join of §9.2 |
| `auth`, `auth-types`, `auth-aws`, `auth-azure`, `auth-gcp` | credentials for **upstream LLM providers** | Unrelated to user login despite the name |

Not present anywhere in Rust: `determine_role_from_groups`, `RoleMappings`/`TeamMappings` handling,
`generic_response_convertor`, Microsoft Graph calls, `_build_sso_user_update_data` (the existing-user
update), `insert_sso_user` semantics (alias, `auth_provider` metadata, default teams), and all of §1–§6, §10.
