//! Single-origin `/identity` reverse proxy and OIDC PKCE Web Console (`/`, `/oidc/login`, `/oidc/logout`).

use crate::{access::ApiError, service::App};
use axum::{
    Router,
    body::{Body, to_bytes},
    extract::{Path as AxumPath, RawQuery, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{any, get},
};
use std::path::{Component, Path, PathBuf};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/", get(serve_index))
        .route("/oidc/login", get(serve_index))
        .route("/oidc/logout", get(serve_index))
        .route("/identity", any(proxy_identity_root))
        .route("/identity/", any(proxy_identity_root))
        .route("/identity/{*rest}", any(proxy_identity_path))
        .route("/dist/{*rest}", get(serve_static))
        .route("/assets/{*rest}", get(serve_static))
        .route("/js/{*rest}", get(serve_static))
}

async fn serve_index(State(s): State<App>) -> Response {
    if let Some(root) = &s.web_root_dir
        && let Ok(bytes) = tokio::fs::read(root.join("index.html")).await
    {
        return (
            [(header::CONTENT_TYPE, HeaderValue::from_static("text/html; charset=utf-8"))],
            bytes,
        )
            .into_response();
    }
    Html(BUILTIN_SPA_HTML).into_response()
}

async fn serve_static(State(s): State<App>, AxumPath(rest): AxumPath<String>, req: Request) -> Response {
    let Some(root) = &s.web_root_dir else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let uri_path = req.uri().path().trim_start_matches('/');
    let rel = PathBuf::from(uri_path);
    let _ = rest;
    if rel
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let full = Path::new(root).join(rel);
    let Ok(bytes) = tokio::fs::read(&full).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match full.extension().and_then(|e| e.to_str()) {
        Some("js" | "mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("html") => "text/html; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json; charset=utf-8",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, HeaderValue::from_static(mime))], bytes).into_response()
}

async fn proxy_identity_root(
    State(s): State<App>,
    RawQuery(q): RawQuery,
    req: Request,
) -> Result<Response, ApiError> {
    proxy_to_identity(&s, "", q.as_deref(), req).await
}

async fn proxy_identity_path(
    State(s): State<App>,
    AxumPath(rest): AxumPath<String>,
    RawQuery(q): RawQuery,
    req: Request,
) -> Result<Response, ApiError> {
    proxy_to_identity(&s, &format!("/{rest}"), q.as_deref(), req).await
}

fn copy_forward_headers(src: &HeaderMap, dst: &mut reqwest::header::HeaderMap) {
    for name in [header::AUTHORIZATION, header::COOKIE, header::CONTENT_TYPE, header::ACCEPT] {
        for value in src.get_all(&name) {
            if let Ok(rn) = reqwest::header::HeaderName::from_bytes(name.as_str().as_bytes())
                && let Ok(rv) = reqwest::header::HeaderValue::from_bytes(value.as_bytes())
            {
                dst.append(rn, rv);
            }
        }
    }
}

async fn proxy_to_identity(
    s: &App,
    subpath: &str,
    query: Option<&str>,
    req: Request,
) -> Result<Response, ApiError> {
    let base_authority = s.authority.trim_end_matches('/');
    let mut target = format!("{base_authority}{subpath}");
    if let Some(q) = query.filter(|q| !q.is_empty()) {
        target.push('?');
        target.push_str(q);
    }
    let method = reqwest::Method::from_bytes(req.method().as_str().as_bytes())
        .map_err(|_| ApiError::bad("Unsupported method."))?;
    let mut headers = reqwest::header::HeaderMap::new();
    copy_forward_headers(req.headers(), &mut headers);
    let req_host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| {
            !h.is_empty()
                && h.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':' | b'[' | b']'))
        })
        .map(str::to_owned);
    let body_bytes = to_bytes(req.into_body(), 1024 * 1024)
        .await
        .map_err(|_| ApiError::bad("Request body too large."))?;

    let resp = s
        .http_client
        .request(method, &target)
        .headers(headers)
        .body(body_bytes.to_vec())
        .send()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "Identity upstream unavailable."))?;

    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let resp_headers = resp.headers().clone();
    let payload = resp
        .bytes()
        .await
        .map_err(|_| ApiError::new(StatusCode::BAD_GATEWAY, "Identity response read failed."))?;

    let body = if subpath == "/.well-known/openid-configuration"
        && status == StatusCode::OK
        && let Ok(mut doc) = serde_json::from_slice::<serde_json::Value>(&payload)
    {
        let scheme = s
            .base
            .split_once("://")
            .map(|(sc, _)| sc)
            .unwrap_or("https");
        let origin_id = match req_host.as_deref() {
            Some(host) => format!("{scheme}://{host}/identity"),
            None => format!("{}/identity", s.base.trim_end_matches('/')),
        };
        for key in [
            "jwks_uri",
            "token_endpoint",
            "authorization_endpoint",
            "userinfo_endpoint",
            "end_session_endpoint",
            "introspection_endpoint",
        ] {
            if let Some(v) = doc.get(key).and_then(|v| v.as_str())
                && let Some(suffix) = v.strip_prefix(base_authority)
            {
                doc[key] = serde_json::Value::String(format!("{origin_id}{suffix}"));
            }
        }
        serde_json::to_vec(&doc).unwrap_or_else(|_| payload.to_vec())
    } else {
        payload.to_vec()
    };

    let mut out = Response::builder()
        .status(status)
        .body(Body::from(body))
        .map_err(|_| ApiError::internal())?;
    for (name, val) in &resp_headers {
        let lower = name.as_str();
        if matches!(
            lower,
            "content-type" | "cache-control" | "pragma" | "set-cookie" | "www-authenticate"
        ) && let (Ok(hn), Ok(hv)) = (
            HeaderName::from_bytes(name.as_str().as_bytes()),
            HeaderValue::from_bytes(val.as_bytes()),
        ) {
            out.headers_mut().append(hn, hv);
        } else if lower == "location"
            && let Ok(raw_loc) = val.to_str()
        {
            let rewritten = if let Some(suffix) = raw_loc.strip_prefix(base_authority) {
                format!("/identity{suffix}")
            } else {
                raw_loc.to_owned()
            };
            if let Ok(hv) = HeaderValue::from_str(&rewritten) {
                out.headers_mut().insert(header::LOCATION, hv);
            }
        }
    }
    Ok(out)
}

