//! OData `/odata/Machines` management and folder-machine assignments against schema 23.4.
use axum::{
    Json, Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get as get_route, post},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    access::{ApiError, json_body},
    odata::{Options, string_literal},
    service::{App, Services},
};

const PROPERTIES: &[&str] = &[
    "Id",
    "Key",
    "LicenseKey",
    "Name",
    "Description",
    "Type",
    "Scope",
    "NonProductionSlots",
    "UnattendedSlots",
    "HeadlessSlots",
    "TestAutomationSlots",
    "AutomationCloudSlots",
    "AutomationCloudTestAutomationSlots",
    "EndpointDetectionStatus",
    "RobotVersions",
    "AutomationType",
    "TargetFramework",
];

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Machines", get_route(list).post(create))
        .route(
            "/odata/Machines/UiPath.Server.Configuration.OData.DeleteBulk",
            post(delete_bulk),
        )
        .route("/odata/Machines/{operation}", get_route(assigned))
        .route(
            "/odata/Folders/UiPath.Server.Configuration.OData.AssignMachines",
            post(assign_machines),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.RemoveMachinesFromFolder",
            post(remove_machines_from_folder),
        )
        .route(
            "/api/clientsecrets/{target}",
            get_route(list_secrets)
                .post(generate_secret)
                .delete(delete_secret),
        )
}

#[derive(Default)]
struct Filter {
    id: Option<i64>,
    key: Option<Uuid>,
    name: Option<String>,
    machine_type: Option<i32>,
}

fn parse_machine_type(raw: &str) -> Result<i32, ApiError> {
    match raw {
        "Standard" | "0" => Ok(0),
        "Template" | "1" => Ok(1),
        _ => Err(ApiError::bad("Unsupported machine type.")),
    }
}

fn parse_scope(raw: &str) -> Result<i32, ApiError> {
    match raw {
        "Default" | "0" => Ok(0),
        "Shared" | "1" => Ok(1),
        "PersonalWorkspace" | "2" => Ok(2),
        "Cloud" | "3" => Ok(3),
        "Serverless" | "4" => Ok(4),
        _ => Err(ApiError::bad("Unsupported machine scope.")),
    }
}

fn parse_automation_type(raw: &str) -> Result<i32, ApiError> {
    match raw {
        "Any" | "0" => Ok(0),
        "Foreground" | "1" => Ok(1),
        "Background" | "2" => Ok(2),
        _ => Err(ApiError::bad("Unsupported machine automation type.")),
    }
}

fn parse_target_framework(raw: &str) -> Result<i32, ApiError> {
    match raw {
        "Any" | "0" => Ok(0),
        "Windows" | "1" => Ok(1),
        "Portable" | "2" => Ok(2),
        _ => Err(ApiError::bad("Unsupported machine target framework.")),
    }
}

fn filter(input: &str) -> Result<Filter, ApiError> {
    let (property, rest) = input
        .trim()
        .split_once(char::is_whitespace)
        .ok_or_else(ApiError::unsupported)?;
    let (op, raw) = rest
        .trim_start()
        .split_once(char::is_whitespace)
        .ok_or_else(ApiError::unsupported)?;
    if op != "eq" {
        return Err(ApiError::unsupported());
    }
    let raw = raw.trim();
    let mut out = Filter::default();
    match property {
        "Name" => out.name = Some(string_literal(raw)?),
        "Key" => {
            let trimmed = raw
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .unwrap_or(raw);
            out.key = Some(
                Uuid::parse_str(trimmed).map_err(|_| ApiError::bad("Invalid machine key."))?,
            );
        }
        "Id" => {
            out.id = Some(
                raw.parse()
                    .map_err(|_| ApiError::bad("Invalid machine ID."))?,
            )
        }
        "Type" => {
            let literal = string_literal(raw)?;
            out.machine_type = Some(parse_machine_type(&literal)?);
        }
        _ => return Err(ApiError::unsupported()),
    }
    Ok(out)
}

fn options(raw: Option<&str>, single: bool) -> Result<(Options, Filter), ApiError> {
    let mut query = form_urlencoded::Serializer::new(String::new());
    let mut selection = None;
    for (key, value) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if key == "$filter" {
            if single || selection.is_some() {
                return Err(ApiError::bad("Unexpected $filter."));
            }
            selection = Some(filter(&value)?);
        } else {
            query.append_pair(&key, &value);
        }
    }
    let parsed = Options::parse(Some(&query.finish()), single)?;
    if parsed
        .select
        .iter()
        .any(|f| !PROPERTIES.contains(&f.as_str()))
    {
        return Err(ApiError::bad("Unknown or unavailable machine property."));
    }
    Ok((parsed, selection.unwrap_or_default()))
}

