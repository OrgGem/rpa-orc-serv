//! OIDC Authorization Code + PKCE (S256), Refresh Token, ROPC, UserInfo, EndSession, and Browser Login UI.

use super::{
    Issuer, OAuthError, Provider, credentials, no_cache, serialize_audiences,
    sql::{self, AuthenticatedUser, InteractiveClient},
};
use crate::access_validation;
use axum::{
    Json,
    extract::{Form, RawQuery, State, rejection::FormRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use jsonwebtoken::{Algorithm, Header, decode, decode_header, encode};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;
use uuid::Uuid;

const SESSION_COOKIE: &str = "uipath_id_sid";
const AUTH_CODE_TTL_SECS: u64 = 300;
const REFRESH_TTL_SECS: u64 = 86_400;
const SESSION_TTL_SECS: u64 = 28_800;
const MAX_STORE_ENTRIES: usize = 4096;

#[derive(Default)]
pub(super) struct OidcStore {
    codes: HashMap<String, AuthCodeEntry>,
    refresh_tokens: HashMap<String, RefreshEntry>,
    sessions: HashMap<String, SessionEntry>,
}

#[derive(Clone)]
struct AuthCodeEntry {
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    nonce: Option<String>,
    user: AuthenticatedUser,
    granted_scopes: Vec<String>,
    expires_at: u64,
}

#[derive(Clone)]
struct RefreshEntry {
    client_id: String,
    user: AuthenticatedUser,
    granted_scopes: Vec<String>,
    expires_at: u64,
}

#[derive(Clone)]
struct SessionEntry {
    user: AuthenticatedUser,
    expires_at: u64,
}

impl OidcStore {
    fn prune(&mut self, now: u64) {
        if self.codes.len() >= MAX_STORE_ENTRIES {
            self.codes.retain(|_, v| v.expires_at > now);
        }
        if self.refresh_tokens.len() >= MAX_STORE_ENTRIES {
            self.refresh_tokens.retain(|_, v| v.expires_at > now);
        }
        if self.sessions.len() >= MAX_STORE_ENTRIES {
            self.sessions.retain(|_, v| v.expires_at > now);
        }
    }

    fn create_session(&mut self, user: AuthenticatedUser, now: u64) -> String {
        self.prune(now);
        let sid = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        self.sessions.insert(
            sid.clone(),
            SessionEntry {
                user,
                expires_at: now + SESSION_TTL_SECS,
            },
        );
        sid
    }

    fn get_session(&mut self, sid: &str, now: u64) -> Option<AuthenticatedUser> {
        let entry = self.sessions.get(sid)?.clone();
        if entry.expires_at <= now {
            self.sessions.remove(sid);
            return None;
        }
        Some(entry.user)
    }

    fn delete_session(&mut self, sid: &str) {
        self.sessions.remove(sid);
    }

    fn create_code(&mut self, entry: AuthCodeEntry, now: u64) -> String {
        self.prune(now);
        let code = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        self.codes.insert(code.clone(), entry);
        code
    }

    fn take_code(&mut self, code: &str, now: u64) -> Option<AuthCodeEntry> {
        let entry = self.codes.remove(code)?;
        (entry.expires_at > now).then_some(entry)
    }

    fn create_refresh(&mut self, entry: RefreshEntry, now: u64) -> String {
        self.prune(now);
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        self.refresh_tokens.insert(token.clone(), entry);
        token
    }

    fn take_refresh(&mut self, token: &str, now: u64) -> Option<RefreshEntry> {
        let entry = self.refresh_tokens.remove(token)?;
        (entry.expires_at > now).then_some(entry)
    }
}

pub(super) fn new_store() -> Mutex<OidcStore> {
    Mutex::new(OidcStore::default())
}

fn unix_now() -> Result<u64, OAuthError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| OAuthError("server_error"))
}

