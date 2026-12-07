//! OData `/odata/Sessions` queries and `/api/Stats/GetSessionsStats` against schema 23.4.
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get as get_route, post},
};
use orchestrator_sql::Database;
use serde::Deserialize;
use serde_json::{Value, json};
use url::form_urlencoded;

use crate::{
    access::ApiError,
    odata::{Options, string_literal},
    service::{App, Services},
};

const PROPERTIES: &[&str] = &[
    "Id",
    "HostMachineName",
    "MachineId",
    "MachineName",
    "State",
    "ReportingTime",
    "Info",
    "IsUnresponsive",
    "LicenseErrorCode",
    "OrganizationUnitId",
    "FolderName",
    "RobotSessionType",
    "Version",
    "Source",
    "DebugModeExpirationDate",
    "InstallationId",
    "Platform",
    "EndpointDetection",
    "ServiceUserName",
];

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Sessions", get_route(list))
        .route(
            "/odata/Sessions/UiPath.Server.Configuration.OData.GetGlobalSessions",
            get_route(global_sessions),
        )
        .route(
            "/odata/Sessions/UiPath.Server.Configuration.OData.GetMachineSessionRuntimes",
            get_route(machine_session_runtimes),
        )
        .route("/odata/Sessions/{operation}", get_route(session_operation))
        .route(
            "/odata/Sessions/UiPath.Server.Configuration.OData.DeleteInactiveUnattendedSessions",
            post(delete_inactive_unattended),
        )
        .route("/api/Stats/GetSessionsStats", get_route(stats))
}

/// Marks active sessions stale when their heartbeat age exceeds `timeout_seconds`.
pub async fn sweep_unresponsive(db: &Database, timeout_seconds: u32) -> Result<(), ApiError> {
    let mut conn = db.connect().await?;
    let timeout = i32::try_from(timeout_seconds.max(1)).unwrap_or(i32::MAX);
    conn.execute(
        "UPDATE dbo.Sessions
         SET IsUnresponsive = 1, LastModificationTime = GETUTCDATE()
         WHERE IsDeleted = 0 AND IsUnresponsive = 0 AND State IN (0, 1)
           AND ReportingTime < DATEADD(second, -@P1, GETUTCDATE())",
        &[&timeout],
    )
    .await
    .map_err(|_| ApiError::internal())?;
    Ok(())
}

#[derive(Default)]
struct Filter {
    id: Option<i64>,
    machine_id: Option<i64>,
    state: Option<i32>,
    host_machine_name: Option<String>,
}

fn parse_state(raw: &str) -> Result<i32, ApiError> {
    match raw {
        "Available" | "0" => Ok(0),
        "Busy" | "1" => Ok(1),
        "Disconnected" | "2" => Ok(2),
        "Unknown" | "3" => Ok(3),
        _ => Err(ApiError::bad("Unsupported session state.")),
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
        "Id" => {
            out.id = Some(
                raw.parse()
                    .map_err(|_| ApiError::bad("Invalid session ID."))?,
            )
        }
        "MachineId" => {
            out.machine_id = Some(
                raw.parse()
                    .map_err(|_| ApiError::bad("Invalid machine ID."))?,
            )
        }
        "State" => out.state = Some(parse_state(&string_literal(raw)?)?),
        "HostMachineName" => out.host_machine_name = Some(string_literal(raw)?),
        _ => return Err(ApiError::unsupported()),
    }
    Ok(out)
}

fn options(raw: Option<&str>) -> Result<(Options, Filter), ApiError> {
    let mut query = form_urlencoded::Serializer::new(String::new());
    let mut selection = None;
    for (key, value) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if key == "$filter" {
            if selection.is_some() {
                return Err(ApiError::bad("Unexpected $filter."));
            }
            selection = Some(filter(&value)?);
        } else {
            query.append_pair(&key, &value);
        }
    }
    let parsed = Options::parse(Some(&query.finish()), false)?;
    if parsed
        .select
        .iter()
        .any(|f| !PROPERTIES.contains(&f.as_str()))
    {
        return Err(ApiError::bad("Unknown or unavailable session property."));
    }
    Ok((parsed, selection.unwrap_or_default()))
}