async fn read(
    s: &Services,
    tenant_id: i32,
    id: Option<i64>,
    filter: Filter,
    folder_id: Option<i64>,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/read.sql"),
            &[
                &tenant_id,
                &id,
                &filter.id,
                &filter.key,
                &filter.name,
                &filter.machine_type,
                &folder_id,
                &i64::from(query.skip),
                &i64::from(query.top),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let items = serde_json::from_str(row.get::<&str, _>("items").ok_or_else(ApiError::internal)?)
        .map_err(|_| ApiError::internal())?;
    let count = if query.count {
        row.get::<i64, _>("total")
    } else {
        None
    };
    Ok((items, count))
}

async fn list(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Machines.Read", &["Machines.View"])
        .await?;
    let (query, filter) = options(raw.as_deref(), false)?;
    let (items, count) = read(&s, access.tenant_id, None, filter, None, &query).await?;
    query.page(&s.base, "Machines", items, count, StatusCode::OK)
}

pub async fn get(
    s: &Services,
    headers: &HeaderMap,
    id: i64,
    raw: Option<&str>,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(headers, "OR.Machines.Read", &["Machines.View"])
        .await?;
    let (query, filter) = options(raw, true)?;
    let (mut rows, _) = read(s, access.tenant_id, Some(id), filter, None, &query).await?;
    query.item(
        &s.base,
        "Machines",
        rows.pop().ok_or_else(ApiError::missing)?,
    )
}

fn parse_assigned_folder(operation: &str) -> Option<i64> {
    operation
        .strip_prefix("UiPath.Server.Configuration.OData.GetAssignedMachines(folderId=")?
        .strip_suffix(')')?
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
}

async fn assigned(
    State(s): State<App>,
    headers: HeaderMap,
    Path(operation): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    if let Some(raw_fid) = operation
        .strip_prefix("UiPath.Server.Configuration.OData.GetRuntimesForFolder(folderId=")
        .and_then(|v| v.strip_suffix(')'))
    {
        let folder_id: i64 = raw_fid.trim().parse().map_err(|_| ApiError::bad("Invalid folderId."))?;
        let access = s
            .tenant_access(
                &headers,
                "OR.Machines.Read",
                &["Machines.View", "Jobs.View", "Jobs.Create"],
            )
            .await?;
        let query = Options::parse(None, false)?;
        let (items, _) = read(&s, access.tenant_id, None, Filter::default(), Some(folder_id), &query).await?;
        let runtimes: Vec<Value> = items
            .into_iter()
            .map(|m| {
                json!({
                    "MachineId": m["Id"],
                    "MachineName": m["Name"],
                    "Runtimes": m["UnattendedSlots"],
                    "IsMachineRunningJob": false,
                    "MachineScope": m["Scope"],
                })
            })
            .collect();
        return Ok(crate::odata::response(
            StatusCode::OK,
            json!({
                "@odata.context": format!("{}/odata/$metadata#Collection(UiPath.Server.Configuration.OData.MachineRuntimeDto)", s.base.trim_end_matches('/')),
                "value": runtimes,
            }),
        ));
    }
    let folder_id = parse_assigned_folder(&operation).ok_or_else(ApiError::missing)?;
    let access = s
        .tenant_access(
            &headers,
            "OR.Machines.Read",
            &["Machines.View", "Jobs.Create"],
        )
        .await?;
    let (query, filter) = options(raw.as_deref(), false)?;
    let (items, count) = read(&s, access.tenant_id, None, filter, Some(folder_id), &query).await?;
    query.page(&s.base, "Machines", items, count, StatusCode::OK)
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MachineInput {
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    license_key: Option<String>,
    #[serde(rename = "Type", default)]
    machine_type: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    non_production_slots: i32,
    #[serde(default = "default_unattended")]
    unattended_slots: i32,
    #[serde(default)]
    headless_slots: i32,
    #[serde(default)]
    test_automation_slots: i32,
    #[serde(default)]
    automation_type: Option<String>,
    #[serde(default)]
    target_framework: Option<String>,
}

fn default_unattended() -> i32 {
    0
}

fn validate_slots(input: &MachineInput) -> Result<(), ApiError> {
    if input.name.trim().is_empty() || input.name.len() > 450 {
        return Err(ApiError::bad("Machine name must be between 1 and 450 characters."));
    }
    for slot in [
        input.non_production_slots,
        input.unattended_slots,
        input.headless_slots,
        input.test_automation_slots,
    ] {
        if slot < 0 {
            return Err(ApiError::bad("Machine runtime slots cannot be negative."));
        }
    }
    Ok(())
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(request.headers(), "OR.Machines.Write", &["Machines.Create"])
        .await?;
    let input: MachineInput = json_body(request).await?;
    validate_slots(&input)?;
    let machine_type = parse_machine_type(input.machine_type.as_deref().unwrap_or("Standard"))?;
    let scope = parse_scope(input.scope.as_deref().unwrap_or("Default"))?;
    let automation_type =
        parse_automation_type(input.automation_type.as_deref().unwrap_or("Any"))?;
    let target_framework =
        parse_target_framework(input.target_framework.as_deref().unwrap_or("Any"))?;
    let license = input.license_key.as_deref().map(str::trim).unwrap_or("");
    let (cleartext, secret_hash, secret_mask) = generate_client_secret()?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/create.sql"),
            &[
                &access.tenant_id,
                &input.name.trim(),
                &license,
                &input.description.as_deref(),
                &input.non_production_slots,
                &input.unattended_slots,
                &input.headless_slots,
                &input.test_automation_slots,
                &machine_type,
                &scope,
                &automation_type,
                &target_framework,
                &secret_hash.as_str(),
                &secret_mask.as_str(),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let status: i32 = row.get("status").unwrap_or(-1);
    match status {
        0 => {
            let id: i64 = row.get("id").ok_or_else(ApiError::internal)?;
            let query = Options::parse(None, true)?;
            let (mut rows, _) =
                read(&s, access.tenant_id, Some(id), Filter::default(), None, &query).await?;
            let mut item = rows.pop().ok_or_else(ApiError::internal)?;
            if let Some(obj) = item.as_object_mut() {
                obj.insert("ClientSecret".to_owned(), Value::String(cleartext));
            }
            let mut resp = query.item(&s.base, "Machines", item)?;
            *resp.status_mut() = StatusCode::CREATED;
            Ok(resp)
        }
        1 => Err(ApiError::new(
            StatusCode::CONFLICT,
            "A machine with this name already exists.",
        )
        .with_code(1001)),
        2 => Err(ApiError::new(
            StatusCode::CONFLICT,
            "A machine with this license key already exists.",
        )
        .with_code(1001)),
        _ => Err(ApiError::internal()),
    }
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(request.headers(), "OR.Machines.Write", &["Machines.Edit"])
        .await?;
    let input: MachineInput = json_body(request).await?;
    validate_slots(&input)?;
    let automation_type =
        parse_automation_type(input.automation_type.as_deref().unwrap_or("Any"))?;
    let target_framework =
        parse_target_framework(input.target_framework.as_deref().unwrap_or("Any"))?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/update.sql"),
            &[
                &access.tenant_id,
                &id,
                &input.name.trim(),
                &input.description.as_deref(),
                &input.non_production_slots,
                &input.unattended_slots,
                &input.headless_slots,
                &input.test_automation_slots,
                &automation_type,
                &target_framework,
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            let query = Options::parse(None, true)?;
            let (mut rows, _) =
                read(s, access.tenant_id, Some(id), Filter::default(), None, &query).await?;
            query.item(&s.base, "Machines", rows.pop().ok_or_else(ApiError::missing)?)
        }
        1 => Err(ApiError::missing()),
        2 => Err(ApiError::new(
            StatusCode::CONFLICT,
            "A machine with this name already exists.",
        )
        .with_code(1001)),
        _ => Err(ApiError::internal()),
    }
}

pub async fn patch(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(request.headers(), "OR.Machines.Write", &["Machines.Edit"])
        .await?;
    let patch_body: Value = json_body(request).await?;
    let existing = {
        let query = Options::parse(None, true)?;
        let (mut rows, _) = read(s, access.tenant_id, Some(id), Filter::default(), None, &query).await?;
        rows.pop().ok_or_else(ApiError::missing)?
    };
    let name = patch_body["Name"]
        .as_str()
        .or_else(|| existing["Name"].as_str())
        .unwrap_or("")
        .trim()
        .to_owned();
    let description = if patch_body.get("Description").is_some() {
        patch_body["Description"].as_str().map(str::to_owned)
    } else {
        existing["Description"].as_str().map(str::to_owned)
    };
    let non_prod = patch_body["NonProductionSlots"]
        .as_i64()
        .or_else(|| existing["NonProductionSlots"].as_i64())
        .unwrap_or(0) as i32;
    let unattended = patch_body["UnattendedSlots"]
        .as_i64()
        .or_else(|| existing["UnattendedSlots"].as_i64())
        .unwrap_or(0) as i32;
    let headless = patch_body["HeadlessSlots"]
        .as_i64()
        .or_else(|| existing["HeadlessSlots"].as_i64())
        .unwrap_or(0) as i32;
    let test_auto = patch_body["TestAutomationSlots"]
        .as_i64()
        .or_else(|| existing["TestAutomationSlots"].as_i64())
        .unwrap_or(0) as i32;
    let auto_type = parse_automation_type(
        patch_body["AutomationType"]
            .as_str()
            .or_else(|| existing["AutomationType"].as_str())
            .unwrap_or("Any"),
    )?;
    let tf = parse_target_framework(
        patch_body["TargetFramework"]
            .as_str()
            .or_else(|| existing["TargetFramework"].as_str())
            .unwrap_or("Any"),
    )?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/update.sql"),
            &[
                &access.tenant_id,
                &id,
                &name.as_str(),
                &description.as_deref(),
                &non_prod,
                &unattended,
                &headless,
                &test_auto,
                &auto_type,
                &tf,
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            let query = Options::parse(None, true)?;
            let (mut rows, _) = read(s, access.tenant_id, Some(id), Filter::default(), None, &query).await?;
            query.item(&s.base, "Machines", rows.pop().ok_or_else(ApiError::missing)?)
        }
        1 => Err(ApiError::missing()),
        2 => Err(ApiError::new(StatusCode::CONFLICT, "A machine with this name already exists.").with_code(1001)),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteBulkMachinesReq {
    #[serde(alias = "MachineIds")]
    machine_ids: Vec<i64>,
}

async fn delete_bulk(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let access = s
        .tenant_access(request.headers(), "OR.Machines.Write", &["Machines.Delete"])
        .await?;
    let body: DeleteBulkMachinesReq = json_body(request).await?;
    if body.machine_ids.is_empty() {
        return Err(ApiError::bad("machineIds is required."));
    }
    let mut db = s.db.connect().await?;
    for id in body.machine_ids {
        let _ = db
            .query(include_str!("machines/delete.sql"), &[&access.tenant_id, &id])
            .await
            .map_err(|_| ApiError::internal())?
            .into_row()
            .await
            .map_err(|_| ApiError::internal())?;
    }
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete(s: &Services, headers: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let access = s
        .tenant_access(headers, "OR.Machines.Write", &["Machines.Delete"])
        .await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(include_str!("machines/delete.sql"), &[&access.tenant_id, &id])
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::NO_CONTENT),
        1 => Err(ApiError::missing()),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssignMachinesRequest {
    assignments: MachineAssignmentsDto,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MachineAssignmentsDto {
    #[serde(default)]
    machine_ids: Vec<i64>,
    #[serde(default)]
    folder_ids: Vec<i64>,
}

async fn assign_machines(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let access = s
        .tenant_access(
            request.headers(),
            "OR.Folders.Write",
            &["Units.Edit", "SubFolders.Edit"],
        )
        .await?;
    let body: AssignMachinesRequest = json_body(request).await?;
    if body.assignments.machine_ids.is_empty() || body.assignments.folder_ids.is_empty() {
        return Err(ApiError::bad("MachineIds and FolderIds are required."));
    }
    let machines_json =
        serde_json::to_string(&body.assignments.machine_ids).map_err(|_| ApiError::internal())?;
    let folders_json =
        serde_json::to_string(&body.assignments.folder_ids).map_err(|_| ApiError::internal())?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/assign.sql"),
            &[&access.tenant_id, &machines_json, &folders_json],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::OK),
        1 => Err(ApiError::new(StatusCode::NOT_FOUND, "Machine not found.")),
        2 => Err(ApiError::new(StatusCode::NOT_FOUND, "Folder not found.")),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemoveMachinesRequest {
    machine_ids: Vec<i64>,
}

async fn remove_machines_from_folder(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let folder_id = key
        .strip_prefix("Folders(")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(ApiError::missing)?;
    let access = s
        .tenant_access(
            request.headers(),
            "OR.Folders.Write",
            &["Units.Edit", "SubFolders.Edit"],
        )
        .await?;
    let body: RemoveMachinesRequest = json_body(request).await?;
    if body.machine_ids.is_empty() {
        return Err(ApiError::bad("machineIds is required."));
    }
    let machines_json =
        serde_json::to_string(&body.machine_ids).map_err(|_| ApiError::internal())?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/remove.sql"),
            &[&access.tenant_id, &folder_id, &machines_json],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::OK),
        1 => Err(ApiError::missing()),
        _ => Err(ApiError::internal()),
    }
}

fn generate_client_secret() -> Result<(String, String, String), ApiError> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|_| ApiError::internal())?;
    let cleartext = hex::encode(bytes);
    let digest = Sha256::digest(cleartext.as_bytes());
    let sha256_b64 = STANDARD.encode(digest);
    let mask = format!("{}***", &cleartext[..4]);
    Ok((cleartext, sha256_b64, mask))
}

async fn list_secrets(
    State(s): State<App>,
    headers: HeaderMap,
    Path(client_id): Path<String>,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Machines.Read", &["Machines.View", "Machines.Edit"])
        .await?;
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err(ApiError::missing());
    }
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/secrets_list.sql"),
            &[&access.tenant_id, &client_id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            let items: Value = serde_json::from_str(
                row.get::<&str, _>("items").ok_or_else(ApiError::internal)?,
            )
            .map_err(|_| ApiError::internal())?;
            let mut resp = Json(items).into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            Ok(resp)
        }
        1 => Err(ApiError::missing()),
        _ => Err(ApiError::internal()),
    }
}

