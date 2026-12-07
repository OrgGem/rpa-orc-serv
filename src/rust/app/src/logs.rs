//! Robot execution log ingestion (`POST /api/Logs`, `POST /api/Logs/SubmitLogs`) and OData query (`GET /odata/RobotLogs`).
use axum::{
    Router,
    extract::{RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get as get_route, post},
};
use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};
use orchestrator_identity::AuthError;
use serde_json::{Map, Value};
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    access::{ApiError, extract_bearer, has_folder_selector, json_body},
    odata::{Options, string_literal},
    robots_service::{MachineAuthError, authenticate_machine},
    service::{App, Services},
};

const PROPERTIES: &[&str] = &[
    "Id",
    "Level",
    "WindowsIdentity",
    "ProcessName",
    "TimeStamp",
    "Message",
    "JobKey",
    "RawMessage",
    "RobotName",
    "HostMachineName",
    "MachineId",
    "RuntimeType",
];

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/Logs", post(post_log))
        .route("/api/Logs/SubmitLogs", post(submit_logs))
        .route("/odata/RobotLogs", get_route(list))
        .route(
            "/odata/RobotLogs/UiPath.Server.Configuration.OData.GetTotalCount",
            get_route(get_total_count),
        )
}

struct LogAuth {
    tenant_id: i32,
    folder_id: Option<i64>,
    machine_id: Option<i64>,
}

async fn authorize_write(s: &Services, headers: &HeaderMap) -> Result<LogAuth, ApiError> {
    if has_folder_selector(headers) {
        let access = s
            .workflow_access(headers, "OR.Monitoring.Write", &["Logs.Create"])
            .await?;
        return Ok(LogAuth {
            tenant_id: access.folder.tenant_id,
            folder_id: Some(access.folder.id),
            machine_id: access.machine_id,
        });
    }

    let has_license = headers
        .get("x-robot-license")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| !v.trim().is_empty());
    let bearer = if !has_license {
        extract_bearer(headers).map_err(|e| e.with_realm(&s.authority))?
    } else {
        None
    };
    let machine_id_claim = if let Some(token) = bearer.as_deref() {
        match s.verifier.verify_machine(token).await {
            Ok(id) => Some(id),
            Err(AuthError::InvalidToken) => None,
            Err(_) => {
                return Err(ApiError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "Identity metadata unavailable.",
                ));
            }
        }
    } else {
        None
    };

    if has_license || machine_id_claim.is_some() {
        if let Some(id) = machine_id_claim
            && !id
                .scopes
                .iter()
                .any(|sc| sc == "OR.Monitoring" || sc == "OR.Monitoring.Write")
        {
            return Err(ApiError::forbidden());
        }
        let mc = authenticate_machine(s, headers, None, None)
            .await
            .map_err(|e| match e {
                MachineAuthError::MissingKey | MachineAuthError::InvalidKey => {
                    ApiError::unauthorized().with_realm(&s.authority)
                }
                MachineAuthError::Unavailable => {
                    ApiError::new(StatusCode::SERVICE_UNAVAILABLE, "Database unavailable.")
                }
            })?;
        return Ok(LogAuth {
            tenant_id: mc.tenant_id,
            folder_id: None,
            machine_id: Some(mc.machine_id),
        });
    }

    let ta = s
        .tenant_access(headers, "OR.Monitoring.Write", &["Logs.Create"])
        .await?;
    Ok(LogAuth {
        tenant_id: ta.tenant_id,
        folder_id: None,
        machine_id: None,
    })
}

fn parse_level(val: &Value) -> Result<i32, ApiError> {
    if let Some(n) = val.as_i64() {
        if (0..=5).contains(&n) {
            return Ok(n as i32);
        }
        return Err(ApiError::bad("Unsupported log level."));
    }
    if let Some(s) = val.as_str() {
        return parse_level_str(s);
    }
    Err(ApiError::bad("Unsupported log level."))
}

fn parse_level_str(s: &str) -> Result<i32, ApiError> {
    match s.trim().to_ascii_lowercase().as_str() {
        "trace" | "0" => Ok(0),
        "debug" | "1" => Ok(1),
        "info" | "information" | "2" => Ok(2),
        "warn" | "warning" | "3" => Ok(3),
        "error" | "4" => Ok(4),
        "fatal" | "critical" | "5" => Ok(5),
        _ => Err(ApiError::bad("Unsupported log level.")),
    }
}

fn format_sql_datetime(dt: DateTime<Utc>) -> Result<String, ApiError> {
    if !(1753..=9999).contains(&dt.year())
        || dt.nanosecond() >= 1_000_000_000
        || (dt.date_naive() == NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()
            && dt.time().num_seconds_from_midnight() == 86399
            && dt.nanosecond() != 0)
    {
        return Err(ApiError::bad("Log TimeStamp is outside SQL datetime range."));
    }
    Ok(format!(
        "{}.{:07}",
        dt.format("%Y-%m-%dT%H:%M:%S"),
        dt.nanosecond() / 100
    ))
}

