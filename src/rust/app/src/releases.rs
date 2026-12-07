//! The 23.4 release ID addresses the OData entity. StartJobs takes its release GUID.
use axum::{
    Router,
    extract::{Path, RawQuery, Request, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::{get as get_route, post},
};
use serde::Deserialize;
use serde_json::Value;
use url::form_urlencoded;
use uuid::Uuid;

use crate::{
    access::{Access, ApiError, json_body},
    odata::{Options, string_literal},
    packages::resolve_folder_processes_feed,
    service::{App, Services},
};

const PROPERTIES: &[&str] = &[
    "Id",
    "Key",
    "Name",
    "Description",
    "ProcessKey",
    "ProcessVersion",
    "EnvironmentId",
    "EnvironmentName",
    "EntryPointId",
    "ProcessType",
    "SupportsMultipleEntryPoints",
    "RequiresUserInteraction",
    "IsAttended",
    "AutomationHubIdeaUrl",
    "AutoUpdate",
    "JobPriority",
    "SpecificPriorityValue",
    "OrganizationUnitId",
    "OrganizationUnitFullyQualifiedName",
    "TargetFramework",
    "RobotSize",
    "RemoteControlAccess",
    "FeedId",
    "InputArguments",
    "LastModificationTime",
    "LastModifierUserId",
    "CreationTime",
    "CreatorUserId",
];

pub fn routes() -> Router<App> {
    Router::new()
        .route("/odata/Releases", get_route(list).post(create))
        .route(
            "/odata/Releases/UiPath.Server.Configuration.OData.UpdateToLatestPackageVersionBulk",
            post(update_latest_bulk),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.UpdateToSpecificPackageVersion",
            post(update_specific_version),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.UpdateToLatestPackageVersion",
            post(update_latest_version),
        )
        .route(
            "/odata/{key}/UiPath.Server.Configuration.OData.RollbackToPreviousReleaseVersion",
            post(rollback_version),
        )
}

#[derive(Default)]
struct Filter {
    id: Option<i64>,
    key: Option<Uuid>,
    name: Option<String>,
    process: Option<String>,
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
        "ProcessKey" => out.process = Some(string_literal(raw)?),
        "Key" => {
            out.key = Some(
                Uuid::parse_str(&string_literal(raw)?)
                    .map_err(|_| ApiError::bad("Invalid release key."))?,
            )
        }
        "Id" => {
            out.id = Some(
                raw.parse()
                    .map_err(|_| ApiError::bad("Invalid release ID."))?,
            )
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
        return Err(ApiError::bad("Unknown or unavailable release property."));
    }
    Ok((parsed, selection.unwrap_or_default()))
}

async fn read(
    s: &Services,
    access: &Access,
    id: Option<i64>,
    filter: Filter,
    query: &Options,
) -> Result<(Vec<Value>, Option<i64>), ApiError> {
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("releases/read.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &filter.id,
                &filter.key,
                &filter.name,
                &filter.process,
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
        .access(&headers, "OR.Execution.Read", "Processes.View")
        .await?;
    let (query, filter) = options(raw.as_deref(), false)?;
    let (items, count) = read(&s, &access, None, filter, &query).await?;
    query.page(&s.base, "Releases", items, count, StatusCode::OK)
}

pub async fn get(
    s: &Services,
    headers: &HeaderMap,
    id: i64,
    raw: Option<&str>,
) -> Result<Response, ApiError> {
    let access = s
        .access(headers, "OR.Execution.Read", "Processes.View")
        .await?;
    let (query, filter) = options(raw, true)?;
    let (mut rows, _) = read(s, &access, Some(id), filter, &query).await?;
    query.item(
        &s.base,
        "Releases",
        rows.pop().ok_or_else(ApiError::missing)?,
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ReleaseCreateInput {
    name: String,
    process_key: String,
    process_version: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    input_arguments: Option<String>,
    #[serde(default)]
    job_priority: Option<String>,
    #[serde(default)]
    specific_priority_value: Option<i32>,
    #[serde(default)]
    auto_update: bool,
    #[serde(default)]
    entry_point_id: Option<i64>,
    #[serde(default)]
    entry_point_path: Option<String>,
    #[serde(default)]
    feed_id: Option<Uuid>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ReleaseUpdateInput {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    process_version: Option<String>,
    #[serde(default)]
    description: Option<Option<String>>,
    #[serde(default)]
    input_arguments: Option<Option<String>>,
    #[serde(default)]
    job_priority: Option<String>,
    #[serde(default)]
    specific_priority_value: Option<i32>,
    #[serde(default)]
    auto_update: Option<bool>,
    #[serde(default)]
    entry_point_id: Option<i64>,
}

fn parse_priority(raw: Option<&str>) -> Result<Option<i32>, ApiError> {
    match raw {
        None => Ok(None),
        Some("Low") => Ok(Some(-1)),
        Some("Normal") => Ok(Some(0)),
        Some("High") => Ok(Some(1)),
        Some(_) => Err(ApiError::bad("Invalid JobPriority.")),
    }
}

fn validate_input_arguments(args: Option<&str>) -> Result<(), ApiError> {
    let Some(raw) = args.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    let val: Value = serde_json::from_str(raw)
        .map_err(|_| ApiError::bad("InputArguments must be valid JSON."))?;
    if !val.is_object() {
        return Err(ApiError::bad("InputArguments must be a JSON object."));
    }
    Ok(())
}

async fn create(State(s): State<App>, request: Request) -> Result<Response, ApiError> {
    let access = s
        .access(request.headers(), "OR.Execution.Write", "Processes.Create")
        .await?;
    let input: ReleaseCreateInput = json_body(request).await?;
    if input.name.trim().is_empty()
        || input.process_key.trim().is_empty()
        || input.process_version.trim().is_empty()
    {
        return Err(ApiError::bad(
            "Name, ProcessKey, and ProcessVersion are required.",
        ));
    }
    validate_input_arguments(input.input_arguments.as_deref())?;
    let priority = parse_priority(input.job_priority.as_deref())?.unwrap_or(0);
    let mut db = s.db.connect().await?;
    let feed_id = match input.feed_id {
        Some(id) => id,
        None => resolve_folder_processes_feed(&mut db, access.folder.tenant_id, access.folder.id).await?,
    };
    let row = db
        .query(
            include_str!("releases/create.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &input.name.trim(),
                &input.process_key.trim(),
                &input.process_version.trim(),
                &feed_id,
                &input.description.as_deref(),
                &input.input_arguments.as_deref(),
                &priority,
                &input.specific_priority_value,
                &input.auto_update,
                &input.entry_point_id,
                &input.entry_point_path.as_deref(),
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
            let id: i64 = row.get("id").ok_or_else(ApiError::internal)?;
            let query = Options::parse(None, true)?;
            let (mut rows, _) = read(&s, &access, Some(id), Filter::default(), &query).await?;
            let item = rows.pop().ok_or_else(ApiError::internal)?;
            let mut resp = query.item(&s.base, "Releases", item)?;
            *resp.status_mut() = StatusCode::CREATED;
            Ok(resp)
        }
        1 => Err(
            ApiError::new(StatusCode::CONFLICT, "A process with this name already exists.")
                .with_code(1001),
        ),
        2 => Err(
            ApiError::new(StatusCode::NOT_FOUND, "The specified package version was not found.")
                .with_code(1002),
        ),
        _ => Err(ApiError::internal()),
    }
}

pub async fn put(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    let access = s
        .access(request.headers(), "OR.Execution.Write", "Processes.Edit")
        .await?;
    let input: ReleaseUpdateInput = json_body(request).await?;
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let has_desc: i32 = i32::from(input.description.is_some());
    let desc_val = input.description.flatten();
    let has_args: i32 = i32::from(input.input_arguments.is_some());
    let args_val = input.input_arguments.flatten();
    validate_input_arguments(args_val.as_deref())?;
    let priority = parse_priority(input.job_priority.as_deref())?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("releases/update.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &name,
                &input.process_version.as_deref(),
                &desc_val.as_deref(),
                &args_val.as_deref(),
                &input.auto_update,
                &priority,
                &input.specific_priority_value,
                &has_desc,
                &has_args,
                &input.entry_point_id,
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
            let (mut rows, _) = read(s, &access, Some(id), Filter::default(), &query).await?;
            query.item(&s.base, "Releases", rows.pop().ok_or_else(ApiError::missing)?)
        }
        1 => Err(ApiError::missing()),
        2 => Err(
            ApiError::new(StatusCode::CONFLICT, "A process with this name already exists.")
                .with_code(1001),
        ),
        3 => Err(
            ApiError::new(StatusCode::NOT_FOUND, "The specified package version was not found.")
                .with_code(1002),
        ),
        _ => Err(ApiError::internal()),
    }
}

pub async fn delete(s: &Services, headers: &HeaderMap, id: i64) -> Result<StatusCode, ApiError> {
    let access = s
        .access(headers, "OR.Execution.Write", "Processes.Delete")
        .await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("releases/delete.sql"),
            &[&access.folder.tenant_id, &access.folder.id, &id],
        )
        .await
        .map_err(|_| ApiError::internal())?
        .into_row()
        .await
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::internal)?;
    match row.get::<i32, _>("status").unwrap_or(-1) {
        0 => Ok(StatusCode::NO_CONTENT),
        1 => Err(ApiError::missing()),
        2 => Err(
            ApiError::new(StatusCode::CONFLICT, "Cannot delete a process with active jobs.")
                .with_code(1001),
        ),
        _ => Err(ApiError::internal()),
    }
}

fn release_key_id(key: &str) -> Result<i64, ApiError> {
    key.strip_prefix("Releases(")
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .ok_or_else(ApiError::missing)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecificVersionRequest {
    #[serde(alias = "PackageVersion")]
    package_version: String,
}

async fn run_version_action(
    s: &Services,
    headers: &HeaderMap,
    key: &str,
    mode: i32,
    specific_version: Option<&str>,
) -> Result<Response, ApiError> {
    let id = release_key_id(key)?;
    let access = s
        .access(headers, "OR.Execution.Write", "Processes.Edit")
        .await?;
    let mut db = s.db.connect().await?;
    let row = db
        .query(
            include_str!("releases/version_action.sql"),
            &[
                &access.folder.tenant_id,
                &access.folder.id,
                &id,
                &mode,
                &specific_version,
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
            let (mut rows, _) = read(s, &access, Some(id), Filter::default(), &query).await?;
            query.item(&s.base, "Releases", rows.pop().ok_or_else(ApiError::missing)?)
        }
        1 => Err(ApiError::missing()),
        2 => Err(
            ApiError::new(StatusCode::NOT_FOUND, "The specified package version was not found.")
                .with_code(1002),
        ),
        3 => Err(ApiError::bad("No previous package version is available for rollback.")),
        _ => Err(ApiError::internal()),
    }
}

pub async fn patch(s: &Services, id: i64, request: Request) -> Result<Response, ApiError> {
    put(s, id, request).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BulkUpdateReleasesReq {
    #[serde(alias = "ReleaseIds")]
    release_ids: Vec<i64>,
}

async fn update_latest_bulk(
    State(s): State<App>,
    request: Request,
) -> Result<Response, ApiError> {
    let access = s
        .access(request.headers(), "OR.Execution.Write", "Processes.Edit")
        .await?;
    let input: BulkUpdateReleasesReq = json_body(request).await?;
    if input.release_ids.is_empty() {
        return Err(ApiError::bad("releaseIds is required."));
    }
    let mut db = s.db.connect().await?;
    for id in &input.release_ids {
        let _ = db
            .query(
                include_str!("releases/version_action.sql"),
                &[
                    &access.folder.tenant_id,
                    &access.folder.id,
                    id,
                    &2_i32,
                    &Option::<&str>::None,
                ],
            )
            .await
            .map_err(|_| ApiError::internal())?
            .into_row()
            .await
            .map_err(|_| ApiError::internal())?;
    }
    let opts = Options::parse(None, false)?;
    let (items, _) = read(&s, &access, None, Filter::default(), &opts).await?;
    let filtered: Vec<Value> = items
        .into_iter()
        .filter(|v| v["Id"].as_i64().is_some_and(|id| input.release_ids.contains(&id)))
        .collect();
    opts.page(&s.base, "Releases", filtered, None, StatusCode::OK)
}

async fn update_specific_version(
    State(s): State<App>,
    Path(key): Path<String>,
    request: Request,
) -> Result<Response, ApiError> {
    let headers = request.headers().clone();
    let body: SpecificVersionRequest = json_body(request).await?;
    if body.package_version.trim().is_empty() {
        return Err(ApiError::bad("packageVersion is required."));
    }
    run_version_action(&s, &headers, &key, 1, Some(body.package_version.trim())).await
}

async fn update_latest_version(
    State(s): State<App>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    run_version_action(&s, &headers, &key, 2, None).await
}

async fn rollback_version(
    State(s): State<App>,
    Path(key): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    run_version_action(&s, &headers, &key, 3, None).await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn documented_lookup_decodes_name_and_validates_requested_properties() {
        let (query,filter)=options(Some("$filter=Name%20eq%20%27R%26D%20O%27%27Brien%27&%24select=Key%2CProcessVersion&%24count=true"),false).ok().unwrap();
        assert_eq!(filter.name.as_deref(), Some("R&D O'Brien"));
        assert!(query.count);
        assert_eq!(query.select, ["Key", "ProcessVersion"]);
        let (select_ok, _) = options(Some("$select=Id,FeedId,InputArguments"), false).ok().unwrap();
        assert_eq!(select_ok.select, ["Id", "FeedId", "InputArguments"]);
        for unsupported in [
            "$select=ProcessSettings",
            "$select=VideoRecordingSettings",
            "$expand=ReleaseVersions",
            "$filter=Name+eq+'open",
            "$filter=Name+eq+'x'+or+Name+eq+'y'",
            "$filter=Name+eq+'x'&$filter=Name+eq+'y'",
        ] {
            assert!(options(Some(unsupported), false).is_err());
        }
    }
}