const BUILTIN_SPA_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>UiPath Orchestrator 23.4 (Rust)</title>
<style>
  :root { --brand:#fa4616; --bg:#f8fafc; --card:#ffffff; --border:#e2e8f0; --text:#0f172a; --muted:#64748b; }
  * { box-sizing:border-box; }
  body { margin:0; font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif; background:var(--bg); color:var(--text); }
  header { height:56px; background:#0f172a; color:#fff; display:flex; align-items:center; justify-content:space-between; padding:0 20px; }
  .brand { font-weight:700; display:flex; align-items:center; gap:10px; }
  .pill { font-size:12px; background:rgba(255,255,255,.12); padding:4px 10px; border-radius:999px; }
  .layout { display:grid; grid-template-columns:250px 1fr; min-height:calc(100vh - 56px); }
  aside { background:#fff; border-right:1px solid var(--border); padding:16px; }
  main { padding:20px 24px; }
  h3 { margin:0 0 10px; font-size:12px; text-transform:uppercase; letter-spacing:.05em; color:var(--muted); }
  .folder-btn { width:100%; text-align:left; border:0; background:transparent; padding:8px 10px; border-radius:8px; cursor:pointer; font-size:14px; color:var(--text); }
  .folder-btn.active { background:#fff1ed; color:var(--brand); font-weight:600; }
  .tabs { display:flex; gap:8px; margin-bottom:16px; border-bottom:1px solid var(--border); padding-bottom:10px; }
  .tab { border:1px solid var(--border); background:#fff; padding:7px 14px; border-radius:8px; cursor:pointer; font-weight:500; }
  .tab.active { background:var(--brand); border-color:var(--brand); color:#fff; }
  .card { background:var(--card); border:1px solid var(--border); border-radius:12px; padding:16px; margin-bottom:16px; }
  table { width:100%; border-collapse:collapse; font-size:13px; }
  th, td { text-align:left; padding:10px 8px; border-bottom:1px solid var(--border); }
  th { color:var(--muted); font-weight:600; font-size:12px; }
  .btn { background:var(--brand); color:#fff; border:0; padding:8px 14px; border-radius:8px; cursor:pointer; font-weight:600; }
  .btn.secondary { background:#334155; }
  .empty { color:var(--muted); padding:20px 0; text-align:center; }
  .row { display:flex; gap:10px; align-items:center; flex-wrap:wrap; }
  input, select { padding:7px 10px; border:1px solid var(--border); border-radius:7px; font-size:13px; }
</style>
</head>
<body>
<header>
  <div class="brand">UiPath Orchestrator <span class="pill">23.4 Rust</span></div>
  <div class="row" id="authBox"></div>
</header>
<div class="layout">
  <aside>
    <h3>Tenant &amp; Folders</h3>
    <div id="tenantLabel" style="font-weight:600;margin-bottom:8px;">Default</div>
    <div id="foldersList"></div>
  </aside>
  <main>
    <div class="tabs" id="tabs">
      <button class="tab active" data-tab="processes">Processes</button>
      <button class="tab" data-tab="jobs">Jobs</button>
      <button class="tab" data-tab="queues">Queues</button>
      <button class="tab" data-tab="assets">Assets</button>
      <button class="tab" data-tab="triggers">Triggers</button>
    </div>
    <div id="content" class="card">Loading...</div>
  </main>
</div>
<script>
const CLIENT_ID = "744bb958-ae15-4d8d-8a0a-9d480d73e00d";
const SCOPES = "openid profile email offline_access tenant OrchestratorApiUserAccess";
let state = { token: sessionStorage.getItem("ui_access_token"), user: null, folders: [], folderId: null, tab: "processes" };

function b64url(buf) {
  return btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g,"-").replace(/\//g,"_").replace(/=+$/,"");
}
async function startPkceLogin() {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const verifier = b64url(bytes) + b64url(bytes);
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier));
  const challenge = b64url(digest);
  const st = b64url(crypto.getRandomValues(new Uint8Array(12)));
  sessionStorage.setItem("pkce_verifier", verifier);
  sessionStorage.setItem("pkce_state", st);
  const redir = location.origin + "/oidc/login";
  location.href = `/identity/connect/authorize?client_id=${encodeURIComponent(CLIENT_ID)}&redirect_uri=${encodeURIComponent(redir)}&response_type=code&scope=${encodeURIComponent(SCOPES)}&state=${encodeURIComponent(st)}&code_challenge=${encodeURIComponent(challenge)}&code_challenge_method=S256&acr_values=tenant:Default`;
}
function logout() {
  sessionStorage.clear();
  location.href = `/identity/connect/endsession?post_logout_redirect_uri=${encodeURIComponent(location.origin + "/")}`;
}
async function api(path, opts = {}) {
  const headers = Object.assign({}, opts.headers || {});
  if (state.token) headers["Authorization"] = "Bearer " + state.token;
  if (state.folderId && !headers["X-UIPATH-OrganizationUnitId"]) headers["X-UIPATH-OrganizationUnitId"] = String(state.folderId);
  if (opts.body && !headers["Content-Type"]) headers["Content-Type"] = "application/json";
  const res = await fetch(path, Object.assign({}, opts, { headers }));
  if (!res.ok) throw new Error(`${res.status} ${await res.text()}`);
  const txt = await res.text();
  return txt ? JSON.parse(txt) : null;
}
async function handleCallbackIfPresent() {
  const q = new URLSearchParams(location.search);
  const code = q.get("code");
  if (!code) return;
  const verifier = sessionStorage.getItem("pkce_verifier") || "";
  const form = new URLSearchParams({
    grant_type: "authorization_code",
    client_id: CLIENT_ID,
    code,
    redirect_uri: location.origin + "/oidc/login",
    code_verifier: verifier,
  });
  const res = await fetch("/identity/connect/token", { method: "POST", body: form });
  const tok = await res.json();
  if (tok.access_token) {
    state.token = tok.access_token;
    sessionStorage.setItem("ui_access_token", tok.access_token);
  }
  history.replaceState({}, "", "/");
}
async function loadSession() {
  const box = document.getElementById("authBox");
  if (!state.token) {
    box.innerHTML = `<button class="btn" onclick="startPkceLogin()">Sign in with Identity (PKCE)</button>`;
    document.getElementById("content").innerHTML = `<div class="empty">Sign in via Identity Server (PKCE) to access Default &amp; Shared folders.</div>`;
    return;
  }
  try {
    state.user = await api("/odata/Users/UiPath.Server.Configuration.OData.GetCurrentUser");
    document.getElementById("tenantLabel").textContent = state.user.TenancyName || "Default";
    box.innerHTML = `<span class="pill">${state.user.UserName}</span> <button class="btn secondary" onclick="logout()">Sign out</button>`;
    const nav = await api("/api/FoldersNavigation/GetFoldersForCurrentUser");
    state.folders = (nav && nav.PageItems) || [];
    if (!state.folderId && state.folders.length) {
      const def = state.folders.find(f => f.IsSelectable) || state.folders[0];
      state.folderId = def.Id;
    }
    renderFolders();
    await renderTab();
  } catch (e) {
    box.innerHTML = `<button class="btn" onclick="startPkceLogin()">Sign in again</button>`;
    document.getElementById("content").innerHTML = `<div class="empty">${e.message}</div>`;
  }
}
function renderFolders() {
  const host = document.getElementById("foldersList");
  host.innerHTML = state.folders.map(f =>
    `<button class="folder-btn ${f.Id === state.folderId ? "active" : ""}" onclick="selectFolder(${f.Id})">${"  ".repeat(Math.max(0,(f.Level||1)-1))}${f.FullyQualifiedName}</button>`
  ).join("") || "<div class='empty'>No folders</div>";
}
async function selectFolder(id) { state.folderId = id; renderFolders(); await renderTab(); }
async function startRelease(key) {
  await api("/odata/Jobs/UiPath.Server.Configuration.OData.StartJobs", { method: "POST", body: JSON.stringify({ startInfo: { ReleaseKey: key, Strategy: "ModernJobsCount", JobsCount: 1 } }) });
  state.tab = "jobs";
  document.querySelectorAll(".tab").forEach(b => b.classList.toggle("active", b.dataset.tab === "jobs"));
  await renderTab();
}
async function renderTab() {
  const el = document.getElementById("content");
  if (!state.folderId) { el.innerHTML = `<div class="empty">Select a folder.</div>`; return; }
  if (state.tab === "processes") {
    const data = await api("/odata/Releases?$top=100");
    el.innerHTML = `<table><thead><tr><th>Name</th><th>Process</th><th>Version</th><th>Action</th></tr></thead><tbody>` +
      (data.value.map(r => `<tr><td>${r.Name}</td><td>${r.ProcessKey}</td><td>${r.ProcessVersion}</td><td><button class="btn" onclick="startRelease('${r.Key}')">Start</button></td></tr>`).join("") || `<tr><td colspan="4" class="empty">No processes</td></tr>`) +
      `</tbody></table>`;
  } else if (state.tab === "jobs") {
    const data = await api("/odata/Jobs?$top=50&$orderby=Id desc");
    el.innerHTML = `<table><thead><tr><th>Id</th><th>Release</th><th>State</th><th>Host</th><th>Started</th></tr></thead><tbody>` +
      (data.value.map(j => `<tr><td>${j.Id}</td><td>${j.ReleaseName}</td><td>${j.State}</td><td>${j.HostMachineName||""}</td><td>${j.StartTime||""}</td></tr>`).join("") || `<tr><td colspan="5" class="empty">No jobs</td></tr>`) +
      `</tbody></table>`;
  } else if (state.tab === "queues") {
    const data = await api("/odata/QueueDefinitions?$top=100");
    el.innerHTML = `<table><thead><tr><th>Id</th><th>Name</th><th>EnforceUniqueReference</th><th>MaxNumberOfRetries</th></tr></thead><tbody>` +
      (data.value.map(q => `<tr><td>${q.Id}</td><td>${q.Name}</td><td>${q.EnforceUniqueReference}</td><td>${q.MaxNumberOfRetries}</td></tr>`).join("") || `<tr><td colspan="4" class="empty">No queues</td></tr>`) +
      `</tbody></table>`;
  } else if (state.tab === "assets") {
    const data = await api("/odata/Assets?$top=100");
    el.innerHTML = `<table><thead><tr><th>Name</th><th>Scope</th><th>Type</th><th>Value</th></tr></thead><tbody>` +
      (data.value.map(a => `<tr><td>${a.Name}</td><td>${a.ValueScope}</td><td>${a.ValueType}</td><td>${a.Value ?? ""}</td></tr>`).join("") || `<tr><td colspan="4" class="empty">No assets</td></tr>`) +
      `</tbody></table>`;
  } else if (state.tab === "triggers") {
    const data = await api("/odata/ProcessSchedules?$top=100");
    el.innerHTML = `<table><thead><tr><th>Id</th><th>Name</th><th>Enabled</th><th>Cron</th><th>Next</th></tr></thead><tbody>` +
      (data.value.map(t => `<tr><td>${t.Id}</td><td>${t.Name}</td><td>${t.Enabled}</td><td>${t.StartProcessCron||"Queue"}</td><td>${t.StartProcessNextOccurrence||""}</td></tr>`).join("") || `<tr><td colspan="5" class="empty">No triggers</td></tr>`) +
      `</tbody></table>`;
  }
}
document.querySelectorAll(".tab").forEach(b => b.onclick = async () => {
  state.tab = b.dataset.tab;
  document.querySelectorAll(".tab").forEach(x => x.classList.toggle("active", x === b));
  await renderTab();
});
(async () => { await fetch("/odata/Settings/UiPath.Server.Configuration.OData.GetAuthenticationSettings"); await handleCallbackIfPresent(); await loadSession(); })();
</script>
</body>
</html>"#;