fn field<'a>(obj: &'a Map<String, Value>, names: &[&str]) -> Option<&'a Value> {
    for name in names {
        if let Some(v) = obj.get(*name)
            && !v.is_null()
        {
            return Some(v);
        }
    }
    None
}

fn field_str<'a>(obj: &'a Map<String, Value>, names: &[&str]) -> Option<&'a str> {
    field(obj, names).and_then(Value::as_str)
}

struct ParsedLog {
    folder_id: Option<i64>,
    timestamp: Option<String>,
    level: i32,
    windows_identity: Option<String>,
    process_name: Option<String>,
    job_key: Option<Uuid>,
    robot_name: Option<String>,
    machine_id: Option<i64>,
    message: Option<String>,
    raw_message: String,
    user_key: Option<Uuid>,
    host_machine_name: Option<String>,
}

fn parse_entry(raw_val: Value, auth: &LogAuth) -> Result<ParsedLog, ApiError> {
    let (raw_message, obj) = match raw_val {
        Value::String(s) => {
            let parsed: Value =
                serde_json::from_str(&s).map_err(|_| ApiError::bad("Invalid JSON log payload."))?;
            let obj = parsed
                .as_object()
                .ok_or_else(|| ApiError::bad("Log entry must be a JSON object."))?
                .clone();
            (s, obj)
        }
        Value::Object(obj) => (Value::Object(obj.clone()).to_string(), obj),
        _ => return Err(ApiError::bad("Log entry must be a JSON string or object.")),
    };

    let level = match field(&obj, &["level", "Level"]) {
        Some(v) => parse_level(v)?,
        None => 2,
    };

    let timestamp = match field_str(&obj, &["timeStamp", "TimeStamp", "timestamp", "Timestamp"]) {
        Some(ts) => {
            let dt = DateTime::parse_from_rfc3339(ts)
                .map(|d| d.with_timezone(&Utc))
                .map_err(|_| ApiError::bad("Invalid TimeStamp format."))?;
            Some(format_sql_datetime(dt)?)
        }
        None => None,
    };

    let job_key = match field_str(&obj, &["jobKey", "JobKey", "jobId", "JobId"]) {
        Some(s) if !s.trim().is_empty() => {
            Some(Uuid::parse_str(s.trim()).map_err(|_| ApiError::bad("Invalid JobKey UUID."))?)
        }
        _ => None,
    };

    let user_key = match field_str(&obj, &["userKey", "UserKey"]) {
        Some(s) if !s.trim().is_empty() => {
            Some(Uuid::parse_str(s.trim()).map_err(|_| ApiError::bad("Invalid UserKey UUID."))?)
        }
        _ => None,
    };

    let entry_folder = field(&obj, &["organizationUnitId", "OrganizationUnitId"]).and_then(Value::as_i64);
    let entry_machine = field(&obj, &["machineId", "MachineId"]).and_then(Value::as_i64);

    Ok(ParsedLog {
        folder_id: auth.folder_id.or(entry_folder),
        timestamp,
        level,
        windows_identity: field_str(&obj, &["windowsIdentity", "WindowsIdentity"]).map(str::to_owned),
        process_name: field_str(&obj, &["processName", "ProcessName"]).map(str::to_owned),
        job_key,
        robot_name: field_str(&obj, &["robotName", "RobotName"]).map(str::to_owned),
        machine_id: auth.machine_id.or(entry_machine),
        message: field_str(&obj, &["message", "Message"]).map(str::to_owned),
        raw_message,
        user_key,
        host_machine_name: field_str(&obj, &["hostMachineName", "HostMachineName"]).map(str::to_owned),
    })
}

async fn insert_entries(
    s: &Services,
    tenant_id: i32,
    entries: Vec<ParsedLog>,
) -> Result<(), ApiError> {
    let mut db = s.db.connect().await?;
    for entry in entries {
        let row = db
            .query(
                include_str!("logs/insert.sql"),
                &[
                    &tenant_id,
                    &entry.folder_id,
                    &entry.timestamp.as_deref(),
                    &entry.level,
                    &entry.windows_identity.as_deref(),
                    &entry.process_name.as_deref(),
                    &entry.job_key,
                    &entry.robot_name.as_deref(),
                    &entry.machine_id,
                    &entry.message.as_deref(),
                    &entry.raw_message.as_str(),
                    &entry.user_key,
                    &entry.host_machine_name.as_deref(),
                ],
            )
            .await
            .map_err(|_| ApiError::internal())?
            .into_row()
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?;
        match row.get::<i32, _>("status").unwrap_or(-1) {
            0 => (),
            1 => {
                return Err(ApiError::bad(
                    "Unable to resolve target folder for robot log entry.",
                ));
            }
            _ => return Err(ApiError::internal()),
        }
    }
    Ok(())
}

async fn post_log(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let auth = authorize_write(&s, request.headers()).await?;
    let val: Value = json_body(request).await?;
    let entry = parse_entry(val, &auth)?;
    insert_entries(&s, auth.tenant_id, vec![entry]).await?;
    Ok(StatusCode::OK)
}