async fn generate_secret(
    State(s): State<App>,
    headers: HeaderMap,
    Path(client_id): Path<String>,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(
            &headers,
            "OR.Machines.Write",
            &["Machines.Edit", "Machines.Create"],
        )
        .await?;
    let client_id = client_id.trim();
    if client_id.is_empty() {
        return Err(ApiError::missing());
    }
    let (cleartext, secret_hash, secret_mask) = generate_client_secret()?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/add_secret.sql"),
            &[
                &access.tenant_id,
                &client_id,
                &secret_hash.as_str(),
                &secret_mask.as_str(),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => {
            let sec_id = row.get::<i32, _>("id").ok_or_else(ApiError::internal)?;
            let created = row
                .get::<&str, _>("created")
                .ok_or_else(ApiError::internal)?;
            let mut resp = Json(json!({
                "id": i64::from(sec_id),
                "secret": cleartext,
                "creationTime": created,
            }))
            .into_response();
            resp.headers_mut().insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json; charset=utf-8"),
            );
            Ok(resp)
        }
        1 => Err(ApiError::missing()),
        _ => Err(ApiError::internal()),
    }
}

async fn delete_secret(
    State(s): State<App>,
    headers: HeaderMap,
    Path(target): Path<String>,
) -> Result<StatusCode, ApiError> {
    let access = s
        .tenant_access(
            &headers,
            "OR.Machines.Write",
            &["Machines.Edit", "Machines.Delete"],
        )
        .await?;
    let secret_id = target
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or_else(ApiError::missing)?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("machines/delete_secret.sql"),
            &[&access.tenant_id, &secret_id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    if row.get::<i32, _>("deleted").unwrap_or(0) > 0 {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::missing())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_filter_and_select_validation() {
        let (q, f) = options(
            Some("$filter=Name%20eq%20%27Worker-01%27&$select=Id,Name,LicenseKey,Type&$count=true"),
            false,
        )
        .ok()
        .unwrap();
        assert_eq!(f.name.as_deref(), Some("Worker-01"));
        assert!(q.count);
        assert_eq!(q.select, ["Id", "Name", "LicenseKey", "Type"]);
        assert_eq!(
            parse_assigned_folder("UiPath.Server.Configuration.OData.GetAssignedMachines(folderId=42)"),
            Some(42)
        );
        assert!(options(Some("$select=ClientSecret"), false).is_err());
    }
}