async fn read(
    s: &Services,
    tenant_id: i32,
    folder_id: Option<i64>,
    filter: Filter,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let _ = sweep_unresponsive(&s.db, s.heartbeat_timeout_seconds).await;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("sessions/read.sql"),
            &[
                &tenant_id,
                &filter.id,
                &filter.machine_id,
                &filter.state,
                &filter.host_machine_name,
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

async fn read_runtimes(
    s: &Services,
    tenant_id: i32,
    folder_id: Option<i64>,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let _ = sweep_unresponsive(&s.db, s.heartbeat_timeout_seconds).await;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("sessions/runtimes.sql"),
            &[
                &tenant_id,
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
    let has_folder = [
        "x-uipath-organizationunitid",
        "x-uipath-folderkey",
        "x-uipath-folderpath",
        "x-uipath-folderpath-encoded",
    ]
    .iter()
    .any(|h| headers.contains_key(*h));
    let (tenant_id, folder_id) = if has_folder {
        let a = s.access(&headers, "OR.Robots.Read", "Robots.View").await?;
        (a.folder.tenant_id, Some(a.folder.id))
    } else {
        let a = s
            .tenant_access(&headers, "OR.Robots.Read", &["Robots.View", "Machines.View"])
            .await?;
        (a.tenant_id, None)
    };
    let (query, filter) = options(raw.as_deref())?;
    let (items, count) = read(&s, tenant_id, folder_id, filter, &query).await?;
    query.page(&s.base, "Sessions", items, count, StatusCode::OK)
}

async fn global_sessions(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Robots.Read", &["Robots.View", "Machines.View"])
        .await?;
    let (query, filter) = options(raw.as_deref())?;
    let (items, count) = read(&s, access.tenant_id, None, filter, &query).await?;
    query.page(&s.base, "Sessions", items, count, StatusCode::OK)
}

async fn machine_session_runtimes(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(&headers, "OR.Robots.Read", &["Machines.View", "Robots.View"])
        .await?;
    let query = Options::parse(raw.as_deref(), false)?;
    let (items, count) = read_runtimes(&s, access.tenant_id, None, &query).await?;
    query.page(
        &s.base,
        "Collection(UiPath.Server.Configuration.OData.MachineSessionRuntimeDto)",
        items,
        count,
        StatusCode::OK,
    )
}

async fn session_operation(
    State(s): State<App>,
    headers: HeaderMap,
    Path(operation): Path<String>,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    if let Some(machine_id) = operation
        .strip_prefix("UiPath.Server.Configuration.OData.GetMachineSessions(key=")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0)
    {
        let access = s
            .tenant_access(&headers, "OR.Robots.Read", &["Machines.View", "Robots.View"])
            .await?;
        let (query, mut filter) = options(raw.as_deref())?;
        filter.machine_id = Some(machine_id);
        let (items, count) = read(&s, access.tenant_id, None, filter, &query).await?;
        return query.page(&s.base, "Sessions", items, count, StatusCode::OK);
    }
    if let Some(folder_id) = operation
        .strip_prefix("UiPath.Server.Configuration.OData.GetMachineSessionRuntimesByFolderId(folderId=")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0)
    {
        let access = s
            .tenant_access(&headers, "OR.Robots.Read", &["Machines.View", "Jobs.Create"])
            .await?;
        let query = Options::parse(raw.as_deref(), false)?;
        let (items, count) = read_runtimes(&s, access.tenant_id, Some(folder_id), &query).await?;
        return query.page(
            &s.base,
            "Collection(UiPath.Server.Configuration.OData.MachineSessionRuntimeDto)",
            items,
            count,
            StatusCode::OK,
        );
    }
    Err(ApiError::missing())
}

async fn stats(State(s): State<App>, headers: HeaderMap) -> Result<Response, ApiError> {
    let access = s
        .tenant_access(
            &headers,
            "OR.Monitoring.Read",
            &["Robots.View", "Machines.View"],
        )
        .await?;
    let _ = sweep_unresponsive(&s.db, s.heartbeat_timeout_seconds).await;
    let mut db = s.db.connect().await?;
    let row = db
        .query(include_str!("sessions/stats.sql"), &[&access.tenant_id])
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let available = i64::from(row.get::<i32, _>("Available").unwrap_or(0));
    let busy = i64::from(row.get::<i32, _>("Busy").unwrap_or(0));
    let disconnected = i64::from(row.get::<i32, _>("Disconnected").unwrap_or(0));
    let unresponsive = i64::from(row.get::<i32, _>("Unresponsive").unwrap_or(0));
    let body = json!([
        {"title": "Available", "count": available, "hasPermissions": true},
        {"title": "Busy", "count": busy, "hasPermissions": true},
        {"title": "Disconnected", "count": disconnected, "hasPermissions": true},
        {"title": "Unresponsive", "count": unresponsive, "hasPermissions": true}
    ]);
    let mut response = Json(body).into_response();
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("application/json; charset=utf-8"),
    );
    Ok(response)
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteInactiveInput {
    #[serde(default)]
    session_ids: Option<Vec<i64>>,
}

async fn delete_inactive_unattended(
    State(s): State<App>,
    request: Request,
) -> Result<StatusCode, ApiError> {
    let access = s
        .tenant_access(
            request.headers(),
            "OR.Robots.Write",
            &["Robots.Delete", "Machines.Delete"],
        )
        .await?;
    let bytes = to_bytes(request.into_body(), 256 * 1024)
        .await
        .map_err(|_| ApiError::bad("Invalid session delete request body."))?;
    let input: DeleteInactiveInput = if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        DeleteInactiveInput::default()
    } else {
        serde_json::from_slice(&bytes)
            .map_err(|_| ApiError::bad("Invalid DeleteInactiveUnattendedSessions body."))?
    };
    let _ = sweep_unresponsive(&s.db, s.heartbeat_timeout_seconds).await;
    let ids = input.session_ids.unwrap_or_default();
    let mut db = s.db.connect().await?;
    if ids.is_empty() {
        db.execute(
            "UPDATE dbo.Sessions
             SET IsDeleted = 1, DeletionTime = GETUTCDATE(), LastModificationTime = GETUTCDATE()
             WHERE TenantId = @P1 AND IsDeleted = 0 AND RobotSessionType = 0
               AND (State = 2 OR IsUnresponsive = 1)",
            &[&access.tenant_id],
        )
        .await
        .map_err(|_| ApiError::internal())?;
    } else {
        let ids_json = serde_json::to_string(&ids).map_err(|_| ApiError::internal())?;
        db.execute(
            "UPDATE dbo.Sessions
             SET IsDeleted = 1, DeletionTime = GETUTCDATE(), LastModificationTime = GETUTCDATE()
             WHERE TenantId = @P1 AND IsDeleted = 0 AND RobotSessionType = 0
               AND (State = 2 OR IsUnresponsive = 1)
               AND Id IN (SELECT TRY_CONVERT(bigint, [value]) FROM OPENJSON(@P2))",
            &[&access.tenant_id, &ids_json],
        )
        .await
        .map_err(|_| ApiError::internal())?;
    }
    Ok(StatusCode::NO_CONTENT)
}