async fn submit_logs(State(s): State<App>, request: Request) -> Result<StatusCode, ApiError> {
    let auth = authorize_write(&s, request.headers()).await?;
    let items: Vec<Value> = json_body(request).await?;
    if items.is_empty() {
        return Ok(StatusCode::OK);
    }
    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        entries.push(parse_entry(item, &auth)?);
    }
    insert_entries(&s, auth.tenant_id, entries).await?;
    Ok(StatusCode::OK)
}

#[derive(Default)]
struct Filter {
    id: Option<i64>,
    level: Option<i32>,
    job_key: Option<Uuid>,
    process_name: Option<String>,
    machine_id: Option<i64>,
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
                    .map_err(|_| ApiError::bad("Invalid log ID."))?,
            );
        }
        "Level" => out.level = Some(parse_level_str(&string_literal(raw)?)?),
        "JobKey" => {
            out.job_key = Some(
                Uuid::parse_str(raw.trim_matches('\''))
                    .map_err(|_| ApiError::bad("Invalid JobKey."))?,
            );
        }
        "ProcessName" => out.process_name = Some(string_literal(raw)?),
        "MachineId" => {
            out.machine_id = Some(
                raw.parse()
                    .map_err(|_| ApiError::bad("Invalid MachineId."))?,
            );
        }
        _ => return Err(ApiError::unsupported()),
    }
    Ok(out)
}

fn options(raw: Option<&str>) -> Result<(Options, Filter, bool), ApiError> {
    let mut common = form_urlencoded::Serializer::new(String::new());
    let mut out_filter = Filter::default();
    let mut filtered = false;
    let mut order_desc = false;
    if let Some(raw) = raw {
        for (name, value) in form_urlencoded::parse(raw.as_bytes()) {
            match name.as_ref() {
                "$filter" => {
                    if filtered {
                        return Err(ApiError::bad("Unexpected $filter."));
                    }
                    filtered = true;
                    out_filter = filter(&value)?;
                }
                "$orderby" => {
                    let order = value.trim();
                    if !matches!(
                        order,
                        "Id" | "Id asc" | "Id desc" | "TimeStamp" | "TimeStamp asc" | "TimeStamp desc"
                    ) {
                        return Err(ApiError::unsupported());
                    }
                    order_desc = order.ends_with("desc");
                }
                _ => {
                    common.append_pair(&name, &value);
                }
            }
        }
    }
    let query = Options::parse(Some(&common.finish()), false)?;
    if query
        .select
        .iter()
        .any(|f| !PROPERTIES.contains(&f.as_str()))
    {
        return Err(ApiError::bad("Unknown or unavailable robot log property."));
    }
    Ok((query, out_filter, order_desc))
}

async fn list(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let (tenant_id, folder_id) = if has_folder_selector(&headers) {
        let access = s.access(&headers, "OR.Monitoring.Read", "Logs.View").await?;
        (access.folder.tenant_id, Some(access.folder.id))
    } else {
        let access = s
            .tenant_access(&headers, "OR.Monitoring.Read", &["Logs.View"])
            .await?;
        (access.tenant_id, None)
    };
    let (query, flt, order_desc) = options(raw.as_deref())?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("logs/read.sql"),
            &[
                &tenant_id,
                &folder_id,
                &flt.id,
                &flt.level,
                &flt.job_key,
                &flt.process_name.as_deref(),
                &flt.machine_id,
                &i64::from(query.skip),
                &i64::from(query.top),
                &i32::from(order_desc),
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let items: Vec<Value> = serde_json::from_str(
        row.get::<&str, _>("items").ok_or_else(ApiError::internal)?,
    )
    .map_err(|_| ApiError::internal())?;
    let count = if query.count {
        row.get::<i64, _>("total")
    } else {
        None
    };
    query.page(&s.base, "RobotLogs", items, count, StatusCode::OK)
}

async fn get_total_count(
    State(s): State<App>,
    headers: HeaderMap,
    RawQuery(raw): RawQuery,
) -> Result<Response, ApiError> {
    let (tenant_id, folder_id) = if has_folder_selector(&headers) {
        let access = s.access(&headers, "OR.Monitoring.Read", "Logs.View").await?;
        (access.folder.tenant_id, Some(access.folder.id))
    } else {
        let access = s
            .tenant_access(&headers, "OR.Monitoring.Read", &["Logs.View"])
            .await?;
        (access.tenant_id, None)
    };
    let (_, flt, _) = options(raw.as_deref())?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("logs/read.sql"),
            &[
                &tenant_id,
                &folder_id,
                &flt.id,
                &flt.level,
                &flt.job_key,
                &flt.process_name.as_deref(),
                &flt.machine_id,
                &0_i64,
                &1_i64,
                &0_i32,
            ],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    let total = row.get::<i64, _>("total").unwrap_or(0);
    Ok(crate::odata::response(
        StatusCode::OK,
        serde_json::json!({
            "@odata.context": format!("{}/odata/$metadata#Edm.Int64", s.base.trim_end_matches('/')),
            "value": total
        }),
    ))
}