fn parse_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    for value in headers.get_all(header::COOKIE).iter() {
        let Ok(raw) = value.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some((k, v)) = pair.trim().split_once('=') else {
                continue;
            };
            if k.trim() == name {
                let v = v.trim();
                if !v.is_empty() {
                    return Some(v.to_owned());
                }
            }
        }
    }
    None
}

fn parse_tenant_from_acr(acr_values: Option<&str>) -> Option<String> {
    let raw = acr_values?;
    for token in raw.split_whitespace() {
        if let Some(t) = token
            .strip_prefix("tenant:")
            .or_else(|| token.strip_prefix("tenantName:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(t.to_owned());
        }
    }
    None
}

fn is_loopback_url(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost"
        || bare
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn redirect_uri_allowed(client: &InteractiveClient, candidate: &str, post_logout: bool) -> bool {
    let Ok(parsed) = Url::parse(candidate) else {
        return false;
    };
    if parsed.fragment().is_some()
        || !matches!(parsed.scheme(), "https" | "http")
        || (parsed.scheme() == "http" && !is_loopback_url(&parsed))
    {
        return false;
    }
    let list = if post_logout {
        &client.post_logout_redirect_uris
    } else {
        &client.redirect_uris
    };
    if list.iter().any(|u| u.eq_ignore_ascii_case(candidate)) {
        return true;
    }
    // Allow local/loopback SPA ports for the built-in 23.4 PKCE client (`Orchestrator.PKCEOpenId`).
    if client.client_id == "744bb958-ae15-4d8d-8a0a-9d480d73e00d" && is_loopback_url(&parsed) {
        let p = parsed.path();
        return if post_logout {
            p == "/" || p == "/oidc/logout" || p == "/oidc/logout/"
        } else {
            p == "/oidc/login" || p == "/oidc/login/" || p == "/"
        };
    }
    false
}

fn authorize_scopes(
    client: &InteractiveClient,
    requested: Option<&str>,
) -> Result<Vec<String>, OAuthError> {
    let mut seen = BTreeSet::new();
    let mut granted = Vec::new();
    match requested {
        None | Some("") => {
            for s in client
                .identity_scopes
                .iter()
                .chain(client.api_scopes.keys())
            {
                if seen.insert(s.clone()) {
                    granted.push(s.clone());
                }
            }
        }
        Some(raw) => {
            for scope in raw.split_whitespace() {
                if !client.identity_scopes.contains(scope) && !client.api_scopes.contains_key(scope)
                {
                    return Err(OAuthError("invalid_scope"));
                }
                if seen.insert(scope.to_owned()) {
                    granted.push(scope.to_owned());
                }
            }
        }
    }
    if granted.is_empty() {
        return Err(OAuthError("invalid_scope"));
    }
    Ok(granted)
}

#[derive(Default, Deserialize)]
struct AuthorizeParams {
    response_type: Option<String>,
    client_id: Option<String>,
    redirect_uri: Option<String>,
    scope: Option<String>,
    state: Option<String>,
    nonce: Option<String>,
    code_challenge: Option<String>,
    code_challenge_method: Option<String>,
    prompt: Option<String>,
    acr_values: Option<String>,
    tenant: Option<String>,
}

fn parse_authorize_params(query: &str) -> Result<AuthorizeParams, OAuthError> {
    let parsed = Url::parse(&format!("https://identity.invalid/?{}", query.trim_start_matches('?')))
        .map_err(|_| OAuthError("invalid_request"))?;
    let mut out = AuthorizeParams::default();
    for (k, v) in parsed.query_pairs() {
        let val = Some(v.into_owned());
        match k.as_ref() {
            "response_type" => out.response_type = val,
            "client_id" => out.client_id = val,
            "redirect_uri" => out.redirect_uri = val,
            "scope" => out.scope = val,
            "state" => out.state = val,
            "nonce" => out.nonce = val,
            "code_challenge" => out.code_challenge = val,
            "code_challenge_method" => out.code_challenge_method = val,
            "prompt" => out.prompt = val,
            "acr_values" => out.acr_values = val,
            "tenant" => out.tenant = val,
            _ => {}
        }
    }
    Ok(out)
}

fn redirect_with_error(
    redirect_uri: &str,
    error: &str,
    state: Option<&str>,
) -> Result<Response, OAuthError> {
    let mut url = Url::parse(redirect_uri).map_err(|_| OAuthError("invalid_request"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("error", error);
        if let Some(state) = state {
            pairs.append_pair("state", state);
        }
    }
    Ok(redirect_response(url.as_str()))
}

fn redirect_response(location: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, max-age=0"),
    );
    response
}

fn redirect_login(provider: &Issuer, return_url: &str, tenant_hint: Option<&str>) -> Response {
    let mut target = format!(
        "{}/Account/Login?ReturnUrl={}",
        provider.prefix,
        percent_encoding::utf8_percent_encode(return_url, percent_encoding::NON_ALPHANUMERIC)
    );
    if let Some(t) = tenant_hint.filter(|s| !s.is_empty()) {
        target.push_str("&tenant=");
        target.push_str(
            &percent_encoding::utf8_percent_encode(t, percent_encoding::NON_ALPHANUMERIC)
                .to_string(),
        );
    }
    redirect_response(&target)
}

async fn finish_authorize(
    provider: &Provider,
    params: &AuthorizeParams,
    user: AuthenticatedUser,
) -> Result<Response, OAuthError> {
    let Some(db) = &provider.0.database else {
        return Err(OAuthError("server_error"));
    };
    let client_id = params
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(OAuthError("invalid_request"))?;
    let redirect_uri = params
        .redirect_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(OAuthError("invalid_request"))?;
    let client = sql::load_client_for_grant(db, client_id, None, "authorization_code")
        .await
        .map_err(|_| OAuthError("unauthorized_client"))?;
    if !redirect_uri_allowed(&client, redirect_uri, false) {
        return Err(OAuthError("invalid_request"));
    }
    if params.response_type.as_deref() != Some("code") {
        return redirect_with_error(
            redirect_uri,
            "unsupported_response_type",
            params.state.as_deref(),
        );
    }
    let challenge = match (
        params.code_challenge.as_deref(),
        params.code_challenge_method.as_deref(),
    ) {
        (Some(c), Some("S256")) if c.len() >= 32 => c.to_owned(),
        (None, None) if !client.require_pkce => String::new(),
        _ => {
            return redirect_with_error(redirect_uri, "invalid_request", params.state.as_deref());
        }
    };
    let granted_scopes = match authorize_scopes(&client, params.scope.as_deref()) {
        Ok(s) => s,
        Err(_) => {
            return redirect_with_error(redirect_uri, "invalid_scope", params.state.as_deref());
        }
    };
    let now = unix_now()?;
    let code = {
        let mut store = provider
            .0
            .oidc
            .lock()
            .map_err(|_| OAuthError("server_error"))?;
        store.create_code(
            AuthCodeEntry {
                client_id: client.client_id,
                redirect_uri: redirect_uri.to_owned(),
                code_challenge: challenge,
                nonce: params.nonce.clone(),
                user,
                granted_scopes,
                expires_at: now + AUTH_CODE_TTL_SECS,
            },
            now,
        )
    };
    let mut url = Url::parse(redirect_uri).map_err(|_| OAuthError("invalid_request"))?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("code", &code);
        if let Some(state) = params.state.as_deref() {
            pairs.append_pair("state", state);
        }
        pairs.append_pair("iss", &provider.0.name);
    }
    Ok(redirect_response(url.as_str()))
}

pub(super) async fn authorize(
    State(provider): State<Provider>,
    headers: HeaderMap,
    RawQuery(raw_query): RawQuery,
) -> Result<Response, OAuthError> {
    let Some(db) = &provider.0.database else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let query = raw_query.unwrap_or_default();
    let params = parse_authorize_params(&query)?;
    let client_id = params
        .client_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(OAuthError("invalid_request"))?;
    let redirect_uri = params
        .redirect_uri
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(OAuthError("invalid_request"))?;
    let client = sql::load_client_for_grant(db, client_id, None, "authorization_code")
        .await
        .map_err(|_| OAuthError("invalid_client"))?;
    if !redirect_uri_allowed(&client, redirect_uri, false) {
        return Err(OAuthError("invalid_request"));
    }

    let requested_tenant = params
        .tenant
        .clone()
        .or_else(|| parse_tenant_from_acr(params.acr_values.as_deref()));
    let force_login = params
        .prompt
        .as_deref()
        .is_some_and(|p| p.split_whitespace().any(|t| t == "login"));
    let now = unix_now()?;
    let active_user = if force_login {
        None
    } else if let Some(sid) = parse_cookie(&headers, SESSION_COOKIE) {
        let mut store = provider
            .0
            .oidc
            .lock()
            .map_err(|_| OAuthError("server_error"))?;
        store.get_session(&sid, now).filter(|u| {
            requested_tenant
                .as_deref()
                .is_none_or(|t| u.partition_name.eq_ignore_ascii_case(t))
        })
    } else {
        None
    };

    if let Some(user) = active_user {
        finish_authorize(&provider, &params, user).await
    } else if params.prompt.as_deref() == Some("none") {
        redirect_with_error(redirect_uri, "login_required", params.state.as_deref())
    } else {
        let return_url = if query.is_empty() {
            format!("{}/connect/authorize", provider.0.prefix)
        } else {
            format!("{}/connect/authorize?{query}", provider.0.prefix)
        };
        Ok(redirect_login(
            &provider.0,
            &return_url,
            requested_tenant.as_deref(),
        ))
    }
}

#[derive(Deserialize)]
pub(super) struct LoginQuery {
    #[serde(rename = "ReturnUrl", alias = "returnUrl")]
    return_url: Option<String>,
    tenant: Option<String>,
}

#[derive(Deserialize)]
pub(super) struct LoginForm {
    tenant: Option<String>,
    username: Option<String>,
    password: Option<String>,
    #[serde(rename = "ReturnUrl", alias = "returnUrl")]
    return_url: Option<String>,
}

fn escape_html(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn render_login_html(
    prefix: &str,
    tenant: &str,
    username: &str,
    return_url: &str,
    error: Option<&str>,
) -> Html<String> {
    let err_block = error.map_or_else(String::new, |msg| {
        format!(
            r#"<div role="alert" style="margin-bottom:14px;padding:10px 12px;border-radius:8px;background:#fef2f2;border:1px solid #fecaca;color:#991b1b;font-size:13px;">{}</div>"#,
            escape_html(msg)
        )
    });
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>UiPath Identity — Sign in</title>
<style>
  * {{ box-sizing: border-box; }}
  body {{ margin:0; min-height:100vh; display:flex; align-items:center; justify-content:center;
         font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
         background: linear-gradient(135deg,#0f172a 0%,#1e293b 100%); color:#0f172a; }}
  .card {{ width:100%; max-width:400px; background:#fff; border-radius:14px; padding:32px;
          box-shadow:0 24px 60px rgba(0,0,0,.35); }}
  .brand {{ display:flex; align-items:center; gap:10px; margin-bottom:6px; font-weight:700; font-size:18px; color:#fa4616; }}
  .sub {{ margin:0 0 22px; font-size:13px; color:#64748b; }}
  label {{ display:block; font-size:12px; font-weight:600; color:#334155; margin-bottom:6px; }}
  input[type=text], input[type=password] {{ width:100%; padding:10px 12px; border:1px solid #cbd5e1;
         border-radius:8px; font-size:14px; margin-bottom:14px; }}
  input:focus {{ outline:2px solid #fa4616; border-color:#fa4616; }}
  button {{ width:100%; padding:11px; border:0; border-radius:8px; background:#fa4616; color:#fff;
           font-weight:600; font-size:14px; cursor:pointer; }}
  button:hover {{ background:#e03c10; }}
</style>
</head>
<body>
  <main class="card">
    <div class="brand">UiPath Orchestrator</div>
    <p class="sub">Sign in to your organization tenant (23.4 Identity)</p>
    {err_block}
    <form method="post" action="{prefix}/Account/Login">
      <input type="hidden" name="ReturnUrl" value="{return_url}">
      <label for="tenant">Organization / Tenant</label>
      <input id="tenant" name="tenant" type="text" value="{tenant}" required>
      <label for="username">Username or Email</label>
      <input id="username" name="username" type="text" value="{username}" autocomplete="username" required autofocus>
      <label for="password">Password</label>
      <input id="password" name="password" type="password" autocomplete="current-password" required>
      <button type="submit">Sign In</button>
    </form>
  </main>
</body>
</html>"#,
        prefix = escape_html(prefix),
        tenant = escape_html(tenant),
        username = escape_html(username),
        return_url = escape_html(return_url),
        err_block = err_block,
    );
    Html(html)
}

pub(super) async fn login_get(
    State(provider): State<Provider>,
    axum::extract::Query(query): axum::extract::Query<LoginQuery>,
) -> Response {
    if provider.0.database.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let tenant = query
        .tenant
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Default");
    let return_url = query.return_url.as_deref().unwrap_or("/");
    (
        no_cache(),
        render_login_html(&provider.0.prefix, tenant, "", return_url, None),
    )
        .into_response()
}

fn safe_relative_return_url(prefix: &str, raw: Option<&str>) -> Option<String> {
    let url = raw.map(str::trim).filter(|s| !s.is_empty())?;
    if (url.starts_with('/') && !url.starts_with("//")) || url.starts_with(&format!("{prefix}/")) {
        Some(url.to_owned())
    } else {
        None
    }
}

pub(super) async fn login_post(
    State(provider): State<Provider>,
    form: Result<Form<LoginForm>, FormRejection>,
) -> Response {
    let Some(db) = &provider.0.database else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(Form(input)) = form else {
        return (
            StatusCode::BAD_REQUEST,
            no_cache(),
            render_login_html(
                &provider.0.prefix,
                "Default",
                "",
                "/",
                Some("Invalid login request."),
            ),
        )
            .into_response();
    };
    let tenant = input
        .tenant
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Default");
    let username = input.username.as_deref().unwrap_or("");
    let password = input.password.as_deref().unwrap_or("");
    let return_url = safe_relative_return_url(&provider.0.prefix, input.return_url.as_deref())
        .unwrap_or_else(|| "/".to_owned());

    let user = match sql::authenticate_user(db, Some(tenant), username, password).await {
        Ok(u) => u,
        Err(msg) => {
            return (
                StatusCode::UNAUTHORIZED,
                no_cache(),
                render_login_html(&provider.0.prefix, tenant, username, &return_url, Some(msg)),
            )
                .into_response();
        }
    };

    let Ok(now) = unix_now() else {
        return OAuthError("server_error").into_response();
    };
    let sid = {
        let Ok(mut store) = provider.0.oidc.lock() else {
            return OAuthError("server_error").into_response();
        };
        store.create_session(user.clone(), now)
    };
    let cookie = format!(
        "{SESSION_COOKIE}={sid}; Path=/; HttpOnly; SameSite=Lax; Secure; Max-Age={SESSION_TTL_SECS}"
    );
    let auth_prefix = format!("{}/connect/authorize", provider.0.prefix);
    let mut response = if let Some(query) = return_url
        .strip_prefix(&format!("{auth_prefix}?"))
        .or_else(|| {
            return_url
                .eq(&auth_prefix)
                .then_some("")
        }) {
        match parse_authorize_params(query) {
            Ok(params) => match finish_authorize(&provider, &params, user).await {
                Ok(resp) => resp,
                Err(err) => err.into_response(),
            },
            Err(_) => OAuthError("invalid_request").into_response(),
        }
    } else {
        redirect_response(&return_url)
    };
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        response.headers_mut().append(header::SET_COOKIE, val);
    }
    response
}

fn verify_pkce_s256(verifier: &str, challenge: &str) -> bool {
    if !(43..=128).contains(&verifier.len()) || challenge.is_empty() {
        return false;
    }
    let valid_chars = verifier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'));
    if !valid_chars {
        return false;
    }
    let computed = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    bool::from(computed.as_bytes().ct_eq(challenge.as_bytes()))
}

#[derive(Serialize)]
struct UserAccessClaims {
    iss: String,
    #[serde(serialize_with = "serialize_audiences")]
    aud: BTreeSet<String>,
    iat: u64,
    nbf: u64,
    exp: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    jti: Option<Uuid>,
    client_id: String,
    sub: String,
    prt_id: Uuid,
    preferred_username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    scope: Vec<String>,
}

#[derive(Serialize)]
struct IdTokenClaims {
    iss: String,
    aud: String,
    iat: u64,
    nbf: u64,
    exp: u64,
    auth_time: u64,
    sub: String,
    prt_id: Uuid,
    idp: &'static str,
    preferred_username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nonce: Option<String>,
    at_hash: String,
}

async fn mint_user_token_response(
    provider: &Provider,
    client: &InteractiveClient,
    user: &AuthenticatedUser,
    granted_scopes: Vec<String>,
    nonce: Option<String>,
) -> Result<Response, OAuthError> {
    let mut audiences: BTreeSet<String> = granted_scopes
        .iter()
        .filter_map(|s| client.api_scopes.get(s))
        .flatten()
        .cloned()
        .collect();
    if audiences.is_empty() {
        // If only identity scopes were requested, use the default user audience if permitted.
        if let Some(default_aud) = client.api_scopes.get("OrchestratorApiUserAccess") {
            audiences.extend(default_aud.iter().cloned());
        } else {
            return Err(OAuthError("invalid_scope"));
        }
    }
    let now = unix_now()?;
    let include_id = granted_scopes.iter().any(|s| s == "openid");
    let include_refresh =
        client.allow_offline_access && granted_scopes.iter().any(|s| s == "offline_access");
    let scope_str = granted_scopes.join(" ");
    let access_claims = UserAccessClaims {
        iss: provider.0.name.clone(),
        aud: audiences,
        iat: now,
        nbf: now,
        exp: now + u64::from(client.access_token_lifetime),
        jti: client.include_jti.then(Uuid::new_v4),
        client_id: client.client_id.clone(),
        sub: user.user_id.to_string(),
        prt_id: user.partition_global_id,
        preferred_username: user.user_name.clone(),
        name: user.display_name.clone(),
        scope: granted_scopes.clone(),
    };
    let issuer_key = provider.clone();
    let access_token = tokio::task::spawn_blocking(move || {
        encode(&issuer_key.0.header, &access_claims, &issuer_key.0.key)
    })
    .await
    .map_err(|_| OAuthError("server_error"))?
    .map_err(|_| OAuthError("server_error"))?;

    let mut body = json!({
        "access_token": access_token,
        "expires_in": client.access_token_lifetime,
        "token_type": "Bearer",
        "scope": scope_str,
    });

    if include_id {
        let digest = Sha256::digest(access_token.as_bytes());
        let at_hash = URL_SAFE_NO_PAD.encode(&digest[..16]);
        let mut id_header = Header::new(Algorithm::RS256);
        id_header.kid = provider.0.header.kid.clone();
        id_header.typ = Some("JWT".into());
        let id_claims = IdTokenClaims {
            iss: provider.0.name.clone(),
            aud: client.client_id.clone(),
            iat: now,
            nbf: now,
            exp: now + u64::from(client.identity_token_lifetime),
            auth_time: now,
            sub: user.user_id.to_string(),
            prt_id: user.partition_global_id,
            idp: "local",
            preferred_username: user.user_name.clone(),
            name: user.display_name.clone(),
            email: user.email.clone(),
            nonce,
            at_hash,
        };
        let issuer_key = provider.clone();
        let id_token =
            tokio::task::spawn_blocking(move || encode(&id_header, &id_claims, &issuer_key.0.key))
                .await
                .map_err(|_| OAuthError("server_error"))?
                .map_err(|_| OAuthError("server_error"))?;
        body["id_token"] = json!(id_token);
    }

    if include_refresh {
        let refresh = {
            let mut store = provider
                .0
                .oidc
                .lock()
                .map_err(|_| OAuthError("server_error"))?;
            store.create_refresh(
                RefreshEntry {
                    client_id: client.client_id.clone(),
                    user: user.clone(),
                    granted_scopes,
                    expires_at: now + REFRESH_TTL_SECS,
                },
                now,
            )
        };
        body["refresh_token"] = json!(refresh);
    }

    Ok((no_cache(), Json(body)).into_response())
}

pub(super) async fn handle_user_grant(
    provider: &Provider,
    headers: &HeaderMap,
    request: super::TokenRequest,
) -> Result<Response, OAuthError> {
    let Some(db) = &provider.0.database else {
        return Err(OAuthError("unsupported_grant_type"));
    };
    let (client_id, client_secret) = optional_credentials(
        headers,
        request.client_id.clone(),
        request.client_secret.clone(),
    )?;
    if request.audience.is_some() || request.resource.is_some() {
        return Err(OAuthError("invalid_target"));
    }
    let grant_type = request.grant_type.as_deref().unwrap_or("");
    let client =
        sql::load_client_for_grant(db, &client_id, client_secret.as_deref(), grant_type).await?;
    let now = unix_now()?;

    match grant_type {
        "authorization_code" => {
            let code = request
                .code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(OAuthError("invalid_request"))?;
            let redirect_uri = request
                .redirect_uri
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(OAuthError("invalid_request"))?;
            let entry = {
                let mut store = provider
                    .0
                    .oidc
                    .lock()
                    .map_err(|_| OAuthError("server_error"))?;
                store.take_code(code, now)
            }
            .ok_or(OAuthError("invalid_grant"))?;
            if entry.client_id != client.client_id || entry.redirect_uri != redirect_uri {
                return Err(OAuthError("invalid_grant"));
            }
            if client.require_pkce || !entry.code_challenge.is_empty() {
                let verifier = request
                    .code_verifier
                    .as_deref()
                    .ok_or(OAuthError("invalid_grant"))?;
                if !verify_pkce_s256(verifier, &entry.code_challenge) {
                    return Err(OAuthError("invalid_grant"));
                }
            }
            mint_user_token_response(provider, &client, &entry.user, entry.granted_scopes, entry.nonce)
                .await
        }
        "refresh_token" => {
            let token = request
                .refresh_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(OAuthError("invalid_request"))?;
            let entry = {
                let mut store = provider
                    .0
                    .oidc
                    .lock()
                    .map_err(|_| OAuthError("server_error"))?;
                store.take_refresh(token, now)
            }
            .ok_or(OAuthError("invalid_grant"))?;
            if entry.client_id != client.client_id {
                return Err(OAuthError("invalid_grant"));
            }
            let scopes = if request.scope.is_some() {
                let requested = authorize_scopes(&client, request.scope.as_deref())?;
                if !requested
                    .iter()
                    .all(|s| entry.granted_scopes.contains(s))
                {
                    return Err(OAuthError("invalid_scope"));
                }
                requested
            } else {
                entry.granted_scopes
            };
            mint_user_token_response(provider, &client, &entry.user, scopes, None).await
        }
        "password" => {
            let username = request
                .username
                .as_deref()
                .ok_or(OAuthError("invalid_request"))?;
            let password = request
                .password
                .as_deref()
                .ok_or(OAuthError("invalid_request"))?;
            let tenant = request
                .tenant
                .or_else(|| parse_tenant_from_acr(request.acr_values.as_deref()));
            let user = sql::authenticate_user(db, tenant.as_deref(), username, password)
                .await
                .map_err(|_| OAuthError("invalid_grant"))?;
            let scopes = authorize_scopes(&client, request.scope.as_deref())?;
            mint_user_token_response(provider, &client, &user, scopes, None).await
        }
        _ => Err(OAuthError("unsupported_grant_type")),
    }
}

pub(super) fn optional_credentials(
    headers: &HeaderMap,
    client_id: Option<String>,
    client_secret: Option<String>,
) -> Result<(String, Option<String>), OAuthError> {
    if headers.contains_key(header::AUTHORIZATION) {
        let (id, secret) = credentials(headers, client_id, client_secret)?;
        return Ok((id, Some(secret)));
    }
    let id = client_id
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or(OAuthError("invalid_client"))?;
    let secret = client_secret.filter(|s| !s.is_empty());
    Ok((id, secret))
}

#[derive(Deserialize)]
struct UserInfoClaims {
    sub: String,
    prt_id: Uuid,
    preferred_username: Option<String>,
    name: Option<String>,
}

pub(super) async fn userinfo(State(provider): State<Provider>, headers: HeaderMap) -> Response {
    if provider.0.database.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(token) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(header) = decode_header(token) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    if header.alg != Algorithm::RS256 || header.kid != provider.0.header.kid {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let validation = access_validation(&provider.0.name, "OrchestratorApiUserAccess");
    let Ok(data) = decode::<UserInfoClaims>(token, &provider.0.public_key, &validation) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let c = data.claims;
    (
        no_cache(),
        Json(json!({
            "sub": c.sub,
            "prt_id": c.prt_id,
            "preferred_username": c.preferred_username,
            "name": c.name,
        })),
    )
        .into_response()
}

#[derive(Deserialize)]
pub(super) struct EndSessionQuery {
    post_logout_redirect_uri: Option<String>,
    state: Option<String>,
    id_token_hint: Option<String>,
}

pub(super) async fn endsession(
    State(provider): State<Provider>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<EndSessionQuery>,
) -> Response {
    if provider.0.database.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if let Some(sid) = parse_cookie(&headers, SESSION_COOKIE)
        && let Ok(mut store) = provider.0.oidc.lock()
    {
        store.delete_session(&sid);
    }
    let clear_cookie =
        format!("{SESSION_COOKIE}=; Path=/; HttpOnly; SameSite=Lax; Secure; Max-Age=0");
    let _ = query.id_token_hint;
    let response = if let Some(target) = query.post_logout_redirect_uri.as_deref()
        && let Ok(mut parsed) = Url::parse(target)
        && matches!(parsed.scheme(), "https" | "http")
        && (parsed.scheme() == "https" || is_loopback_url(&parsed))
        && is_loopback_url(&parsed)
    {
        if let Some(state) = query.state.as_deref() {
            parsed.query_pairs_mut().append_pair("state", state);
        }
        redirect_response(parsed.as_str())
    } else {
        (
            no_cache(),
            Html(
                "<!doctype html><html><body style='font-family:sans-serif;padding:40px'><h2>Signed out</h2><p>You have been logged out. <a href='/'>Return to Orchestrator</a></p></body></html>"
                    .to_owned(),
            ),
        )
            .into_response()
    };
    let mut response = response;
    if let Ok(val) = HeaderValue::from_str(&clear_cookie) {
        response.headers_mut().append(header::SET_COOKIE, val);
    }
    response
}
