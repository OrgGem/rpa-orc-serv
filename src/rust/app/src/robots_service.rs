//! Robot-to-Orchestrator HTTP protocol (`/api/RobotsService/*`) verified against UiPath 23.4.0.
//!
//! Evidence sources: `UiPath.Orchestrator.Web.dll` (`RobotsServiceController`),
//! `UiPath.Orchestrator.Security.Auth.dll` (`MachineAccessTokenAuthenticationHandler`),
//! `UiPath.Orchestrator.Application.dll` (`RobotInformation`, `RobotHeart`, `RobotTerminal`,
//! `MachineCommander`, `RobotAuthenticator`), `UiPath.Orchestrator.Core.dll` (`RobotGroupName`,
//! `RobotCommand`, `StartProcessCommand`, `StopProcessCommand`, `CommandsManager`), and
//! `UiPath.Orchestrator.DataAccess.EntityFramework.dll` (`HeartbeatRepository`).
use axum::{
    Json, Router,
    extract::{Query, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use orchestrator_identity::AuthError;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;
mod settings;

use crate::{
    access::{ApiError, json_body},
    service::{App, Services},
};

pub fn routes() -> Router<App> {
    let service = Router::new()
        .route("/StartService", post(start_service))
        .route("/Heartbeat", post(heartbeat_v1))
        .route("/HeartbeatV2", post(heartbeat_v2))
        .route("/SubmitJobState", post(submit_job_state))
        .route("/StopService", post(stop_service))
        .route(
            "/GetProcesses",
            get(get_processes_get).post(get_processes_post),
        );
    Router::new()
        .route("/odata/Settings/UiPath.Server.Configuration.OData.GetServicesSettings", get(settings::get))
        .nest("/api/RobotsService", service.clone())
        .nest("/api/robotsservice", service)
}

#[derive(Clone, Debug)]
pub struct MachineContext {
    pub machine_id: i64,
    pub license_key: String,
    pub machine_version_id: Option<i64>,
    #[allow(dead_code)]
    pub notification_topic: String,
    pub host_machine_name: String,
    pub service_user_name: String,
    pub version: Option<String>,
    pub installation_id: Option<Uuid>,
    pub platform: i32,
    pub tenant_id: i32,
    pub unattended_slots: i32,
    pub non_production_slots: i32,
    pub headless_slots: i32,
    pub test_automation_slots: i32,
}

impl MachineContext {
    /// Exact match with `UiPath.Orchestrator.Core.Model.Robot.RobotGroupName.ToString()`:
    /// joins non-empty `(HostMachineName, ServiceUserName, LicenseKey)` with `"_"`.
    pub fn group_name(&self) -> String {
        robot_group_name(
            &self.host_machine_name,
            &self.service_user_name,
            &self.license_key,
        )
    }

    pub fn is_unattended(&self) -> bool {
        self.unattended_slots > 0
            || self.non_production_slots > 0
            || self.headless_slots > 0
            || self.test_automation_slots > 0
    }

    pub fn is_unattended_licensed(&self) -> bool {
        self.is_unattended()
    }
}

pub fn robot_group_name(machine_name: &str, service_user_name: &str, license_key: &str) -> String {
    [machine_name, service_user_name, license_key]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}

pub fn decode_header(headers: &HeaderMap, encoded_name: &str, plain_name: Option<&str>) -> String {
    if let Some(raw) = headers.get(encoded_name).and_then(|v| v.to_str().ok())
        && !raw.is_empty()
        && let Ok(bytes) = STANDARD.decode(raw.trim())
        && let Ok(text) = String::from_utf8(bytes)
    {
        return text;
    }
    if let Some(plain) = plain_name
        && let Some(raw) = headers.get(plain).and_then(|v| v.to_str().ok())
    {
        return raw.trim().to_owned();
    }
    String::new()
}

pub fn parse_platform(agent: Option<&str>) -> i32 {
    let Some(agent) = agent else {
        return 0;
    };
    let lower = agent.to_ascii_lowercase();
    if lower.contains("windows") {
        1
    } else if lower.contains("linux") {
        2
    } else if lower.contains("osx") || lower.contains("macos") || lower.contains("darwin") {
        3
    } else {
        0
    }
}

fn bearer_token(headers: &HeaderMap, query_token: Option<&str>) -> Option<String> {
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        && let Some((scheme, token)) = value.split_once(' ')
        && scheme.eq_ignore_ascii_case("Bearer")
        && !token.trim().is_empty()
    {
        return Some(token.trim().to_owned());
    }
    query_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[derive(Debug)]
pub enum MachineAuthError {
    MissingKey,
    InvalidKey,
    Unavailable,
}

impl From<MachineAuthError> for ApiError {
    fn from(err: MachineAuthError) -> Self {
        match err {
            // Exact messages and error codes observed on live UiPath 23.4.0 RobotsServiceController
            MachineAuthError::MissingKey => {
                ApiError::bad("License key is missing.").with_code(1000)
            }
            MachineAuthError::InvalidKey => ApiError::bad("Invalid machine key").with_code(1203),
            MachineAuthError::Unavailable => {
                ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Database unavailable.")
            }
        }
    }
}

/// Resolves a connecting robot/machine from either:
/// 1. `X-ROBOT-LICENSE` header (`LicenseKeyAuthenticationHandler` / `RobotInformation`), or
/// 2. `Authorization: Bearer <JWT>` (or `?access_token=`) with `client_template_type == "0"`,
///    `client_id == Machine.Key`, `prt_id == Tenant.Key` (`MachineAccessTokenAuthenticationHandler`).
pub async fn authenticate_machine(
    s: &Services,
    headers: &HeaderMap,
    query_token: Option<&str>,
    payload_service_user: Option<&str>,
) -> Result<MachineContext, MachineAuthError> {
    let header_license = headers
        .get("x-robot-license")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);

    let (license_param, tenant_key_param, machine_key_param) = if let Some(key) = header_license {
        (Some(key), None, None)
    } else if let Some(token) = bearer_token(headers, query_token) {
        let identity = match s.verifier.verify_machine(&token).await {
            Ok(id) => id,
            Err(AuthError::MetadataUnavailable) => return Err(MachineAuthError::Unavailable),
            Err(_) => return Err(MachineAuthError::InvalidKey),
        };
        let machine_key = identity
            .client_id
            .as_deref()
            .and_then(|raw| Uuid::parse_str(raw).ok())
            .ok_or(MachineAuthError::InvalidKey)?;
        (None, Some(identity.partition_id), Some(machine_key))
    } else {
        return Err(MachineAuthError::MissingKey);
    };

    let mut db = s
        .db
        .connect()
        .await
        .map_err(|_| MachineAuthError::Unavailable)?;
    let row = db
        .query(
            include_str!("robots_service/resolve_machine.sql"),
            &[&license_param, &tenant_key_param, &machine_key_param],
        )
        .await
        .map_err(|_| MachineAuthError::Unavailable)?
        .into_row()
        .await
        .map_err(|_| MachineAuthError::Unavailable)?
        .ok_or(MachineAuthError::InvalidKey)?;

    let machine_id: i64 = row.get("MachineId").ok_or(MachineAuthError::InvalidKey)?;
    let license_key = row
        .get::<&str, _>("LicenseKey")
        .ok_or(MachineAuthError::InvalidKey)?
        .to_owned();
    let machine_name = row
        .get::<&str, _>("MachineName")
        .unwrap_or_default()
        .to_owned();
    let tenant_id: i32 = row.get("TenantId").ok_or(MachineAuthError::InvalidKey)?;

    let mut host_machine_name =
        decode_header(headers, "x-robot-machine-encoded", Some("x-robot-machine"));
    if host_machine_name.is_empty() {
        host_machine_name = machine_name.clone();
    }
    let mut service_user_name =
        decode_header(headers, "x-robot-service-username-encoded", None);
    if service_user_name.is_empty()
        && let Some(user) = payload_service_user
    {
        service_user_name = user.trim().to_owned();
    }

    let version = headers
        .get("x-uipath-installation-version")
        .or_else(|| headers.get("x-robot-version"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned);
    let installation_id = headers
        .get("x-uipath-installation-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| Uuid::parse_str(v.trim()).ok());
    let platform = parse_platform(headers.get("x-robot-agent").and_then(|v| v.to_str().ok()));

    Ok(MachineContext {
        machine_id,
        license_key,
        machine_version_id: row.get("MachineVersionId"),
        notification_topic: license_param.or_else(|| machine_key_param.map(|k| k.to_string())).ok_or(MachineAuthError::InvalidKey)?,
        host_machine_name,
        service_user_name,
        version,
        installation_id,
        platform,
        tenant_id,
        unattended_slots: row.get::<i32, _>("UnattendedSlots").unwrap_or(0),
        non_production_slots: row.get::<i32, _>("NonProductionSlots").unwrap_or(0),
        headless_slots: row.get::<i32, _>("HeadlessSlots").unwrap_or(0),
        test_automation_slots: row.get::<i32, _>("TestAutomationSlots").unwrap_or(0),
    })
}

fn json_ok(body: Value) -> Response {
    let mut response = Json(body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    response.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RobotServicePayload {
    #[serde(alias = "ServiceUserName")]
    service_user_name: Option<String>,
    #[serde(alias = "JobKey")]
    job_key: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeartbeatPayload {
    #[serde(default, alias = "Heartbeats")]
    heartbeats: Vec<HeartbeatDto>,
    #[serde(default, alias = "CommandState")]
    command_state: Option<CommandStateInput>,
    #[serde(default, alias = "ServiceUserName")]
    service_user_name: Option<String>,
    #[serde(default, alias = "JobKey")]
    job_key: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum CommandStateInput {
    Number(i32),
    Name(String),
}

impl CommandStateInput {
    fn to_code(&self) -> Result<i32, ApiError> {
        match self {
            Self::Number(n) if matches!(*n, 0..=2) => Ok(*n),
            Self::Name(s) => match s.as_str() {
                "All" | "all" => Ok(0),
                "Pending" | "pending" => Ok(1),
                "Canceling" | "canceling" => Ok(2),
                _ => Err(ApiError::bad("Invalid CommandState.")),
            },
            _ => Err(ApiError::bad("Invalid CommandState.")),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum EnumInput {
    Number(i32),
    Name(String),
}

fn parse_job_state(input: &EnumInput) -> Option<i32> {
    match input {
        EnumInput::Number(n) if (0..=8).contains(n) => Some(*n),
        EnumInput::Name(s) => match s.as_str() {
            "Pending" => Some(0),
            "Running" => Some(1),
            "Stopping" => Some(2),
            "Terminating" => Some(3),
            "Faulted" => Some(4),
            "Successful" => Some(5),
            "Stopped" => Some(6),
            "Suspended" => Some(7),
            "Resumed" => Some(8),
            _ => None,
        },
        _ => None,
    }
}

fn parse_robot_state(input: &EnumInput) -> Option<i32> {
    match input {
        EnumInput::Number(n) if (0..=3).contains(n) => Some(*n),
        EnumInput::Name(s) => match s.as_str() {
            "Available" => Some(0),
            "Busy" => Some(1),
            "Disconnected" => Some(2),
            "Unknown" => Some(3),
            _ => None,
        },
        _ => None,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeartbeatDto {
    #[serde(default, alias = "RobotKey")]
    _robot_key: Option<String>,
    #[serde(default, alias = "RobotState")]
    robot_state: Option<EnumInput>,
    #[serde(default, alias = "JobState")]
    job_state: Option<EnumInput>,
    #[serde(default, alias = "JobKey")]
    job_key: Option<String>,
    #[serde(default, alias = "ProcessKey")]
    _process_key: Option<String>,
    #[serde(default, alias = "Info")]
    info: Option<String>,
    #[serde(default, alias = "OutputArguments")]
    output_arguments: Option<String>,
    #[serde(default, alias = "UserName")]
    user_name: Option<String>,
}

async fn upsert_session(s: &Services, ctx: &MachineContext, state: i32) -> Result<i64, ApiError> {
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("robots_service/upsert_session.sql"),
            &[
                &ctx.tenant_id,
                &ctx.machine_id,
                &ctx.host_machine_name,
                &ctx.service_user_name,
                &state,
                &ctx.version.as_deref(),
                &ctx.platform,
                &ctx.installation_id,
                &ctx.machine_version_id,
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    Ok(row.get::<i64, _>("SessionId").unwrap_or(0))
}

#[derive(Default)]
struct JobHeartbeatResult {
    busy: bool,
    missing_job: bool,
}

async fn apply_job_heartbeats(
    s: &Services,
    ctx: &MachineContext,
    heartbeats: &[HeartbeatDto],
) -> Result<JobHeartbeatResult, ApiError> {
    let mut reports = JobHeartbeatResult::default();
    let mut db = s.db.connect().await?;
    for hb in heartbeats {
        if let Some(ref rs) = hb.robot_state
            && parse_robot_state(rs) == Some(1)
        {
            reports.busy = true;
        }
        let Some(job_key_raw) = hb.job_key.as_deref() else {
            continue;
        };
        let Ok(job_key) = Uuid::parse_str(job_key_raw.trim()) else {
            continue;
        };
        if job_key.is_nil() {
            continue;
        }
        let Some(ref state_in) = hb.job_state else {
            continue;
        };
        let Some(job_state) = parse_job_state(state_in) else {
            continue;
        };
        if matches!(job_state, 1..=3) {
            reports.busy = true;
        }
        let svc_user = hb
            .user_name
            .as_deref()
            .filter(|v| !v.is_empty())
            .unwrap_or(&ctx.service_user_name);
        let result = db
            .query(
                include_str!("robots_service/update_job_state.sql"),
                &[
                    &ctx.tenant_id,
                    &job_key,
                    &job_state,
                    &hb.info.as_deref(),
                    &hb.output_arguments.as_deref(),
                    &ctx.machine_id,
                    &ctx.host_machine_name,
                    &svc_user,
                ],
            )
            .await
            .map_err(|_| ApiError::internal())?
            .into_row()
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?;
        if result.get::<i32, _>("status") == Some(1) {
            reports.missing_job = true;
        }
    }
    Ok(reports)
}

async fn start_service(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let headers = request.headers().clone();
    let payload: RobotServicePayload = if request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<usize>().ok())
        == Some(0)
    {
        RobotServicePayload::default()
    } else {
        json_body(request).await.unwrap_or_default()
    };
    let ctx =
        authenticate_machine(&s, &headers, None, payload.service_user_name.as_deref()).await?;
    let _session_id = upsert_session(&s, &ctx, 0).await?;
    let _ = payload.job_key;
    Ok(json_ok(json!({
        "robots": [],
        "isUnattended": ctx.is_unattended(),
        "isUnattendedLicensed": ctx.is_unattended_licensed(),
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct CancelingRow {
    robot_key: Uuid,
    robot_name: Option<String>,
    robot_user_name: Option<String>,
    job_key: String,
    process_key: String,
    folder_id: i64,
    fully_qualified_folder_name: String,
    stop_strategy: i32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StartedRow {
    robot_key: Uuid,
    robot_name: Option<String>,
    robot_user_name: Option<String>,
    job_key: String,
    process_key: String,
    folder_id: i64,
    fully_qualified_folder_name: String,
    package_id: String,
    package_version: String,
    process_name: String,
    entry_point_path: Option<String>,
    input_arguments: Option<String>,
    target_framework: i32,
    requires_user_interaction: bool,
    source: i32,
    feed_id: Option<String>,
}

fn target_framework_name(code: i32) -> &'static str {
    match code {
        1 => "Windows",
        2 => "Portable",
        _ => "Legacy",
    }
}

fn job_source_name(code: i32) -> &'static str {
    if code == 3 { "StudioWeb" } else { "Process" }
}

fn stop_strategy_name(code: i32) -> &'static str {
    match code {
        2 => "Kill",
        _ => "SoftStop",
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RobotCommandDto {
    robot_key: Uuid,
    username: Option<String>,
    robot_name: Option<String>,
    robot_type: &'static str,
    machine_id: i64,
    has_license: bool,
    is_external_licensed: bool,
    execution_settings: Value,
    auth_settings: Value,
    data: Value,
}

async fn handle_heartbeat(
    s: &Services,
    headers: HeaderMap,
    payload: HeartbeatPayload,
    is_v2: bool,
) -> Result<Response, ApiError> {
    let ctx =
        authenticate_machine(s, &headers, None, payload.service_user_name.as_deref()).await?;
    let command_state = match &payload.command_state {
        Some(cs) => cs.to_code()?,
        None => 0,
    };
    let reports = apply_job_heartbeats(s, &ctx, &payload.heartbeats).await?;
    upsert_session(s, &ctx, if reports.busy { 1 } else { 0 }).await?;

    let slots = ctx.unattended_slots.max(0);
    let mut db = s.db.connect().await?;
    let (default_proc_feed, lib_feed) = crate::packages::ensure_tenant_feeds(&mut db, ctx.tenant_id).await?;
    let service_settings = settings::load(s, &mut db, ctx.tenant_id, default_proc_feed, lib_feed).await?;
    let row = db
        .query(
            include_str!("robots_service/claim_commands.sql"),
            &[
                &ctx.tenant_id,
                &ctx.machine_id,
                &ctx.host_machine_name,
                &ctx.service_user_name,
                &command_state,
                &payload.job_key,
                &slots,
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;

    let canceling: Vec<CancelingRow> =
        serde_json::from_str(row.get::<&str, _>("canceling").unwrap_or("[]"))
            .map_err(|_| ApiError::internal())?;
    let started: Vec<StartedRow> =
        serde_json::from_str(row.get::<&str, _>("started").unwrap_or("[]"))
            .map_err(|_| ApiError::internal())?;

    let mut commands = Vec::with_capacity(canceling.len() + started.len());
    for c in canceling {
        let data = json!({
            "id": Uuid::new_v4().to_string(),
            "type": "StopProcess",
            "commandType": 1,
            "jobKey": c.job_key,
            "processKey": c.process_key,
            "folderId": c.folder_id,
            "fullyQualifiedFolderName": c.fully_qualified_folder_name,
            "stopStrategy": stop_strategy_name(c.stop_strategy),
        });
        commands.push(RobotCommandDto {
            robot_key: c.robot_key,
            username: c.robot_user_name,
            robot_name: c.robot_name,
            robot_type: "Unattended",
            machine_id: ctx.machine_id,
            has_license: ctx.is_unattended_licensed(),
            is_external_licensed: false,
            execution_settings: json!({}),
            auth_settings: json!({}),
            data,
        });
    }
    let activities_feed_url = format!("{}/nuget/v3/{lib_feed}/index.json", s.base);
    for j in started {
        let feed_id = j
            .feed_id
            .as_deref()
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| default_proc_feed.to_string());
        let feed_url = format!("{}/nuget/v3/{feed_id}/index.json", s.base);
        let data = json!({
            "id": Uuid::new_v4().to_string(),
            "type": "StartProcess",
            "commandType": 0,
            "credentialType": 4,
            "jobKey": j.job_key,
            "processKey": j.process_key,
            "folderId": j.folder_id,
            "fullyQualifiedFolderName": j.fully_qualified_folder_name,
            "packageId": j.package_id,
            "packageVersion": j.package_version,
            "processName": j.process_name,
            "entryPointPath": j.entry_point_path,
            "inputArguments": j.input_arguments,
            "targetFramework": target_framework_name(j.target_framework),
            "requiresUserInteraction": j.requires_user_interaction,
            "source": job_source_name(j.source),
            "feedUrl": feed_url,
        });
        commands.push(RobotCommandDto {
            robot_key: j.robot_key,
            username: j.robot_user_name,
            robot_name: j.robot_name,
            robot_type: "Unattended",
            machine_id: ctx.machine_id,
            has_license: ctx.is_unattended_licensed(),
            is_external_licensed: false,
            execution_settings: json!({
                "activitiesFeedUrl": activities_feed_url,
            }),
            auth_settings: match s.robot_oauth_secrets.get(&j.robot_key) {
                Some(secret) => json!({"Auth.OAuth.RobotOAuthSecret": secret}),
                None => json!({}),
            },
            data,
        });
    }

    let _ = is_v2;
    Ok(json_ok(json!({
        "commands": commands,
        "serviceSettingsStamp": service_settings["ServiceSettingsStamp"],
        "isUnattended": ctx.is_unattended(),
        "isUnattendedLicensed": ctx.is_unattended_licensed(),
    })))
}

async fn heartbeat_v1(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let headers = request.headers().clone();
    let payload: HeartbeatPayload = json_body(request).await?;
    handle_heartbeat(&s, headers, payload, false).await
}

async fn heartbeat_v2(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let headers = request.headers().clone();
    let payload: HeartbeatPayload = json_body(request).await?;
    handle_heartbeat(&s, headers, payload, true).await
}

async fn submit_job_state(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let headers = request.headers().clone();
    let heartbeats: Vec<HeartbeatDto> = json_body(request).await?;
    let ctx = authenticate_machine(&s, &headers, None, None).await?;
    let reports = apply_job_heartbeats(&s, &ctx, &heartbeats).await?;
    if reports.missing_job {
        return Err(ApiError::missing());
    }
    upsert_session(&s, &ctx, if reports.busy { 1 } else { 0 }).await?;
    Ok(StatusCode::OK)
}

async fn stop_service(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let headers = request.headers().clone();
    let payload: HeartbeatPayload = json_body(request).await.unwrap_or(HeartbeatPayload {
        heartbeats: vec![],
        command_state: None,
        service_user_name: None,
        job_key: None,
    });
    let ctx =
        authenticate_machine(&s, &headers, None, payload.service_user_name.as_deref()).await?;
    if !payload.heartbeats.is_empty() {
        let _ = apply_job_heartbeats(&s, &ctx, &payload.heartbeats).await?;
    }
    let mut db = s.db.connect().await?;
    db.query(
        include_str!("robots_service/stop_service.sql"),
        &[
            &ctx.tenant_id,
            &ctx.machine_id,
            &ctx.host_machine_name,
            &ctx.service_user_name,
        ],
    )
    .await
    .map_err(|_| ApiError::internal())?
    .into_row()
    .await
    .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ProcessesQuery {
    #[serde(alias = "folderId")]
    folder_id: Option<i64>,
}

async fn list_processes(
    s: &Services,
    headers: &HeaderMap,
    folder_id: Option<i64>,
) -> Result<Response, ApiError> {
    let ctx = authenticate_machine(s, headers, None, None).await?;
    let mut db = s.db.connect().await?;
    let (default_proc_feed, _) = crate::packages::ensure_tenant_feeds(&mut db, ctx.tenant_id).await?;
    let row = db
        .query(
            include_str!("robots_service/get_processes.sql"),
            &[&ctx.tenant_id, &ctx.machine_id, &folder_id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let mut items: Vec<Value> =
        serde_json::from_str(row.get::<&str, _>("items").unwrap_or("[]"))
            .map_err(|_| ApiError::internal())?;
    for item in &mut items {
        if let Some(obj) = item.as_object_mut() {
            let feed_id = obj
                .remove("FeedId")
                .and_then(|v| v.as_str().map(str::to_owned))
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| default_proc_feed.to_string());
            obj.insert(
                "FeedUrl".into(),
                Value::String(format!("{}/nuget/v3/{feed_id}/index.json", s.base)),
            );
        }
    }
    Ok(json_ok(Value::Array(items)))
}

async fn get_processes_get(
    State(s): State<App>,
    headers: HeaderMap,
    Query(query): Query<ProcessesQuery>,
) -> Result<Response, ApiError> {
    list_processes(&s, &headers, query.folder_id).await
}

async fn get_processes_post(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let headers = request.headers().clone();
    list_processes(&s, &headers, None).await
}

/// Push a SignalR heartbeat wakeup to all machines assigned to a folder.
pub async fn notify_folder_machines(
    s: &Services,
    tenant_id: i32,
    folder_id: i64,
) {
    let Ok(mut db) = s.db.connect().await else {
        return;
    };
    let Ok(stream) = db
        .query(
            include_str!("robots_service/folder_machines.sql"),
            &[&tenant_id, &folder_id],
        )
        .await
    else {
        return;
    };
    let Ok(rows) = stream.into_first_result().await else {
        return;
    };
    for row in rows {
        if let Some(license_key) = row.get::<&str, _>("LicenseKey") {
            s.robot_hub
                .notify_machine(license_key)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn robot_group_name_matches_23_4_concatenation() {
        assert_eq!(
            robot_group_name("HOST-01", "DOMAIN\\svc", "lic-123"),
            "HOST-01_DOMAIN\\svc_lic-123"
        );
        assert_eq!(robot_group_name("HOST-01", "", "lic-123"), "HOST-01_lic-123");
        assert_eq!(robot_group_name("", "", "lic-123"), "lic-123");
    }

    #[test]
    fn encoded_headers_and_platform_detection() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-robot-machine-encoded",
            HeaderValue::from_str(&STANDARD.encode("WORKER-VN-01")).unwrap(),
        );
        headers.insert("x-robot-machine", HeaderValue::from_static("FALLBACK"));
        assert_eq!(
            decode_header(&headers, "x-robot-machine-encoded", Some("x-robot-machine")),
            "WORKER-VN-01"
        );
        assert_eq!(parse_platform(Some("UiPath.Robot/23.4.0 (Linux x64)")), 2);
        assert_eq!(parse_platform(Some("UiPath.Robot/23.4.0 (Windows NT 10)")), 1);
        assert_eq!(parse_platform(Some("UiPath.Robot/23.4.0 (macOS)")), 3);
        assert_eq!(parse_platform(None), 0);
    }
}
